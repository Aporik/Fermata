//! Copies a local file into the Archive as a new item, without re-encoding.
//!
//! ffmpeg reads the source and writes the job's staged file. Nothing else writes either file, and
//! a cancelled or failed job removes only its staged file.

#[cfg(test)]
mod tests;
mod tool;

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::archive::{self, Archive, ChannelId, Item, ItemId, SourceId, StagedMedia};
use crate::index::Workspace;

use tool::Event;
pub use tool::{MediaTool, Probe, Stream, StreamKind};

/// How often a running copy checks for cancellation.
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{0} was not found in PATH")]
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
    #[error("item {0} already has this YouTube ID")]
    Duplicate(ItemId),
    #[error("ffmpeg could not copy the file: {0}")]
    Remux(String),
    #[error(transparent)]
    Archive(archive::Error),
}

pub struct Request {
    pub channel: ChannelId,
    pub source: PathBuf,
    pub youtube_id: Option<String>,
}

/// One import moves through these states in order and ends in one of the last three.
#[derive(Debug)]
pub enum Status {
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

/// Stops an import before it publishes. Publishing itself always finishes.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Runs imports and refuses a source that another of its imports is reading.
pub struct Importer {
    tool: MediaTool,
    active: Mutex<HashSet<PathBuf>>,
}

impl Importer {
    pub fn new(tool: MediaTool) -> Self {
        Self {
            tool,
            active: Mutex::default(),
        }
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
        let canonical =
            fs::canonicalize(source).map_err(|error| ImportError::Source(source.clone(), error))?;
        let _claim = self.claim(canonical.clone())?;
        {
            let archive = lock(archive);
            let root = fs::canonicalize(archive.root()).map_err(|source| {
                archive_error(archive::Error::Io {
                    path: archive.root().to_owned(),
                    source,
                })
            })?;
            if canonical.starts_with(root) {
                return Err(ImportError::InsideArchive(source.clone()));
            }
            if let Some(existing) = youtube
                .as_ref()
                .and_then(|youtube| archive.catalog().item_by_source(youtube))
            {
                return Err(ImportError::Duplicate(existing));
            }
            if !archive.catalog().channels.contains_key(&request.channel) {
                return Err(archive_error(archive::Error::UnknownChannel(
                    request.channel,
                )));
            }
        }

        let probe = self.tool.probe(source)?;
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let staged = lock(archive)
            .stage_media(probe.kind)
            .map_err(archive_error)?;
        match self.copy(source, &probe, &staged, cancel, report) {
            Ok(true) => {}
            Ok(false) => {
                discard(&staged);
                return Ok(None);
            }
            Err(error) => {
                discard(&staged);
                return Err(error);
            }
        }

        report(&Status::Publishing);
        let item = Item::new(title(source), youtube);
        let mut archive = lock(archive);
        let saved =
            archive.create_item(request.channel, &item, Some(&staged), &mut lock(workspace));
        match saved {
            Ok(_) => Ok(Some(item.id())),
            Err(error) => {
                discard(&staged);
                Err(archive_error(error))
            }
        }
    }

    /// Returns false when cancelled. ffmpeg has stopped either way.
    fn copy(
        &self,
        source: &Path,
        probe: &Probe,
        staged: &StagedMedia,
        cancel: &Cancel,
        report: &mut impl FnMut(&Status),
    ) -> Result<bool, ImportError> {
        let remux = self.tool.remux(source, probe, staged.path())?;
        let copying = |position| Status::Copying {
            position,
            duration: probe.duration,
        };
        report(&copying(Duration::ZERO));
        loop {
            if cancel.is_cancelled() {
                return Ok(false);
            }
            match remux.next(POLL) {
                Event::Position(position) => report(&copying(position)),
                Event::Idle => {}
                Event::Ended => break,
            }
        }
        remux.finish()?;
        Ok(!cancel.is_cancelled())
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
    let valid = id.len() == 11
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    if valid {
        Ok(SourceId::youtube(id))
    } else {
        Err(ImportError::InvalidYoutubeId(id.to_owned()))
    }
}

/// The file name without its extension.
fn title(source: &Path) -> String {
    source
        .file_stem()
        .unwrap_or(source.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn archive_error(error: archive::Error) -> ImportError {
    match error {
        archive::Error::ItemExists(existing) => ImportError::Duplicate(existing),
        error => ImportError::Archive(error),
    }
}

/// Removes the job's staged file, if it was not published.
fn discard(staged: &StagedMedia) {
    let _ = fs::remove_file(staged.path());
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .expect("a thread panicked while holding the Archive")
}
