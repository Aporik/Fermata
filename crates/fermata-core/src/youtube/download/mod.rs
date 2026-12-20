//! Saves one YouTube item with yt-dlp and adds the media to it as a new version, then adds the
//! broadcast's full chat replay.
//!
//! [`Downloader::run`] runs the yt-dlp that the caller names in its own folder under the Archive's `staging/`, then
//! publishes the media and its sidecars with [`Archive::add_download`]. Cancelling or failing
//! removes that folder and the staged files, and leaves the item and its earlier versions as
//! they were. Failing to publish removes the finished media too, which is safe only because it
//! can be fetched again.
//!
//! When info.json lists a chat replay, [`chat::fetch`] then writes it into `staging/`, and only a
//! complete replay joins the item. Cancelling or failing then removes only the chat, and keeps the
//! version that was already saved. yt-dlp's own `live_chat` follows Top chat, so it is never
//! requested. Chat starts signed out, and only a replay that needs a sign-in is fetched again as
//! the account, paced apart from signed-out chat and held back by the signed-in backoff.

mod clock;
mod info;
#[cfg(test)]
mod tests;
mod ytdlp;

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use jiff::Timestamp;

use crate::MediaKind;
use crate::archive::{
    self, Archive, Attachment, AttachmentKind, ChatMode, ChatSource, ChatView, Download, ItemId,
    Origin, StagedAttachment, StagedMedia,
};
use crate::import::Cancel;
use crate::import::metadata::{self, Fields, Sources};
use crate::import::same;
use crate::import::sidecar::{self, Names, Sidecar};
use crate::index::Workspace;
use crate::promotion::Stage;
use crate::youtube::account::{Account, Session};
use crate::youtube::chat;

use ytdlp::{Event, Fetch, Line, Programs, STEM};
pub use ytdlp::{Part, version as yt_dlp_version};

/// How often a running save checks for cancellation.
const POLL: Duration = Duration::from_millis(100);
/// The shortest time between two progress reports for one part.
const REPORT_EVERY: Duration = Duration::from_millis(250);
const INFO: &str = "media.info.json";
/// The per-run cookie file, in the save's temporary folder outside the Archive.
const COOKIES: &str = "cookies.txt";

/// What a save asks yt-dlp for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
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

/// What a run saves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    /// A new version with the yt-dlp at `yt_dlp`, then the chat replay when info.json lists one.
    Media { yt_dlp: PathBuf, quality: Quality },
    /// Only the captions and thumbnail again with the yt-dlp at `yt_dlp`, keeping those that
    /// differ from the item's attachments.
    Attachments { yt_dlp: PathBuf },
    /// Only the chat replay, added beside every earlier chat file.
    Chat,
    /// A live item's later version, saved with the stage's origin. Fetches no chat, which
    /// promotion queues once the watch page lists the replay.
    Live {
        yt_dlp: PathBuf,
        quality: Quality,
        stage: Stage,
    },
}

/// How saving a new version ended.
enum Media {
    Cancelled,
    Saved {
        /// info.json lists a chat replay to fetch next.
        chat: bool,
        /// yt-dlp's warning about a caption or thumbnail that it left out.
        missed: Option<String>,
    },
}

