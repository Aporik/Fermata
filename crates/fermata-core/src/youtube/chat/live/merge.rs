//! Reduces realtime chat to what the full replay lacks.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Mutex;

use serde_json::Value;

use super::{Claim, inner_actions, lock};
use crate::archive::{self, Archive, ChatMode, ChatView, ItemId};
use crate::index::Workspace;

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
    let (folder, replays, realtime) = {
        let archive = lock(archive);
        let folder = archive.item_folder(item)?;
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
        (folder, replays, realtime)
    };
    if replays.is_empty() || realtime.is_empty() {
        return Ok(());
    }
    let mut replay = HashSet::new();
    for attachment in &replays {
        let path = folder.join(&attachment.file);
        let file = File::open(&path).map_err(io_error(&path))?;
        replay.extend(message_ids(BufReader::new(file)).map_err(io_error(&path))?);
    }
    for attachment in realtime {
        let path = folder.join(&attachment.file);
        let bytes = fs::read(&path).map_err(io_error(&path))?;
        let kept = remainder(&bytes, &replay);
        if kept.as_ref() == Some(&bytes) {
            continue;
        }
        let mut archive = lock(archive);
        let size = fs::metadata(&path).map_err(io_error(&path))?.len();
        let listed = archive.catalog().items[&item].record.attachments();
        if size != bytes.len() as u64 || !listed.contains(&attachment) {
            return Err(ReduceError::Changed(attachment.file));
        }
        let Some(kept) = kept else {
            let _: archive::Saved =
                archive.remove_attachment(item, &attachment.file, &mut lock(workspace))?;
            continue;
        };
        let staged = archive.stage_attachment(attachment.clone())?;
        let replaced = File::create(staged.path())
            .and_then(|mut file| file.write_all(&kept))
            .map_err(io_error(staged.path()))
            .and_then(|()| {
                archive
                    .replace_attachment(item, &staged, &mut lock(workspace))
                    .map_err(ReduceError::from)
            });
        // A remainder that did not replace the file can be derived from it again.
        let _ = fs::remove_file(staged.path());
        let _: archive::Saved = replaced?;
    }
    Ok(())
}

/// Every message ID that a chat file adds, one line at a time.
pub(super) fn message_ids(lines: impl BufRead) -> io::Result<HashSet<String>> {
    let mut ids = HashSet::new();
    for line in lines.split(b'\n') {
        let Ok(line) = serde_json::from_slice::<Value>(&line?) else {
            continue;
        };
        ids.extend(
            inner_actions(&line)
                .iter()
                .filter_map(message_id)
                .map(str::to_owned),
        );
    }
    Ok(ids)
}

/// The lines of realtime chat that a replay with the message IDs `replay` lacks, or `None` when
/// the replay holds every message and every line could be read.
pub(super) fn remainder(realtime: &[u8], replay: &HashSet<String>) -> Option<Vec<u8>> {
    let lines: Vec<(&[u8], Option<Value>)> = realtime
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| (line, serde_json::from_slice(line).ok()))
        .collect();
    let lacking: HashSet<&str> = (lines.iter())
        .filter_map(|(_, line)| line.as_ref())
        .flat_map(inner_actions)
        .filter_map(message_id)
        .filter(|id| !replay.contains(*id))
        .collect();
    if lacking.is_empty() && lines.iter().all(|(_, line)| line.is_some()) {
        return None;
    }
    let mut kept = Vec::new();
    for (bytes, line) in &lines {
        let keep = line.as_ref().is_none_or(|line| {
            inner_actions(line).iter().any(|action| {
                message_id(action)
                    .or_else(|| target_id(action))
                    .is_some_and(|id| lacking.contains(id))
            })
        });
        if keep {
            kept.extend_from_slice(bytes);
            kept.push(b'\n');
        }
    }
    Some(kept)
}

/// The ID of the message that an action adds.
pub(super) fn message_id(action: &Value) -> Option<&str> {
    renderer(action.get("addChatItemAction")?.get("item")?)?
        .get("id")?
        .as_str()
}

/// When the message that an action adds was sent, in microseconds since the Unix epoch.
pub(in crate::youtube::chat) fn timestamp_usec(action: &Value) -> Option<i64> {
    renderer(action.get("addChatItemAction")?.get("item")?)?
        .get("timestampUsec")?
        .as_str()?
        .parse()
        .ok()
}

/// The message that an action deletes or replaces.
fn target_id(action: &Value) -> Option<&str> {
    action
        .as_object()?
        .values()
        .find_map(|inner| inner.get("targetItemId")?.as_str())
}

/// A line's place on its clock.
pub(in crate::youtube::chat) fn offset_ms(line: &Value) -> Option<i64> {
    line.pointer("/replayChatItemAction/videoOffsetTimeMsec")?
        .as_str()?
        .parse()
        .ok()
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
