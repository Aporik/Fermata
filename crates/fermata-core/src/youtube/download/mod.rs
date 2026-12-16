//! Saves one YouTube item with the bundled yt-dlp and adds the media to it as a new version.
//!
//! [`Downloader::run`] runs yt-dlp in its own folder under the Archive's `staging/`, then
//! publishes the media and its sidecars with [`Archive::add_download`]. Cancelling or failing
//! removes that folder and the staged files, and leaves the item and its earlier versions as
//! they were. Failing to publish removes the finished media too, which is safe only because it
//! can be fetched again.

mod info;
#[cfg(test)]
mod tests;
mod ytdlp;

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use jiff::Timestamp;

use crate::MediaKind;
use crate::archive::{
    self, Archive, Attachment, AttachmentKind, Download, ItemId, Provider, StagedAttachment,
    StagedMedia,
};
use crate::import::Cancel;
use crate::import::metadata::{self, Fields, Sources};
use crate::import::same;
use crate::import::sidecar::{self, Names, Sidecar};
use crate::index::Workspace;
use crate::youtube::account::{Account, Session};

pub use ytdlp::Part;
use ytdlp::{Event, Line, Programs, STEM};

/// How often a running save checks for cancellation.
const POLL: Duration = Duration::from_millis(100);
/// The shortest time between two progress reports for one part.
const REPORT_EVERY: Duration = Duration::from_millis(250);
const INFO: &str = "media.info.json";
/// The per-run cookie file, in the save's temporary folder outside the Archive.
const COOKIES: &str = "cookies.txt";

/// What a save asks yt-dlp for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    /// The best video with the best audio.
    Best,
    /// The best video whose shorter side is at most this many pixels, with the best audio.
    Height(u32),
    /// The best audio alone.
    Audio,
}

impl Quality {
    pub fn kind(self) -> MediaKind {
        match self {
            Self::Best | Self::Height(_) => MediaKind::Video,
            Self::Audio => MediaKind::Audio,
        }
    }

    /// yt-dlp's `--format`. Without `hls`, every part avoids HLS.
    ///
    /// yt-dlp cannot compare two fields, so a height limit applies to the height of landscape
    /// and square video, and to the width of portrait video.
    fn selector(self, hls: bool) -> String {
        let alternatives = match self {
            Self::Best => vec![
                vec!["bv*".to_owned(), "ba".to_owned()],
                vec!["b".to_owned()],
            ],
            Self::Height(limit) => {
                let landscape = format!("[aspect_ratio>=1][height<={limit}]");
                let portrait = format!("[aspect_ratio<1][width<={limit}]");
                vec![
                    vec![format!("bv*{landscape}"), "ba".to_owned()],
                    vec![format!("bv*{portrait}"), "ba".to_owned()],
                    vec![format!("b{landscape}")],
                    vec![format!("b{portrait}")],
                ]
            }
            Self::Audio => vec![vec!["ba".to_owned()]],
        };
        let filter = if hls { "" } else { "[protocol!*=m3u8]" };
        alternatives
            .iter()
            .map(|parts| {
                let parts: Vec<String> =
                    parts.iter().map(|part| format!("{part}{filter}")).collect();
                parts.join("+")
            })
            .collect::<Vec<_>>()
            .join("/")
    }
}

