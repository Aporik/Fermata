//! Reduces realtime chat to what the full replay lacks.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::Mutex;

use serde_json::Value;

use super::{Claim, inner_actions};
use crate::archive::{self, Archive, ChatMode, ChatView, ItemId};
use crate::index::Workspace;
use crate::lock;

#[derive(Debug, thiserror::Error)]
pub enum ReduceError {
    #[error("{path}: {source}")]
    Io {
        path: std::path::PathBuf,
        source: io::Error,
    },
    #[error(transparent)]
    Archive(#[from] archive::Error),
    #[error("{0} changed while it was compared")]
    Changed(String),
    #[error("the item's realtime chat is being collected")]
    Busy,
}

/// Reduces each realtime chat of `item` to what its full replays lack, once one is saved. A
/// realtime chat whose every message ID a replay holds is removed. Another keeps only its lines
/// that add or act on a message that no replay holds, and every line it cannot read. While the
/// item's collection runs, it returns [`ReduceError::Busy`]. A failure leaves the realtime chat
/// that it was reducing as it was, so running it again is safe. Locks `archive` before
/// `workspace`.
pub fn reduce(
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    item: ItemId,
) -> Result<(), ReduceError> {
    let _claim = Claim::take(item).ok_or(ReduceError::Busy)?;
    let (folder, _pin, replays, realtime) = {
        let archive = lock(archive);
        let (folder, pin) = archive.pin_folder(item)?;
        let attachments = archive.catalog().items[&item].record.attachments().to_vec();
        let (replays, realtime): (Vec<_>, Vec<_>) = attachments
            .into_iter()
            .filter(|attachment| {
                attachment.chat.as_ref().is_some_and(|chat| {
                    chat.mode == ChatMode::Realtime || chat.view == ChatView::Full
                })
            })
            .partition(|attachment| {
                attachment
                    .chat
                    .as_ref()
                    .is_some_and(|chat| chat.mode == ChatMode::Replay)
            });
        (folder, pin, replays, realtime)
    };
    if replays.is_empty() || realtime.is_empty() {
        return Ok(());
    }
    // Read before the replays, so that the replays are read once and none of their IDs is held. A
    // chat that cannot be read fails on its turn, after those before it are reduced.
    let mut scans: Vec<_> = (realtime.iter())
        .map(|attachment| Scan::read(&folder.join(&attachment.file)))
        .collect();
    for attachment in &replays {
        subtract(&folder.join(&attachment.file), &mut scans)?;
    }
    for (attachment, scan) in realtime.into_iter().zip(scans) {
        let path = folder.join(&attachment.file);
        let scan = scan?;
        if scan.keeps_all() {
            continue;
        }
        // Asked with the Archive locked, right before the chat changes.
        let unchanged = |archive: &Archive| {
            let size = fs::metadata(&path).map_err(io_error(&path))?.len();
            let listed = archive.catalog().items[&item].record.attachments();
            if size != scan.bytes() || !listed.contains(&attachment) {
                return Err(ReduceError::Changed(attachment.file.clone()));
            }
            Ok(())
        };
        if scan.keeps_none() {
            let mut archive = lock(archive);
            unchanged(&archive)?;
            let _: archive::Saved =
                archive.remove_attachment(item, &attachment.file, &mut lock(workspace))?;
            continue;
        }
        let staged = lock(archive).stage_attachment(attachment.clone())?;
        let replaced = scan.copy_kept(&path, staged.path()).and_then(|copied| {
            if !copied {
                return Err(ReduceError::Changed(attachment.file.clone()));
            }
            staged.flush()?;
            let mut archive = lock(archive);
            unchanged(&archive)?;
            Ok(archive.replace_attachment(item, &staged, &mut lock(workspace))?)
        });
        // A remainder that did not replace the file can be derived from it again.
        let _ = fs::remove_file(staged.path());
        let _: archive::Saved = replaced?;
    }
    Ok(())
}

/// What decides which lines of a realtime chat stay, without their text.
pub(super) struct Scan {
    lines: Vec<Line>,
    /// The messages that the chat adds and no replay subtracted so far holds.
    lacking: HashSet<Rc<str>>,
    /// Whether the last line has no line break.
    cut: bool,
}

struct Line {
    /// Its size with its line break.
    bytes: usize,
    /// For each action, the message that it adds, deletes, or replaces. `None` when the line
    /// cannot be read.
    messages: Option<Box<[Rc<str>]>>,
}

impl Scan {
    /// Reads the chat at `path`, one line at a time.
    pub(super) fn read(path: &Path) -> Result<Self, ReduceError> {
        let mut scan = Self {
            lines: Vec::new(),
            lacking: HashSet::new(),
            cut: false,
        };
        let mut lines = LineReader::open(path)?;
        while let Some(line) = lines.next()? {
            let text = line.strip_suffix(b"\n");
            scan.cut = text.is_none();
            let text = text.unwrap_or(line);
            let messages = if text.is_empty() {
                // An empty line holds nothing to keep.
                Some(Box::default())
            } else {
                (serde_json::from_slice::<Value>(text).ok()).map(|line| scan.messages(&line))
            };
            scan.lines.push(Line {
                bytes: line.len(),
                messages,
            });
        }
        Ok(scan)
    }

