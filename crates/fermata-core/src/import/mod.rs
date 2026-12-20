//! Imports local files into the Archive without re-encoding.
//!
//! [`Importer::plan`] reads picked files and folders into an [`ImportPlan`] and writes nothing.
//! A [`Batch`] queues the entries that a plan imports, and [`Importer::run_batch`] copies them one
//! at a time. Each job reads its source and its sidecars, and writes only its staged files. A
//! cancelled or failed job removes only its staged files.

mod batch;
pub(crate) mod metadata;
mod plan;
pub(crate) mod same;
pub(crate) mod sidecar;
mod staging;
use staging::{Sidecars, copy_sidecar};
#[cfg(test)]
mod tests;
mod tool;

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::archive::{
    self, Archive, Attachment, AttachmentKind, Catalog, ChannelId, ImportedFile, Item, ItemId,
    Origin, SourceId, StagedAttachment, StagedMedia,
};
use crate::files;
use crate::index::Workspace;

pub use batch::Batch;
pub use plan::{EntryId, Found, ImportPlan, PlanEntry, PlanGroup, Target, Unsupported, Verdict};
use sidecar::Names;
pub use sidecar::Sidecar;
use tool::Event;
pub use tool::{MediaTool, Probe, Stream, StreamKind};

/// How often a running copy checks for cancellation.
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{0} entries still need a channel")]
    UnassignedEntries(usize),
    #[error("Fermata's bundled {0} is missing")]
    MissingTool(&'static str),
    #[error("{0} cannot be read: {1}")]
    Source(PathBuf, io::Error),
    #[error("{0} has no audio or video that Fermata can import")]
    Unsupported(PathBuf),
    #[error("{0} is already being imported")]
    AlreadyImporting(PathBuf),
    #[error("{0} is inside the Archive")]
    InsideArchive(PathBuf),
    #[error("{0:?} is not a YouTube video ID")]
    InvalidYoutubeId(String),
    #[error("item {0} already has this YouTube ID and media")]
    Duplicate(ItemId),
    #[error("item {0} was imported from the same file")]
    AlreadyImported(ItemId),
    #[error("ffmpeg could not copy the file: {0}")]
    Remux(String),
    #[error(transparent)]
    Archive(archive::Error),
}

pub struct Request {
    /// Receives a new item. An item that joins an existing one stays in that item's channel.
    pub channel: ChannelId,
    pub source: PathBuf,
    pub sidecars: Vec<Sidecar>,
    /// Replaces the title that the metadata gives.
    pub title: Option<String>,
    pub youtube_id: Option<String>,
}

/// One import moves through these states in order and ends in one of the last three.
#[derive(Debug)]
pub enum Status {
    /// Waiting for earlier entries of its batch.
    Queued,
    Probing,
    Copying {
        position: Duration,
        duration: Option<Duration>,
    },
    Publishing,
    Done(ItemId),
    Cancelled,
    Failed(ImportError),
}

/// Stops an import before it publishes. Publishing itself always finishes. Cancelling a batch
/// cancels every job in it.
#[derive(Clone, Debug)]
pub struct Cancel(Vec<Arc<AtomicBool>>);

impl Default for Cancel {
    fn default() -> Self {
        Self(vec![Arc::default()])
    }
}

impl Cancel {
    pub fn cancel(&self) {
        self.0
            .last()
            .expect("a cancel has its own flag")
            .store(true, Ordering::Relaxed);
    }

    /// A token that is cancelled with this one, or on its own.
    pub fn child(&self) -> Self {
        let mut flags = self.0.clone();
        flags.push(Arc::default());
        Self(flags)
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.iter().any(|flag| flag.load(Ordering::Relaxed))
    }
}

/// Runs imports and refuses a source that another of its imports is reading.
pub struct Importer {
    tool: MediaTool,
    active: Mutex<HashSet<PathBuf>>,
    #[cfg(test)]
    after_sidecar: Option<fn(&Cancel)>,
}

/// Where a job's media goes.
enum Destination {
    New(ChannelId),
    /// An item known only by its metadata, as it was when the job started.
    Attach(Box<Item>),
}

impl Importer {
    pub fn new(tool: MediaTool) -> Self {
        Self {
            tool,
            active: Mutex::default(),
            #[cfg(test)]
            after_sidecar: None,
        }
    }

    pub fn tool(&self) -> &MediaTool {
        &self.tool
    }

    /// Reports every state, ending with the one it returns. Locks `archive` before `workspace`.
    pub fn run(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        request: &Request,
        cancel: &Cancel,
        mut report: impl FnMut(&Status),
    ) -> Status {
        let status = match self.import(archive, workspace, request, cancel, &mut report) {
            Ok(Some(item)) => Status::Done(item),
            Ok(None) => Status::Cancelled,
            Err(error) => Status::Failed(error),
        };
        report(&status);
        status
    }