/// Why yt-dlp could not save an item, read from its error output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The video is live, scheduled, or still processing after a stream.
    NotReady,
    /// YouTube limited requests from this address or account.
    RateLimited,
    /// YouTube asked to confirm that this is not a bot, or for a captcha. Signing in again does
    /// not help.
    BotCheck,
    /// The account's cookies stopped working, so the account needs to sign in again.
    Expired,
    /// Members-only or age-restricted, and no signed-in account could watch it.
    SignInRequired,
    /// Private, removed, blocked in this country, or otherwise gone.
    Unavailable,
    /// No format matches the chosen quality.
    FormatUnavailable,
    /// YouTube changed in a way that the bundled yt-dlp cannot handle.
    Outdated,
    /// ffmpeg could not merge the downloaded video and audio.
    MergeFailed,
    /// A network or server error, or an unknown one, that a retry may fix.
    Transient,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotReady => "the video is live, scheduled, or still processing",
            Self::RateLimited => "YouTube is limiting requests. Wait before saving more",
            Self::BotCheck => "YouTube asked to confirm this is not a bot. Wait before saving more",
            Self::Expired => "the YouTube account is signed out. Sign in again",
            Self::SignInRequired => "the video needs a signed-in account that can watch it",
            Self::Unavailable => "the video is unavailable",
            Self::FormatUnavailable => "no format matches the chosen quality",
            Self::Outdated => "yt-dlp is outdated",
            Self::MergeFailed => "the video and audio could not be merged",
            Self::Transient => "the download failed",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("Fermata's bundled {0} is missing")]
    MissingTool(&'static str),
    #[error("item {0} has no YouTube video to save")]
    NotYoutube(ItemId),
    #[error("item {0} is already being saved")]
    AlreadySaving(ItemId),
    #[error("{failure}: {message}")]
    YtDlp { failure: Failure, message: String },
    #[error("yt-dlp finished without a media file")]
    NoMedia,
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Archive(archive::Error),
}

/// One save moves through these states and ends in one of the last three.
#[derive(Debug)]
pub enum Status {
    /// yt-dlp is reading the video's page and formats.
    Preparing,
    Downloading {
        part: Part,
        received: u64,
        size: Option<u64>,
    },
    /// yt-dlp is merging the downloaded files, or Fermata is checking the result.
    Processing,
    Publishing,
    Done(ItemId),
    Cancelled,
    Failed(DownloadError),
}

/// Runs saves, one at a time for each item.
pub struct Downloader {
    programs: Programs,
    /// Holds a temporary folder for each save, outside the Archive.
    temp: PathBuf,
    active: Mutex<HashSet<ItemId>>,
    /// Replaces the watch page URL, so tests can run a fake yt-dlp.
    #[cfg(test)]
    url: Option<String>,
}

impl Downloader {
    /// Finds the bundled yt-dlp, Deno, `ffmpeg`, and `ffprobe` in `folder`. Never looks in `PATH`.
    /// Each save gets its own temporary folder in `temp`, which it creates and removes.
    pub fn in_folder(folder: &Path, temp: &Path) -> Result<Self, DownloadError> {
        Ok(Self {
            programs: Programs::in_folder(folder)?,
            temp: temp.to_owned(),
            active: Mutex::default(),
            #[cfg(test)]
            url: None,
        })
    }

    /// Reports every state, ending with the one it returns. Locks `archive` before `workspace`.
    /// Only an item that fails as sign-in required gets the account's cookies.
    #[expect(clippy::too_many_arguments, reason = "one save's whole context")]
    pub fn run(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        account: &dyn Account,
        item: ItemId,
        quality: Quality,
        cancel: &Cancel,
        mut report: impl FnMut(&Status),
    ) -> Status {
        let status = match self.save(
            archive,
            workspace,
            account,
            item,
            quality,
            cancel,
            &mut report,
        ) {
            Ok(true) => Status::Done(item),
            Ok(false) => Status::Cancelled,
            Err(error) => Status::Failed(error),
        };
        report(&status);
        status
    }