    /// The message of each action on `line`. Those that it adds are lacking until a replay that
    /// holds them is subtracted.
    fn messages(&mut self, line: &Value) -> Box<[Rc<str>]> {
        (inner_actions(line).iter())
            .filter_map(|action| {
                if let Some(added) = message_id(action) {
                    let added = Rc::from(added);
                    self.lacking.insert(Rc::clone(&added));
                    Some(added)
                } else {
                    target_id(action).map(Rc::from)
                }
            })
            .collect()
    }

    fn bytes(&self) -> u64 {
        self.lines.iter().map(|line| line.bytes as u64).sum()
    }

    /// Whether a line that could be read adds or acts on a lacking message, or could not be read.
    fn keeps(&self, line: &Line) -> bool {
        (line.messages.as_ref())
            .is_none_or(|messages| messages.iter().any(|id| self.lacking.contains(id)))
    }

    /// Whether the replays hold every message and every line could be read.
    fn keeps_none(&self) -> bool {
        !self.lines.iter().any(|line| self.keeps(line))
    }

    /// Whether copying the kept lines would write the same chat again.
    fn keeps_all(&self) -> bool {
        !self.lines.is_empty() && !self.cut && self.lines.iter().all(|line| self.keeps(line))
    }

    /// Copies the kept lines of the chat at `path`, which this scan read, to a new file at `to`.
    /// Returns `false` once a line is no longer as long as it was.
    pub(super) fn copy_kept(&self, path: &Path, to: &Path) -> Result<bool, ReduceError> {
        let mut lines = LineReader::open(path)?;
        let mut kept = BufWriter::new(File::create(to).map_err(io_error(to))?);
        for known in &self.lines {
            let line = lines.next()?.unwrap_or_default();
            if line.len() != known.bytes {
                return Ok(false);
            }
            if self.keeps(known) {
                kept.write_all(line).map_err(io_error(to))?;
                if !line.ends_with(b"\n") {
                    kept.write_all(b"\n").map_err(io_error(to))?;
                }
            }
        }
        kept.flush().map_err(io_error(to))?;
        Ok(true)
    }
}

/// Takes every message that the replay at `path` adds out of what `scans` lack.
fn subtract(path: &Path, scans: &mut [Result<Scan, ReduceError>]) -> Result<(), ReduceError> {
    let mut lines = LineReader::open(path)?;
    while let Some(line) = lines.next()? {
        let Ok(line) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        for id in inner_actions(&line).iter().filter_map(message_id) {
            for scan in scans.iter_mut().flatten() {
                scan.lacking.remove(id);
            }
        }
    }
    Ok(())
}

/// The lines of a chat file, of which it holds one at a time.
struct LineReader<'a> {
    path: &'a Path,
    file: BufReader<File>,
    line: Vec<u8>,
}

impl<'a> LineReader<'a> {
    fn open(path: &'a Path) -> Result<Self, ReduceError> {
        let file = File::open(path).map_err(io_error(path))?;
        Ok(Self {
            path,
            file: BufReader::with_capacity(1 << 16, file),
            line: Vec::new(),
        })
    }

    /// The next line with its line break, which the last line can lack.
    fn next(&mut self) -> Result<Option<&[u8]>, ReduceError> {
        self.line.clear();
        let read = (self.file.read_until(b'\n', &mut self.line)).map_err(io_error(self.path))?;
        Ok((read > 0).then_some(self.line.as_slice()))
    }
}

/// The ID of the message that an action adds.
pub(super) fn message_id(action: &Value) -> Option<&str> {
    renderer(action.get("addChatItemAction")?.get("item")?)?
        .get("id")?
        .as_str()
}

/// The message that an action deletes or replaces.
fn target_id(action: &Value) -> Option<&str> {
    action
        .as_object()?
        .values()
        .find_map(|inner| inner.get("targetItemId")?.as_str())
}

/// The one renderer that an item holds, such as `liveChatTextMessageRenderer`.
fn renderer(item: &Value) -> Option<&Value> {
    item.as_object()?.values().next()
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> ReduceError + '_ {
    move |source| ReduceError::Io {
        path: path.to_owned(),
        source,
    }
}