/// What one run of yt-dlp left in its folder.
struct Fetched {
    /// The format IDs of the media. `None` when it fetched no media.
    formats: Option<String>,
    /// yt-dlp's warning about a caption or thumbnail that it left out.
    missed: Option<String>,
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
    /// YouTube changed in a way that this yt-dlp cannot handle.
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

/// Why a save failed, precisely enough to tell the person. The queue's retry limits group these
/// into [`queue::Failure`](crate::queue::Failure)s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum FailureReason {
    MissingTool,
    NotYoutube,
    AlreadySaving,
    NotReady,
    /// A rate limit.
    Limited,
    BotCheck,
    /// The account's cookies stopped working.
    Expired,
    SignInRequired,
    Unavailable,
    FormatUnavailable,
    Outdated,
    MergeFailed,
    Transient,
    NoMedia,
    Storage,
    /// yt-dlp left out a caption or thumbnail.
    MissingAttachments,
    /// The video has no chat replay now.
    NoChatReplay,
    /// YouTube turned the video's chat off.
    ChatOff,
    /// YouTube refused a chat replay token. A retry starts over.
    ChatRejected,
    ChatLimited,
    ChatNetwork,
    /// YouTube's chat replay no longer offers what Fermata reads, such as the full view.
    ChatChanged,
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
    /// A run needed the account's cookies while the signed-in context backs off, so it sent
    /// nothing signed in.
    #[error("YouTube is limiting signed-in requests until {0}")]
    HeldBack(Timestamp),
    #[error("{failure}: {message}")]
    Chat {
        failure: chat::Failure,
        message: String,
        /// The failed fetch was signed in.
        signed_in: bool,
    },
    #[error("yt-dlp finished without a media file")]
    NoMedia,
    #[error("{0}")]
    MissingAttachments(String),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Archive(archive::Error),
}

impl DownloadError {
    pub fn reason(&self) -> FailureReason {
        match self {
            Self::MissingTool(_) => FailureReason::MissingTool,
            Self::NotYoutube(_) => FailureReason::NotYoutube,
            Self::AlreadySaving(_) => FailureReason::AlreadySaving,
            Self::HeldBack(_) => FailureReason::Limited,
            Self::YtDlp { failure, .. } => match failure {
                Failure::NotReady => FailureReason::NotReady,
                Failure::RateLimited => FailureReason::Limited,
                Failure::BotCheck => FailureReason::BotCheck,
                Failure::Expired => FailureReason::Expired,
                Failure::SignInRequired => FailureReason::SignInRequired,
                Failure::Unavailable => FailureReason::Unavailable,
                Failure::FormatUnavailable => FailureReason::FormatUnavailable,
                Failure::Outdated => FailureReason::Outdated,
                Failure::MergeFailed => FailureReason::MergeFailed,
                Failure::Transient => FailureReason::Transient,
            },
            Self::Chat { failure, .. } => match failure {
                chat::Failure::NoReplay => FailureReason::NoChatReplay,
                chat::Failure::Off => FailureReason::ChatOff,
                chat::Failure::SignInRequired => FailureReason::SignInRequired,
                chat::Failure::Expired => FailureReason::Expired,
                chat::Failure::Rejected => FailureReason::ChatRejected,
                chat::Failure::Limited => FailureReason::ChatLimited,
                chat::Failure::Network => FailureReason::ChatNetwork,
                chat::Failure::Changed => FailureReason::ChatChanged,
            },
            Self::NoMedia => FailureReason::NoMedia,
            Self::MissingAttachments(_) => FailureReason::MissingAttachments,
            Self::Io { .. } | Self::Archive(_) => FailureReason::Storage,
        }
    }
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
    /// The new version joined the item, and the chat replay comes next. `missed` is yt-dlp's
    /// warning about a caption or thumbnail that the version left out.
    MediaSaved {
        missed: Option<String>,
    },
    /// `missed` is yt-dlp's warning about a caption or thumbnail that a media save left out.
    Done {
        item: ItemId,
        missed: Option<String>,
    },
    Cancelled,
    Failed(DownloadError),
}

/// Runs saves, one at a time for each item.
pub struct Downloader {
    /// The programs, or the name of the first one missing. Only media needs them.
    programs: Result<Programs, &'static str>,
    /// Holds a temporary folder for each save, outside the Archive.
    temp: PathBuf,
    active: Mutex<HashSet<ItemId>>,
    chat: Arc<dyn chat::Transport>,
    pace: chat::Pace,
    signed_chat: chat::SignedChat,
    signed_pace: chat::Pace,
    /// Replaces the watch page URL, so tests can run a fake yt-dlp.
    #[cfg(test)]
    url: Option<String>,
}