    fn import(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        request: &Request,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<ItemId>, ImportError> {
        report(&Status::Probing);
        let youtube = request.youtube_id.as_deref().map(youtube_id).transpose()?;
        let source = &request.source;
        let unreadable = |error| ImportError::Source(source.clone(), error);
        let canonical = fs::canonicalize(source).map_err(unreadable)?;
        let _claim = self.claim(canonical.clone())?;
        let destination = destination(&lock(archive), &canonical, request, youtube.as_ref())?;

        let probe = self.tool.probe(source)?;
        let size = fs::metadata(source).map_err(unreadable)?.len();
        let sources = metadata::read_sources(source, &request.sidecars, Some(&probe), &[]);
        if cancel.is_cancelled() {
            return Ok(None);
        }

        let existing = match &destination {
            Destination::Attach(item) => Some(&**item),
            Destination::New(_) => None,
        };
        let mut names = Names::default();
        let (mut staged, pictures) = {
            let archive = lock(archive);
            if let Some(item) = existing {
                let entry = archive
                    .catalog()
                    .items
                    .get(&item.id())
                    .ok_or(ImportError::Archive(archive::Error::UnknownItem(item.id())))?;
                let occupied = archive::folder_names(&archive.root().join(&entry.folder))
                    .map_err(archive_error)?;
                names = Names::taken(
                    occupied
                        .iter()
                        .map(String::as_str)
                        .chain(item.attachments().iter().map(|a| a.file.as_str())),
                );
            }
            let mut staged = Staged {
                media: archive
                    .stage_media(probe.kind, Origin::Import)
                    .map_err(archive_error)?,
                attachments: Vec::new(),
            };
            let mut pictures = Vec::new();
            for (stream, extension) in probe.pictures() {
                let file = names.next(&AttachmentKind::Thumbnail, extension);
                let kind = AttachmentKind::Thumbnail;
                let attachment = archive.stage_attachment(Attachment {
                    file,
                    kind,
                    chat: None,
                });
                staged.attachments.push(attachment.map_err(archive_error)?);
                pictures.push(stream);
            }
            (staged, pictures)
        };
        let targets: Vec<_> = pictures
            .into_iter()
            .zip(&staged.attachments)
            .map(|(stream, picture)| (stream, picture.path()))
            .collect();
        let Some(sha256) = self.copy(source, &probe, &staged.media, &targets, cancel, report)?
        else {
            return Ok(None);
        };

        let fields = sources.merge(existing);
        let mut sidecars = Sidecars::new(self, source, &probe, &staged.attachments, cancel)?;
        for sidecar in &request.sidecars {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            if sidecars.keep(sidecar, fields.description.as_deref())? {
                if cancel.is_cancelled() {
                    return Ok(None);
                }
                let file = names.next(&sidecar.kind, &sidecar::extension(sidecar));
                let kind = sidecar.kind.clone();
                let attachment = lock(archive)
                    .stage_attachment(Attachment {
                        file,
                        kind,
                        chat: None,
                    })
                    .map_err(archive_error)?;
                let path = attachment.path().to_owned();
                staged.attachments.push(attachment);
                copy_sidecar(&sidecar.path, &path, cancel)
                    .map_err(|error| ImportError::Source(sidecar.path.clone(), error))?;
                #[cfg(test)]
                if let Some(after) = self.after_sidecar {
                    after(cancel);
                }
            }
        }

        if cancel.is_cancelled() {
            return Ok(None);
        }
        report(&Status::Publishing);
        let imported = ImportedFile {
            version: staged.media.version().id,
            name: metadata::base_name(source),
            size,
            sha256,
        };
        let mut archive = lock(archive);
        if let Some(item) = already_imported(archive.catalog(), &imported) {
            return Err(ImportError::AlreadyImported(item));
        }
        let workspace = &mut lock(workspace);
        let title = |fields: &metadata::Fields| {
            request
                .title
                .clone()
                .or_else(|| fields.title.clone())
                .unwrap_or_else(|| imported.name.clone())
        };
        let saved = match destination {
            Destination::New(channel) => {
                let mut item = Item::new(title(&fields), youtube);
                fields.apply(&mut item);
                item.imports.push(imported.clone());
                archive
                    .create_item(
                        channel,
                        &item,
                        Some(&staged.media),
                        &staged.attachments,
                        workspace,
                    )
                    .map(|_| item.id())
            }
            Destination::Attach(item) => {
                let id = item.id();
                let entry = archive.catalog().items.get(&id);
                if !entry.is_some_and(|entry| entry.record.versions().is_empty()) {
                    return Err(ImportError::Duplicate(id));
                }
                archive
                    .update_item(
                        id,
                        Some(&staged.media),
                        &staged.attachments,
                        workspace,
                        |item| {
                            let fields = sources.merge(Some(item));
                            item.title = title(&fields);
                            fields.apply(item);
                            item.imports.push(imported.clone());
                        },
                    )
                    .map(|_| id)
            }
        };
        let id = saved.map_err(archive_error)?;
        if probe.streams.iter().any(|s| s.kind == StreamKind::Audio) {
            let _ = workspace.transcript_media(id);
            let _ = workspace.transcript_due(&archive, id);
        }
        Ok(Some(id))
    }

    /// Copies the media and its pictures, and hashes the source meanwhile. Returns the SHA-256
    /// of the source, or `None` when cancelled. ffmpeg has stopped either way.
    fn copy(
        &self,
        source: &Path,
        probe: &Probe,
        media: &StagedMedia,
        pictures: &[(&Stream, &Path)],
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<Option<String>, ImportError> {
        let remux = self.tool.remux(source, probe, media.path(), pictures)?;
        let copying = |position| Status::Copying {
            position,
            duration: probe.duration,
        };
        report(&copying(Duration::ZERO));
        let stop = cancel.child();
        thread::scope(|scope| {
            let hash = scope.spawn(|| same::sha256(source, Some(&stop)));
            let copied = loop {
                if cancel.is_cancelled() {
                    break Ok(false);
                }
                match remux.next(POLL) {
                    Event::Position(position) => report(&copying(position)),
                    Event::Idle => {}
                    Event::Ended => break Ok(true),
                }
            }
            .and_then(|ended| {
                if ended {
                    remux.finish().map(|()| true)
                } else {
                    Ok(false)
                }
            });
            if !matches!(copied, Ok(true)) {
                stop.cancel();
            }
            let hash = hash
                .join()
                .expect("the hashing thread panicked")
                .map_err(|error| ImportError::Source(source.to_owned(), error));
            match copied? {
                true if !cancel.is_cancelled() => hash,
                _ => Ok(None),
            }
        })
    }

    fn claim(&self, source: PathBuf) -> Result<Claim<'_>, ImportError> {
        if lock(&self.active).insert(source.clone()) {
            Ok(Claim {
                active: &self.active,
                source,
            })
        } else {
            Err(ImportError::AlreadyImporting(source))
        }
    }
}

/// Checks the source and the YouTube ID against the Archive before anything is copied.
fn destination(
    archive: &Archive,
    canonical: &Path,
    request: &Request,
    youtube: Option<&SourceId>,
) -> Result<Destination, ImportError> {
    let inside = files::inside(canonical, archive.root()).map_err(|source| {
        archive_error(archive::Error::Io {
            path: archive.root().to_owned(),
            source,
        })
    })?;
    if inside {
        return Err(ImportError::InsideArchive(request.source.clone()));
    }
    let catalog = archive.catalog();
    if let Some(existing) = youtube.and_then(|youtube| catalog.item_by_source(youtube)) {
        return match catalog.items.get(&existing) {
            Some(entry) if entry.record.versions().is_empty() => {
                Ok(Destination::Attach(Box::new(entry.record.clone())))
            }
            _ => Err(ImportError::Duplicate(existing)),
        };
    }
    if catalog.channels.contains_key(&request.channel) {
        Ok(Destination::New(request.channel))
    } else {
        Err(archive_error(archive::Error::UnknownChannel(
            request.channel,
        )))
    }
}

/// An item that records a source with the same size and SHA-256, whatever its name.
fn already_imported(catalog: &Catalog, file: &ImportedFile) -> Option<ItemId> {
    catalog
        .items
        .values()
        .find(|entry| {
            entry
                .record
                .imports
                .iter()
                .any(|other| other.size == file.size && other.sha256 == file.sha256)
        })
        .map(|entry| entry.record.id())
}

/// The staged files of one import. Dropping it removes every one that was not published, before
/// the handles let them count as leftovers.
struct Staged {
    media: StagedMedia,
    attachments: Vec<StagedAttachment>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.media.path());
        for attachment in &self.attachments {
            let _ = fs::remove_file(attachment.path());
        }
    }
}

/// Marks a source as being read until the import ends.
struct Claim<'a> {
    active: &'a Mutex<HashSet<PathBuf>>,
    source: PathBuf,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        lock(self.active).remove(&self.source);
    }
}

/// Accepts the 11-character ID of a YouTube video, such as `dQw4w9WgXcQ`.
fn youtube_id(id: &str) -> Result<SourceId, ImportError> {
    if metadata::is_video_id(id) {
        Ok(SourceId::youtube(id))
    } else {
        Err(ImportError::InvalidYoutubeId(id.to_owned()))
    }
}

fn archive_error(error: archive::Error) -> ImportError {
    match error {
        archive::Error::ItemExists(existing) => ImportError::Duplicate(existing),
        error => ImportError::Archive(error),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