    /// Returns `false` when cancelled.
    #[expect(clippy::too_many_arguments, reason = "one save's whole context")]
    fn save(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        account: &dyn Account,
        id: ItemId,
        quality: Quality,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<bool, DownloadError> {
        report(&Status::Preparing);
        let _claim = self.claim(id)?;
        let (video, media) = {
            let archive = lock(archive);
            let video = entry(&archive, id)?
                .record
                .source()
                .filter(|source| source.provider == Provider::Youtube)
                .map(|source| source.id.clone())
                .ok_or(DownloadError::NotYoutube(id))?;
            let media = archive
                .stage_media(quality.kind())
                .map_err(DownloadError::Archive)?;
            (video, media)
        };
        let mut staged = Staged::new(media, &self.temp)?;

        let Some(formats) =
            self.signed_in_if_needed(&video, quality, &staged, account, cancel, report)?
        else {
            return Ok(false);
        };
        report(&Status::Processing);
        let file = staged
            .work
            .join(format!("{STEM}.{}", quality.kind().extension()));
        if !file.is_file() {
            return Err(DownloadError::NoMedia);
        }
        let path = staged.media.path();
        fs::rename(&file, path).map_err(io_error(&file))?;
        let size = fs::metadata(path).map_err(io_error(path))?.len();
        let Some(sha256) = same::sha256(path, Some(cancel)).map_err(io_error(path))? else {
            return Ok(false);
        };
        let info = keep_private(&staged.work.join(INFO))?;
        stage_sidecars(archive, id, &mut staged, cancel)?;

        if cancel.is_cancelled() {
            return Ok(false);
        }
        report(&Status::Publishing);
        let download = Download {
            version: staged.media.version().id,
            formats,
            size,
            sha256,
            at: Timestamp::now(),
        };
        let mut archive = lock(archive);
        let workspace = &mut lock(workspace);
        // A stale index catches up on the next save or reindex.
        let _: archive::Saved = archive
            .add_download(
                id,
                &staged.media,
                &download,
                &staged.attachments,
                workspace,
                |item| apply(&info, item),
            )
            .map_err(DownloadError::Archive)?;
        Ok(true)
    }

    /// Downloads without cookies first. After a sign-in-required failure, starts over with the
    /// account's session. When yt-dlp says those cookies stopped working, the account refreshes
    /// them, and the save starts over once more if it is still signed in.
    fn signed_in_if_needed(
        &self,
        video: &str,
        quality: Quality,
        staged: &Staged,
        account: &dyn Account,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<String>, DownloadError> {
        let url = format!("https://www.youtube.com/watch?v={video}");
        #[cfg(test)]
        let url = self.url.clone().unwrap_or(url);
        let mut session: Option<Session> = None;
        let mut renewed = false;
        loop {
            let result = self.download(&url, quality, staged, session.as_ref(), cancel, report);
            let next = match (&result, &session) {
                (Err(DownloadError::YtDlp { failure, .. }), None)
                    if *failure == Failure::SignInRequired =>
                {
                    account.session()
                }
                (Err(DownloadError::YtDlp { failure, .. }), Some(current))
                    if *failure == Failure::Expired =>
                {
                    let still_signed_in = account.expired(current.id);
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    if renewed || !still_signed_in {
                        return result;
                    }
                    renewed = true;
                    account.session()
                }
                _ => return result,
            };
            // Getting a session can wait for a refresh, and the save may have been cancelled.
            if cancel.is_cancelled() {
                return Ok(None);
            }
            let Some(next) = next else {
                return result;
            };
            session = Some(next);
            staged.clear_work()?;
            report(&Status::Preparing);
        }
    }

    /// Runs yt-dlp until every file is in `staged.work`, and returns the format IDs it saved.
    /// Returns `None` when cancelled.
    ///
    /// A merge can fail on parts that came over HLS. The save then starts over once without HLS,
    /// when info.json lists other formats at least as tall.
    fn download(
        &self,
        url: &str,
        quality: Quality,
        staged: &Staged,
        session: Option<&Session>,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<String>, DownloadError> {
        match self.attempt(url, quality, true, staged, session, cancel, report) {
            Err(DownloadError::YtDlp {
                failure: Failure::MergeFailed,
                message,
            }) if fs::read(staged.work.join(INFO))
                .is_ok_and(|info| ytdlp::can_avoid_hls(&info)) =>
            {
                staged.clear_work()?;
                report(&Status::Preparing);
                match self.attempt(url, quality, false, staged, session, cancel, report) {
                    Err(DownloadError::YtDlp {
                        failure: Failure::FormatUnavailable,
                        ..
                    }) => Err(DownloadError::YtDlp {
                        failure: Failure::MergeFailed,
                        message,
                    }),
                    result => result,
                }
            }
            result => result,
        }
    }

    /// Writes the session's cookies to a file of its own for this run, and deletes it when the
    /// run ends. What yt-dlp writes back into the file is discarded.
    #[expect(clippy::too_many_arguments, reason = "one run's whole context")]
    fn attempt(
        &self,
        url: &str,
        quality: Quality,
        hls: bool,
        staged: &Staged,
        session: Option<&Session>,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<String>, DownloadError> {
        let file = staged.temp.join(COOKIES);
        if let Some(session) = session {
            fs::write(&file, session.jar.to_netscape()).map_err(io_error(&file))?;
        }
        let account = session.map(|session| ytdlp::SignedIn {
            cookies: &file,
            data_sync_id: session.data_sync_id.as_deref(),
        });
        let result = self.run_once(url, quality, hls, staged, account, cancel, report);
        if session.is_some() {
            let _ = fs::remove_file(&file);
        }
        result
    }

    #[expect(clippy::too_many_arguments, reason = "one run's whole context")]
    fn run_once(
        &self,
        url: &str,
        quality: Quality,
        hls: bool,
        staged: &Staged,
        account: Option<ytdlp::SignedIn<'_>>,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<String>, DownloadError> {
        let running =
            self.programs
                .start(url, quality, hls, &staged.work, &staged.temp, account)?;
        let mut formats = None;
        let mut not_ready = false;
        let mut reported: Option<(Part, Instant)> = None;
        loop {
            if cancel.is_cancelled() {
                running.stop();
                return Ok(None);
            }
            match running.next(POLL) {
                Event::Line(line) => match Line::parse(&line) {
                    Some(Line::Progress {
                        part,
                        received,
                        size,
                    }) => {
                        let now = Instant::now();
                        if reported.is_none_or(|(last, at)| {
                            last != part || now.duration_since(at) >= REPORT_EVERY
                        }) {
                            reported = Some((part, now));
                            report(&Status::Downloading {
                                part,
                                received,
                                size,
                            });
                        }
                    }
                    Some(Line::Processing) => report(&Status::Processing),
                    Some(Line::Done(ids)) => formats = Some(ids),
                    Some(Line::NotReady) => not_ready = true,
                    None => {}
                },
                Event::Limited(failure, message) => {
                    running.stop();
                    return Err(DownloadError::YtDlp { failure, message });
                }
                Event::Idle => {}
                Event::Ended => break,
            }
        }
        running.finish()?;
        if not_ready {
            return Err(DownloadError::YtDlp {
                failure: Failure::NotReady,
                message: "save it after the stream ends and YouTube finishes processing it".into(),
            });
        }
        formats.map(Some).ok_or(DownloadError::NoMedia)
    }

    fn claim(&self, item: ItemId) -> Result<Claim<'_>, DownloadError> {
        if lock(&self.active).insert(item) {
            Ok(Claim {
                active: &self.active,
                item,
            })
        } else {
            Err(DownloadError::AlreadySaving(item))
        }
    }
}

/// Reads info.json, then rewrites it without signed URLs or the address that requested them.
/// Removes an info.json that is not a JSON object.
fn keep_private(path: &Path) -> Result<Fields, DownloadError> {
    let Ok(bytes) = fs::read(path) else {
        return Ok(Fields::default());
    };
    match info::scrub(&bytes) {
        Some(scrubbed) => fs::write(path, scrubbed),
        None => fs::remove_file(path),
    }
    .map_err(io_error(path))?;
    Ok(metadata::info_json(&bytes))
}

/// Writes what info.json says over the item's title, description, date, and duration, and adds
/// its thumbnail URL.
fn apply(info: &Fields, item: &mut archive::Item) {
    let sources = Sources {
        info: info.clone(),
        ..Sources::default()
    };
    let fields = sources.merge(Some(item));
    if let Some(title) = &fields.title {
        item.title.clone_from(title);
    }
    fields.apply(item);
}

fn entry(archive: &Archive, id: ItemId) -> Result<&archive::ItemEntry, DownloadError> {
    archive
        .catalog()
        .items
        .get(&id)
        .ok_or(DownloadError::Archive(archive::Error::UnknownItem(id)))
}

/// Stages yt-dlp's sidecars in `staged` as attachments, except an empty one and one with the same
/// bytes as an attachment of the same kind that the item already has.
fn stage_sidecars(
    archive: &Mutex<Archive>,
    id: ItemId,
    staged: &mut Staged,
    cancel: &Cancel,
) -> Result<(), DownloadError> {
    // Read after the download, since the item can gain attachments or move while yt-dlp runs.
    let (existing, mut names) = {
        let archive = lock(archive);
        let entry = entry(&archive, id)?;
        let dir = archive.root().join(&entry.folder);
        let occupied = archive::folder_names(&dir).map_err(DownloadError::Archive)?;
        let listed = entry.record.attachments();
        let names = Names::taken(
            occupied
                .iter()
                .map(String::as_str)
                .chain(listed.iter().map(|attachment| attachment.file.as_str())),
        );
        let existing: Vec<_> = listed
            .iter()
            .map(|attachment| (attachment.kind.clone(), dir.join(&attachment.file)))
            .collect();
        (existing, names)
    };
    let work = staged.work.clone();
    let mut sidecars = Vec::new();
    for entry in fs::read_dir(&work).map_err(io_error(&work))? {
        let entry = entry.map_err(io_error(&work))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((_, kind)) = sidecar::sidecar_stems(&name)
            .into_iter()
            .find(|(stem, _)| stem == STEM)
        else {
            continue;
        };
        if entry
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        {
            sidecars.push(Sidecar {
                path: entry.path(),
                kind,
            });
        }
    }
    sidecars.sort_by(|a, b| a.path.cmp(&b.path));

    for sidecar in sidecars {
        if duplicate(&sidecar, &existing, cancel)? {
            continue;
        }
        let file = names.next(&sidecar.kind, &sidecar::extension(&sidecar));
        let kind = sidecar.kind.clone();
        let attachment = lock(archive)
            .stage_attachment(Attachment { file, kind })
            .map_err(DownloadError::Archive)?;
        let path = attachment.path().to_owned();
        staged.attachments.push(attachment);
        fs::rename(&sidecar.path, &path).map_err(io_error(&sidecar.path))?;
    }
    Ok(())
}

/// Whether an attachment of the same kind has the same bytes. A cancelled check says no, and the
/// save stops before publishing.
fn duplicate(
    sidecar: &Sidecar,
    existing: &[(AttachmentKind, PathBuf)],
    cancel: &Cancel,
) -> Result<bool, DownloadError> {
    let size = fs::metadata(&sidecar.path)
        .map_err(io_error(&sidecar.path))?
        .len();
    let mut own = None;
    for (kind, path) in existing {
        if *kind != sidecar.kind || !fs::metadata(path).is_ok_and(|meta| meta.len() == size) {
            continue;
        }
        if own.is_none() {
            own = same::sha256(&sidecar.path, Some(cancel)).map_err(io_error(&sidecar.path))?;
            if own.is_none() {
                return Ok(false);
            }
        }
        if same::sha256(path, Some(cancel)).ok().flatten() == own {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The files of one save before it publishes. Dropping it removes yt-dlp's folders and every
/// staged file that was not published, before the handles let them count as leftovers.
struct Staged {
    media: StagedMedia,
    attachments: Vec<StagedAttachment>,
    work: PathBuf,
    /// yt-dlp's temporary folder, outside the Archive.
    temp: PathBuf,
}

impl Staged {
    fn new(media: StagedMedia, temp: &Path) -> Result<Self, DownloadError> {
        let work = media.work_folder();
        fs::create_dir(&work).map_err(io_error(&work))?;
        let staged = Self {
            temp: temp.join(media.version().id.to_string()),
            work,
            media,
            attachments: Vec::new(),
        };
        fs::create_dir_all(&staged.temp).map_err(io_error(&staged.temp))?;
        Ok(staged)
    }

    /// Empties yt-dlp's folder for a fresh start.
    fn clear_work(&self) -> Result<(), DownloadError> {
        fs::remove_dir_all(&self.work).map_err(io_error(&self.work))?;
        fs::create_dir(&self.work).map_err(io_error(&self.work))
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
        let _ = fs::remove_dir_all(&self.temp);
        let _ = fs::remove_file(self.media.path());
        for attachment in &self.attachments {
            let _ = fs::remove_file(attachment.path());
        }
    }
}

/// Marks an item as being saved until the save ends.
struct Claim<'a> {
    active: &'a Mutex<HashSet<ItemId>>,
    item: ItemId,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        lock(self.active).remove(&self.item);
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> DownloadError + '_ {
    move |source| DownloadError::Io {
        path: path.to_owned(),
        source,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