impl Downloader {
    /// Finds the bundled Deno, `ffmpeg`, and `ffprobe` in `folder`. Never looks in `PATH`. A
    /// missing one fails each media save, not chat. Each save gets its own temporary folder in
    /// `temp`, which it creates and removes.
    pub fn in_folder(folder: &Path, temp: &Path) -> Self {
        Self {
            programs: Programs::in_folder(folder),
            temp: temp.to_owned(),
            active: Mutex::default(),
            chat: Arc::new(chat::Http::default()),
            pace: chat::Pace::default(),
            signed_chat: Box::new(|session| Box::new(chat::Http::signed_in(session))),
            signed_pace: chat::Pace::default(),
            #[cfg(test)]
            url: None,
        }
    }

    /// Reports every state, ending with the one it returns. Locks `archive` before `workspace`.
    /// Only a yt-dlp run or chat fetch that fails as sign-in required gets the account's cookies,
    /// unless [`Account::starts_signed_in`].
    #[expect(clippy::too_many_arguments, reason = "one save's whole context")]
    pub fn run(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        account: &dyn Account,
        item: ItemId,
        job: Job,
        cancel: &Cancel,
        mut report: impl FnMut(&Status),
    ) -> Status {
        let media = matches!(job, Job::Media { .. } | Job::Live { .. });
        let status = match self.save(archive, workspace, account, item, job, cancel, &mut report) {
            Ok(Some(missed)) => Status::Done { item, missed },
            Ok(None) => Status::Cancelled,
            Err(error) => Status::Failed(error),
        };
        if media {
            let archive = lock(archive);
            let _ = lock(workspace).transcript_due(&archive, item);
        }
        report(&status);
        status
    }

    /// Returns `None` when cancelled, or else what [`Status::Done`] reports as missed.
    #[expect(clippy::too_many_arguments, reason = "one save's whole context")]
    fn save(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        account: &dyn Account,
        id: ItemId,
        job: Job,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<Option<String>>, DownloadError> {
        report(&Status::Preparing);
        let _claim = self.claim(id)?;
        let video = entry(&lock(archive), id)?
            .record
            .youtube_source()
            .map(|source| source.id.clone())
            .ok_or(DownloadError::NotYoutube(id))?;
        let missed = match job {
            Job::Live {
                yt_dlp,
                quality,
                stage,
            } => {
                let live = Some(stage);
                return Ok(
                    match self.save_media(
                        archive, workspace, account, id, &video, &yt_dlp, quality, live, cancel,
                        report,
                    )? {
                        Media::Cancelled => None,
                        Media::Saved { missed, .. } => Some(missed),
                    },
                );
            }
            Job::Media { yt_dlp, quality } => match self.save_media(
                archive, workspace, account, id, &video, &yt_dlp, quality, None, cancel, report,
            )? {
                Media::Cancelled => return Ok(None),
                Media::Saved {
                    chat: false,
                    missed,
                } => return Ok(Some(missed)),
                Media::Saved { chat: true, missed } => {
                    report(&Status::MediaSaved {
                        missed: missed.clone(),
                    });
                    missed
                }
            },
            Job::Attachments { yt_dlp } => {
                let saved = self.save_attachments(
                    archive, workspace, account, id, &video, &yt_dlp, cancel, report,
                )?;
                return Ok(saved.then_some(None));
            }
            Job::Chat => None,
        };
        let saved = self.save_chat(archive, workspace, account, id, &video, cancel, report)?;
        Ok(saved.then_some(missed))
    }

    /// Saves a new version, and says whether info.json lists a chat replay.
    #[expect(clippy::too_many_arguments, reason = "one save's context")]
    fn save_media(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        account: &dyn Account,
        id: ItemId,
        video: &str,
        yt_dlp: &Path,
        quality: Quality,
        live: Option<Stage>,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Media, DownloadError> {
        let programs = self
            .programs
            .as_ref()
            .map_err(|name| DownloadError::MissingTool(name))?;
        let origin = live.map_or(Origin::Download, Stage::origin);
        let media = lock(archive)
            .stage_media(quality.kind(), origin)
            .map_err(DownloadError::Archive)?;
        let mut staged = Staged::new(media, &self.temp)?;

        let url = self.url(video);
        let reset = || staged.clear_work();
        let Some((formats, missed)) =
            self.signed_in_if_needed(reset, account, cancel, report, |session, report| {
                let Some((formats, missed)) = self.download(
                    yt_dlp, &url, quality, live, &staged, session, cancel, report,
                )?
                else {
                    return Ok(None);
                };
                let missed =
                    self.automatic(yt_dlp, &staged, account, session, missed, cancel, report)?;
                Ok(missed.map(|missed| (formats, missed)))
            })?
        else {
            return Ok(Media::Cancelled);
        };
        report(&Status::Processing);
        let file = staged
            .work
            .join(format!("{STEM}.{}", quality.kind().extension()));
        if !file.is_file() {
            return Err(DownloadError::NoMedia);
        }
        let path = staged.media.path();
        programs.place(&file, path)?;
        let size = fs::metadata(path).map_err(io_error(path))?.len();
        let Some(sha256) = same::sha256(path, Some(cancel)).map_err(io_error(path))? else {
            return Ok(Media::Cancelled);
        };
        let Info {
            fields: info,
            chat,
            started,
        } = keep_private(&staged.work.join(INFO))?;
        stage_sidecars(archive, id, &mut staged, cancel)?;
        // A live item's later versions are promotion's to compare.
        let placement = live
            .is_none()
            .then(|| {
                let file = staged.media.path();
                clock::place(&programs.comparator(), archive, id, file, cancel)
            })
            .flatten();

        if cancel.is_cancelled() {
            return Ok(Media::Cancelled);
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
                placement.as_ref(),
                &staged.attachments,
                workspace,
                |item| {
                    apply(&info, item);
                    if let Some(at) = started {
                        let _: Timestamp = item.keep_started(at);
                    }
                },
            )
            .map_err(DownloadError::Archive)?;
        let _ = workspace.transcript_media(id);
        Ok(Media::Saved { chat, missed })
    }

    /// Saves the captions and thumbnail again, keeping only those that differ from the item's
    /// attachments. Fails with [`DownloadError::MissingAttachments`] when yt-dlp left one out
    /// again, after keeping the others. Returns `false` when cancelled.
    #[expect(clippy::too_many_arguments, reason = "one save's context")]
    fn save_attachments(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        account: &dyn Account,
        id: ItemId,
        video: &str,
        yt_dlp: &Path,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<bool, DownloadError> {
        // Staging hands out yt-dlp's folder with a media version, which stays unwritten and is
        // released when `staged` drops.
        let media = lock(archive)
            .stage_media(MediaKind::Video, Origin::Download)
            .map_err(DownloadError::Archive)?;
        let mut staged = Staged::new(media, &self.temp)?;
        let url = self.url(video);
        let reset = || staged.clear_work();
        let Some(missed) =
            self.signed_in_if_needed(reset, account, cancel, report, |session, report| {
                let Some(fetched) = self.attempt(
                    yt_dlp,
                    &url,
                    Fetch::Attachments,
                    (&staged.work, &staged.temp),
                    session,
                    cancel,
                    report,
                )?
                else {
                    return Ok(None);
                };
                self.automatic(
                    yt_dlp,
                    &staged,
                    account,
                    session,
                    fetched.missed,
                    cancel,
                    report,
                )
            })?
        else {
            return Ok(false);
        };
        // Only the automatic captions' run reads this info.json, which still holds signed URLs.
        let info = staged.work.join(INFO);
        if let Err(error) = fs::remove_file(&info)
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(io_error(&info)(error));
        }
        report(&Status::Processing);
        stage_sidecars(archive, id, &mut staged, cancel)?;
        if cancel.is_cancelled() {
            return Ok(false);
        }
        if !staged.attachments.is_empty() {
            report(&Status::Publishing);
            let _: archive::Saved = lock(archive)
                .update_item(id, None, &staged.attachments, &mut lock(workspace), |_| {})
                .map_err(DownloadError::Archive)?;
        }
        match missed {
            Some(missed) => Err(DownloadError::MissingAttachments(missed)),
            None => Ok(true),
        }
    }

    /// Adds the full chat replay as a new `live_chat` attachment, unless it has no actions, then
    /// reduces the realtime chat to what the replay lacks. Returns `false` when cancelled.
    #[expect(clippy::too_many_arguments, reason = "one save's context")]
    fn save_chat(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        account: &dyn Account,
        id: ItemId,
        video: &str,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<bool, DownloadError> {
        // A placeholder until the replay is complete.
        let fetching = stage_chat(&lock(archive), id, None)?;
        let path = fetching.0.path();
        let reset = || Ok(());
        let Some(summary) =
            self.signed_in_if_needed(reset, account, cancel, report, |session, report| {
                self.fetch_chat(account, session, video, path, cancel, report)
            })?
        else {
            return Ok(false);
        };
        if summary.actions == 0 {
            return Ok(true);
        }
        if cancel.is_cancelled() {
            return Ok(false);
        }
        report(&Status::Publishing);
        {
            let mut archive = lock(archive);
            // Named now, since the item folder can gain a file of the same name during a long
            // fetch.
            let chat = ChatSource {
                mode: ChatMode::Replay,
                view: ChatView::Full,
                at: Timestamp::now(),
                gaps: Vec::new(),
            };
            let staged = stage_chat(&archive, id, Some(chat))?;
            fs::rename(path, staged.0.path()).map_err(io_error(path))?;
            let _: archive::Saved = archive
                .update_item(
                    id,
                    None,
                    std::slice::from_ref(&staged.0),
                    &mut lock(workspace),
                    |_| {},
                )
                .map_err(DownloadError::Archive)?;
        }
        // The replay is saved either way. A failure keeps the realtime chat whole, which loses
        // nothing. It stays whole until another replay is saved or settling reduces it.
        let _: Result<(), chat::live::ReduceError> = chat::live::reduce(archive, workspace, id);
        Ok(true)
    }

    /// Writes the full replay to `path`, replacing what an earlier fetch left there, signed in as
    /// `session` when given. Returns `None` when cancelled.
    fn fetch_chat(
        &self,
        account: &dyn Account,
        session: Option<&Session>,
        video: &str,
        path: &Path,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<chat::Summary>, DownloadError> {
        let mut out = BufWriter::new(File::create(path).map_err(io_error(path))?);
        let progress = |summary: &chat::Summary| {
            report(&Status::Downloading {
                part: Part::Chat,
                received: summary.bytes,
                size: None,
            });
        };
        let fetched = match session {
            None => chat::fetch(
                self.chat.as_ref(),
                &self.pace,
                video,
                cancel,
                &mut out,
                progress,
            ),
            Some(session) => {
                let transport = (self.signed_chat)(session);
                let backed = chat::Backed {
                    transport: transport.as_ref(),
                    backoff: account.backoff(),
                };
                chat::fetch(
                    &backed,
                    &self.signed_pace,
                    video,
                    cancel,
                    &mut out,
                    progress,
                )
            }
        };
        let summary = match fetched {
            Ok(Some(summary)) => summary,
            Ok(None) => return Ok(None),
            Err(chat::Error::Failed { failure, detail }) => {
                return Err(DownloadError::Chat {
                    failure,
                    message: detail,
                    signed_in: session.is_some(),
                });
            }
            Err(chat::Error::Write(error)) => return Err(io_error(path)(error)),
        };
        out.into_inner()
            .map_err(io::IntoInnerError::into_error)
            .and_then(|file| file.sync_all())
            .map_err(io_error(path))?;
        Ok(Some(summary))
    }

    /// Runs `run` without cookies first, unless [`Account::starts_signed_in`]. After a
    /// sign-in-required failure, `reset`s and starts over with the account's session. When those
    /// cookies stopped working, the account refreshes them, and the run starts over once more if
    /// it is still signed in. While the signed-in context backs off, a run that would take the
    /// session fails as [`DownloadError::HeldBack`] instead.
    fn signed_in_if_needed<T, R: FnMut(&Status)>(
        &self,
        reset: impl Fn() -> Result<(), DownloadError>,
        account: &dyn Account,
        cancel: &Cancel,
        report: &mut R,
        mut run: impl FnMut(Option<&Session>, &mut R) -> Result<Option<T>, DownloadError>,
    ) -> Result<Option<T>, DownloadError> {
        let signed = || match lock(account.backoff()).until(Timestamp::now()) {
            Some(until) => Err(DownloadError::HeldBack(until)),
            None => Ok(account.session()),
        };
        let mut session: Option<Session> = None;
        if account.starts_signed_in() {
            session = signed()?;
            // Getting a session can wait for a refresh, and the save may have been cancelled.
            if cancel.is_cancelled() {
                return Ok(None);
            }
        }
        let mut renewed = false;
        loop {
            let result = run(session.as_ref(), report);
            let reason = result.as_ref().err().map(DownloadError::reason);
            let next = match (reason, &session) {
                (Some(FailureReason::SignInRequired), None) => signed()?,
                (Some(FailureReason::Expired), Some(current)) => {
                    let still_signed_in = account.expired(current.id);
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    if renewed || !still_signed_in {
                        return result;
                    }
                    renewed = true;
                    signed()?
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
            reset()?;
            report(&Status::Preparing);
        }
    }

    /// Runs yt-dlp until every file is in `staged.work`, and returns the format IDs it saved
    /// with its warning about a left-out caption or thumbnail. Returns `None` when cancelled.
    ///
    /// A merge can fail on parts that came over HLS. The save then starts over once without HLS,
    /// when info.json lists other formats at least as tall.
    #[expect(clippy::too_many_arguments, reason = "one run's whole context")]
    fn download(
        &self,
        yt_dlp: &Path,
        url: &str,
        quality: Quality,
        live: Option<Stage>,
        staged: &Staged,
        session: Option<&Session>,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<(String, Option<String>)>, DownloadError> {
        let media = |hls| Fetch::Media { quality, hls, live };
        let fetched = match self.attempt(
            yt_dlp,
            url,
            media(true),
            (&staged.work, &staged.temp),
            session,
            cancel,
            report,
        ) {
            Err(DownloadError::YtDlp {
                failure: Failure::MergeFailed,
                message,
            }) if fs::read(staged.work.join(INFO))
                .is_ok_and(|info| ytdlp::can_avoid_hls(&info)) =>
            {
                staged.clear_work()?;
                report(&Status::Preparing);
                match self.attempt(
                    yt_dlp,
                    url,
                    media(false),
                    (&staged.work, &staged.temp),
                    session,
                    cancel,
                    report,
                ) {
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
        }?;
        let Some(Fetched { formats, missed }) = fetched else {
            return Ok(None);
        };
        Ok(Some((formats.ok_or(DownloadError::NoMedia)?, missed)))
    }

    /// Saves the original-language automatic captions in a yt-dlp run of their own, from the
    /// signed caption URLs in this save's info.json before it is scrubbed. The run asks for no
    /// publisher captions, so a publisher track of the same language never takes the track's
    /// place. After the first run was limited, no further request goes out. A failed run keeps the
    /// first run's files. Returns what [`Status::Done`] reports as missed, the first run's
    /// `missed` before this run's, or `None` when cancelled.
    #[expect(clippy::too_many_arguments, reason = "one save's context")]
    fn automatic(
        &self,
        yt_dlp: &Path,
        staged: &Staged,
        account: &dyn Account,
        session: Option<&Session>,
        missed: Option<String>,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<Option<String>>, DownloadError> {
        if missed.as_deref().is_some_and(|message| {
            matches!(
                ytdlp::classify(message),
                Failure::RateLimited | Failure::BotCheck
            )
        }) {
            return Ok(Some(missed));
        }
        let Some(track) = fs::read(staged.work.join(INFO))
            .ok()
            .and_then(|info| info::original(&info))
        else {
            return Ok(Some(missed));
        };
        if session.is_some()
            && let Some(until) = lock(account.backoff()).until(Timestamp::now())
        {
            return Ok(Some(
                missed.or_else(|| Some(DownloadError::HeldBack(until).to_string())),
            ));
        }
        let fetch = Fetch::Automatic(&track);
        let work = (staged.work.as_path(), staged.temp.as_path());
        match self.attempt(yt_dlp, "", fetch, work, session, cancel, report) {
            Ok(None) => Ok(None),
            Ok(Some(fetched)) => Ok(Some(missed.or(fetched.missed))),
            Err(DownloadError::YtDlp { message, .. }) => Ok(Some(missed.or(Some(message)))),
            Err(error) => Ok(Some(missed.or_else(|| Some(error.to_string())))),
        }
    }

    fn url(&self, video: &str) -> String {
        let url = format!("https://www.youtube.com/watch?v={video}");
        #[cfg(test)]
        let url = self.url.clone().unwrap_or(url);
        url
    }

    /// Audio only, in a fresh scratch directory owned and removed by the caller.
    pub fn temporary_audio(
        &self,
        yt_dlp: &Path,
        video: &str,
        scratch: &Path,
        account: &dyn Account,
        cancel: &Cancel,
        mut report: impl FnMut(&Status),
    ) -> Result<Option<PathBuf>, DownloadError> {
        let work = scratch.join("audio");
        fs::create_dir(&work).map_err(io_error(&work))?;
        let url = self.url(video);
        let reset = || {
            fs::remove_dir_all(&work).map_err(io_error(&work))?;
            fs::create_dir(&work).map_err(io_error(&work))
        };
        let fetched =
            self.signed_in_if_needed(reset, account, cancel, &mut report, |session, report| {
                self.attempt(
                    yt_dlp,
                    &url,
                    Fetch::Analysis,
                    (&work, scratch),
                    session,
                    cancel,
                    report,
                )
            })?;
        let Some(fetched) = fetched else {
            return Ok(None);
        };
        let file = work.join("media.mka");
        if fetched.formats.is_none() || !file.is_file() {
            return Err(DownloadError::NoMedia);
        }
        Ok(Some(file))
    }

    /// Writes the session's cookies to a file of its own for this run, and deletes it when the
    /// run ends. What yt-dlp writes back into the file is discarded.
    #[expect(clippy::too_many_arguments, reason = "one run's whole context")]
    fn attempt(
        &self,
        yt_dlp: &Path,
        url: &str,
        fetch: Fetch<'_>,
        (work, temp): (&Path, &Path),
        session: Option<&Session>,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<Fetched>, DownloadError> {
        let file = temp.join(COOKIES);
        if let Some(session) = session {
            fs::write(&file, session.jar.to_netscape()).map_err(io_error(&file))?;
        }
        let account = session.map(|session| ytdlp::SignedIn {
            cookies: &file,
            data_sync_id: session.data_sync_id.as_deref(),
        });
        let result = self.run_once(yt_dlp, url, fetch, (work, temp), account, cancel, report);
        if session.is_some() {
            let _ = fs::remove_file(&file);
        }
        result
    }

    /// Runs yt-dlp once. Returns `None` when cancelled.
    #[expect(clippy::too_many_arguments, reason = "one run's whole context")]
    fn run_once(
        &self,
        yt_dlp: &Path,
        url: &str,
        fetch: Fetch<'_>,
        (work, temp): (&Path, &Path),
        account: Option<ytdlp::SignedIn<'_>>,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<Fetched>, DownloadError> {
        let programs = self
            .programs
            .as_ref()
            .map_err(|name| DownloadError::MissingTool(name))?;
        let running = programs.start(yt_dlp, url, fetch, work, temp, account)?;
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
        let missed = running.finish(work, formats.is_some())?;
        if not_ready {
            return Err(DownloadError::YtDlp {
                failure: Failure::NotReady,
                message: "save it after the stream ends and YouTube finishes processing it".into(),
            });
        }
        Ok(Some(Fetched { formats, missed }))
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

/// The yt-dlp that Fermata bundles in `folder`, if it is there.
pub fn bundled_yt_dlp(folder: &Path) -> Option<PathBuf> {
    crate::process::bundled(folder, "yt-dlp")
}

/// What a save's info.json says.
#[derive(Default)]
struct Info {
    fields: Fields,
    /// It lists a chat replay.
    chat: bool,
    /// The broadcast's actual start.
    started: Option<Timestamp>,
}

/// Reads info.json, then rewrites it without signed URLs or the address that requested them.
/// Removes an info.json that is not a JSON object.
fn keep_private(path: &Path) -> Result<Info, DownloadError> {
    let Ok(bytes) = fs::read(path) else {
        return Ok(Info::default());
    };
    match info::scrub(&bytes) {
        Some(scrubbed) => fs::write(path, scrubbed),
        None => fs::remove_file(path),
    }
    .map_err(io_error(path))?;
    Ok(Info {
        fields: metadata::info_json(&bytes),
        chat: info::lists_chat(&bytes),
        started: info::started(&bytes),
    })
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

/// The names that a new attachment of item `id` cannot take: its files and listed attachments.
fn item_names(archive: &Archive, id: ItemId) -> Result<Names, DownloadError> {
    let entry = entry(archive, id)?;
    let occupied = archive::folder_names(&archive.root().join(&entry.folder))
        .map_err(DownloadError::Archive)?;
    let listed = entry.record.attachments();
    Ok(Names::taken(occupied.iter().map(String::as_str).chain(
        listed.iter().map(|attachment| attachment.file.as_str()),
    )))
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
        let existing: Vec<_> = entry
            .record
            .attachments()
            .iter()
            .map(|attachment| (attachment.kind.clone(), dir.join(&attachment.file)))
            .collect();
        (existing, item_names(&archive, id)?)
    };
    let work = staged.work.clone();
    let mut sidecars = Vec::new();
    for entry in fs::read_dir(&work).map_err(io_error(&work))? {
        let entry = entry.map_err(io_error(&work))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(kind) = sidecar::sidecar_stems(&name)
            .into_iter()
            .find_map(|(stem, kind)| match (stem.as_str(), kind) {
                (STEM, kind) => Some(kind),
                // `automatic.<lang>-orig.<ext>`, kept under the spoken language.
                (ytdlp::AUTOMATIC, AttachmentKind::Subtitles(Some(tag))) => tag
                    .strip_suffix("-orig")
                    .map(|lang| AttachmentKind::AutomaticCaptions(lang.to_owned())),
                _ => None,
            })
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
            .stage_attachment(Attachment {
                file,
                kind,
                chat: None,
            })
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

/// Reserves the next free `live_chat` name in item `id`.
fn stage_chat(
    archive: &Archive,
    id: ItemId,
    chat: Option<ChatSource>,
) -> Result<Discarded, DownloadError> {
    let kind = AttachmentKind::LiveChat;
    let file = item_names(archive, id)?.next(&kind, "json");
    archive
        .stage_attachment(Attachment { file, kind, chat })
        .map(Discarded)
        .map_err(DownloadError::Archive)
}

/// Removes a staged attachment's file unless it was published, before the hold is released.
struct Discarded(StagedAttachment);

impl Drop for Discarded {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.path());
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
