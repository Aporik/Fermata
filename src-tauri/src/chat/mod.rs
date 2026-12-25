//! Chat beside the player. An item's chat file is indexed once in Rust, and the page asks for
//! windows of it, so a 12-hour chat never crosses into the page whole.

pub mod live;
pub mod online;
pub mod pictures;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::BTreeMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fermata_core::archive::{
    Archive, Attachment, AttachmentKind, ChatMode, ChatView, ItemId, VersionId,
};
use fermata_core::memory::{ChatCount, ChatEntry};
use fermata_core::youtube::chat::online::OnlineChat;
use fermata_core::youtube::chat::playback::{
    ChatIndex, ChatKind, ChatMessage, ChatRun, next_index,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::media::{Library, Opened, blocking, lock};

/// Indexes kept for the items played last, so going back to one opens at once and the chats of a
/// multiview do not index their files in turns.
const KEPT: usize = 8;
/// Most lines one window reads.
pub(crate) const MOST_LINES: u32 = 1_000;
/// Most slices the activity of a bar is counted in.
const MOST_SLICES: u32 = 1_000;

static INDEXES: Mutex<Vec<Arc<Kept>>> = Mutex::new(Vec::new());
/// Held while a file is indexed, so requests that miss the kept indexes together scan once.
static OPENING: Mutex<()> = Mutex::new(());

/// One file's index, with a number that tells it apart from every other index of this run.
pub(crate) struct Kept {
    id: u32,
    pub(crate) index: ChatIndex,
}

/// An item's chat, and how a version's time falls on the chat's broadcast clock.
#[derive(Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatOpened {
    /// Where the version's seconds fall on the broadcast clock, ascending. Empty when the
    /// version's time is the chat's own, as for a video that was never live.
    map: Vec<ClockSpan>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClockSpan {
    /// Milliseconds into the version's file.
    at: i32,
    /// Milliseconds on the broadcast clock.
    broadcast: i32,
}

/// A run of the chat's lines, ordered by the broadcast clock.
#[derive(Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatWindow {
    /// The index these line numbers belong to. Another means the chat file changed, and lines
    /// read before no longer continue.
    index: u32,
    /// Lines in the whole chat. Of a replay online, more than `to` while more can be read.
    total: u32,
    /// The lines read, `from` up to but not including `to`.
    from: u32,
    to: u32,
    /// Broadcast milliseconds of line `from` and of line `to - 1`. `None` when no line was read. Of a
    /// replay online, the time that the lines cover with the silence around them.
    first: Option<i32>,
    last: Option<i32>,
    /// What those lines add. A line can add several messages or none.
    messages: Vec<ChatMessage>,
}

/// Whether the item has chat, and the clock of `version`. Answers from the catalog only.
#[tauri::command]
#[specta::specta]
pub async fn open_item_chat(
    item: ItemId,
    version: VersionId,
    opened: State<'_, Opened>,
) -> Result<Option<ChatOpened>, String> {
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let found = !chat_files(&archive, item)?.is_empty();
        if found {
            library.pictures.collect(item);
        }
        Ok(found.then(|| clock(&archive, item, version)))
    })
    .await
}

/// Lines around broadcast millisecond `at`: `before` lines at or before it and `after` lines
/// after it.
#[tauri::command]
#[specta::specta]
pub async fn item_chat_window(
    item: ItemId,
    at: i32,
    before: u32,
    after: u32,
    opened: State<'_, Opened>,
) -> Result<ChatWindow, String> {
    blocking(opened, move |library| {
        let kept = index_of(&library, item)?;
        let position = u32::try_from(kept.index.position(at)).unwrap_or(u32::MAX);
        let from = position.saturating_sub(before.min(MOST_LINES / 2));
        let to = position.saturating_add(after.min(MOST_LINES / 2));
        shown_window(&library, item, &kept, from, to)
    })
    .await
}

/// Lines `from` up to but not including `to`, at most [`MOST_LINES`] of them.
#[tauri::command]
#[specta::specta]
pub async fn item_chat_lines(
    item: ItemId,
    from: u32,
    to: u32,
    opened: State<'_, Opened>,
) -> Result<ChatWindow, String> {
    blocking(opened, move |library| {
        let kept = index_of(&library, item)?;
        let to = to.min(from.saturating_add(MOST_LINES));
        shown_window(&library, item, &kept, from, to)
    })
    .await
}

/// How many lines fall in each of `slices` equal parts of a bar of `length` milliseconds, whose
/// time falls on the broadcast clock as `map` tells.
#[tauri::command]
#[specta::specta]
pub async fn item_chat_activity(
    item: ItemId,
    map: Vec<ClockSpan>,
    length: i32,
    slices: u32,
    opened: State<'_, Opened>,
) -> Result<Vec<u32>, String> {
    blocking(opened, move |library| {
        let kept = index_of(&library, item)?;
        Ok(activity(&kept.index, &map, length, slices))
    })
    .await
}

fn activity(index: &ChatIndex, map: &[ClockSpan], length: i32, slices: u32) -> Vec<u32> {
    let slices = i64::from(slices.min(MOST_SLICES));
    let own = [ClockSpan {
        at: 0,
        broadcast: 0,
    }];
    let map = if map.is_empty() { &own } else { map };
    let edge = |slice: i64| i64::from(length.max(0)) * slice / slices;
    #[expect(clippy::cast_possible_truncation, reason = "clamped to i32")]
    let clamp = |ms: i64| ms.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    (0..slices)
        .map(|slice| {
            let (from, to) = (edge(slice), edge(slice + 1));
            // A slice can cross into the next span, whose broadcast time starts elsewhere.
            let lines: usize = map
                .iter()
                .enumerate()
                .map(|(place, span)| {
                    // The first span also places what comes before it, as the page does.
                    let start = if place == 0 { 0 } else { i64::from(span.at) };
                    let end = map
                        .get(place + 1)
                        .map_or(i64::MAX, |next| i64::from(next.at));
                    let (start, end) = (start.max(from), end.min(to));
                    if start >= end {
                        return 0;
                    }
                    let shift = i64::from(span.broadcast) - i64::from(span.at);
                    index.count(clamp(start + shift)..clamp(end + shift))
                })
                .sum();
            u32::try_from(lines).unwrap_or(u32::MAX)
        })
        .collect()
}

/// A window for a page, whose pictures are fetched before others.
fn shown_window(
    library: &Library,
    item: ItemId,
    kept: &Kept,
    from: u32,
    to: u32,
) -> Result<ChatWindow, String> {
    let window = window(kept, from, to)?;
    library.pictures.show(library, item, &window.messages);
    Ok(window)
}

fn window(kept: &Kept, from: u32, to: u32) -> Result<ChatWindow, String> {
    let index = &kept.index;
    let total = u32::try_from(index.len()).unwrap_or(u32::MAX);
    let to = to.min(total);
    let from = from.min(to);
    let messages = index
        .read(from as usize..to as usize)
        .map_err(|error| error.to_string())?;
    let (first, last) = if from < to {
        (index.time(from as usize), index.time(to as usize - 1))
    } else {
        (None, None)
    };
    Ok(ChatWindow {
        index: kept.id,
        total,
        from,
        to,
        first,
        last,
        messages,
    })
}

/// The chat behind the line numbers that a page has.
pub(crate) enum Known {
    Saved(Arc<Kept>),
    Online { chat: Arc<OnlineChat>, index: u32 },
}

impl Known {
    /// The first line after broadcast millisecond `at`. `None` once the lines are others.
    pub(crate) fn position(&self, at: i32) -> Option<u32> {
        match self {
            Self::Saved(kept) => Some(u32::try_from(kept.index.position(at)).unwrap_or(u32::MAX)),
            Self::Online { chat, index } => chat.position(*index, at),
        }
    }

    pub(crate) fn read(&self, lines: Range<u32>) -> std::io::Result<Vec<ChatMessage>> {
        match self {
            Self::Saved(kept) => kept.index.read(lines.start as usize..lines.end as usize),
            Self::Online { chat, index } => Ok(chat.read(*index, lines)),
        }
    }

    /// Nothing of a chat read online is saved.
    pub(crate) fn is_saved(&self) -> bool {
        matches!(self, Self::Saved(_))
    }
}

/// The chat whose lines a page knows by the index `id`, unless it changed since.
pub(crate) fn known(library: &Library, item: ItemId, id: u32) -> Option<Known> {
    if let Some(chat) = library.online.numbered(item, id) {
        return Some(Known::Online { chat, index: id });
    }
    index_of(library, item)
        .ok()
        .filter(|kept| kept.id == id)
        .map(Known::Saved)
}

/// The number of the item's index.
#[cfg(test)]
pub(crate) fn opened(library: &Library, item: ItemId) -> Option<u32> {
    Some(index_of(library, item).ok()?.id)
}

/// The index of the item's chat, from the last ones kept while its file is unchanged.
fn index_of(library: &Library, item: ItemId) -> Result<Arc<Kept>, String> {
    if !library.connected() {
        return Err("the Archive is disconnected".to_owned());
    }
    let (root, files) = {
        let archive = lock(&library.archive);
        (archive.root().to_owned(), chat_files(&archive, item)?)
    };
    let mut failure = "the item has no chat".to_owned();
    for path in files {
        if let Some(kept) = current(&path) {
            return Ok(kept);
        }
        let _opening = lock(&OPENING);
        // Another request may have indexed it while this one waited.
        if let Some(kept) = current(&path) {
            return Ok(kept);
        }
        match open(&root, &path) {
            Ok(index) => {
                let kept = Arc::new(Kept {
                    id: next_index(),
                    index,
                });
                keep(&kept);
                return Ok(kept);
            }
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

/// The kept index of `path` while the file is unchanged, now put first.
fn current(path: &Path) -> Option<Arc<Kept>> {
    let kept = lock(&INDEXES)
        .iter()
        .find(|kept| kept.index.path() == path)
        .cloned()
        .filter(|kept| kept.index.is_current())?;
    keep(&kept);
    Some(kept)
}

/// Puts `kept` first among the kept indexes, in place of an older one of the same file.
fn keep(kept: &Arc<Kept>) {
    let mut indexes = lock(&INDEXES);
    indexes.retain(|other| other.index.path() != kept.index.path());
    indexes.insert(0, Arc::clone(kept));
    indexes.truncate(KEPT);
}

/// Refuses `path` unless it is a regular file that resolves inside `root`.
fn chat_file(root: &Path, path: &Path) -> Result<(), String> {
    let regular = path
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.file_type().is_file());
    let inside = fermata_core::files::inside(path, root).unwrap_or(false);
    if !regular || !inside {
        return Err(format!("{} is not a chat file", path.display()));
    }
    Ok(())
}

/// Indexes the chat file at `path` if it is a regular file that resolves inside `root`.
fn open(root: &Path, path: &Path) -> Result<ChatIndex, String> {
    chat_file(root, path)?;
    let index = ChatIndex::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if index.is_empty() {
        return Err(format!("{} holds no messages", path.display()));
    }
    Ok(index)
}

/// How many messages each second of the item's saved chat has, and what those with words say, on
/// the item's clock. Both are empty without a chat file that holds messages. Fails when a file
/// cannot be read to its end. The index is not kept, so a run over many items leaves the kept ones
/// alone.
pub(crate) fn memory_chat(
    library: &Library,
    item: ItemId,
) -> Result<(Vec<ChatCount>, Vec<ChatEntry>), String> {
    let (root, files) = {
        let archive = lock(&library.archive);
        (archive.root().to_owned(), chat_files(&archive, item)?)
    };
    for path in files {
        if chat_file(&root, &path).is_err() {
            continue;
        }
        let failed = |error| format!("{}: {error}", path.display());
        let index = ChatIndex::open(&path).map_err(failed)?;
        if !index.is_empty() {
            return messages(&index).map_err(failed);
        }
    }
    Ok(Default::default())
}

fn messages(index: &ChatIndex) -> io::Result<(Vec<ChatCount>, Vec<ChatEntry>)> {
    let mut seconds: BTreeMap<i32, u32> = BTreeMap::new();
    for ms in (0..index.len()).filter_map(|line| index.time(line)) {
        *seconds.entry(ms.div_euclid(1_000)).or_default() += 1;
    }
    let counts = (seconds.into_iter())
        .map(|(second, messages)| ChatCount {
            t_s: second.into(),
            messages,
        })
        .collect();
    let slice = MOST_LINES as usize;
    let mut entries = Vec::new();
    for from in (0..index.len()).step_by(slice) {
        let read = index.read(from..from + slice)?;
        entries.extend(read.into_iter().filter_map(entry));
    }
    Ok((counts, entries))
}

/// `None` for a message that a person did not write words in.
fn entry(message: ChatMessage) -> Option<ChatEntry> {
    let paid = match message.kind {
        ChatKind::Text => false,
        ChatKind::Paid { .. } => true,
        ChatKind::Membership { .. } | ChatKind::GiftReceived { .. } => return None,
    };
    let text: String = (message.runs.into_iter())
        .filter_map(|run| match run {
            ChatRun::Text { text } => Some(text),
            ChatRun::Emoji { .. } => None,
        })
        .collect();
    (!text.trim().is_empty()).then(|| ChatEntry {
        t_s: f64::from(message.at) / 1_000.0,
        text,
        paid,
    })
}

/// The item's folder and the chat its record lists.
fn item_chats(archive: &Archive, item: ItemId) -> Result<(PathBuf, Vec<&Attachment>), String> {
    let entry = archive
        .catalog()
        .items
        .get(&item)
        .ok_or("the item is not in the Archive")?;
    let folder = archive.root().join(&entry.folder);
    let chats = entry
        .record
        .attachments()
        .iter()
        .filter(|attachment| attachment.kind == AttachmentKind::LiveChat)
        .collect();
    Ok((folder, chats))
}

/// The item's chat files, the one to show first: the newest full replay, then chat from yt-dlp
/// or an import, which covers the whole broadcast, then chat collected while it ran.
fn chat_files(archive: &Archive, item: ItemId) -> Result<Vec<PathBuf>, String> {
    let (folder, mut chats) = item_chats(archive, item)?;
    // Later files of one rank first, as `live_chat-2.json` is saved after `live_chat.json`.
    chats.reverse();
    chats.sort_by_key(|attachment| match &attachment.chat {
        Some(source) if source.mode == ChatMode::Replay && source.view == ChatView::Full => 0,
        None => 1,
        Some(source) if source.mode == ChatMode::Realtime => 2,
        Some(_) => 3,
    });
    Ok(chats
        .into_iter()
        .map(|attachment| folder.join(&attachment.file))
        .collect())
}

/// `seconds` in whole milliseconds. A map's seconds are finite.
fn millis(seconds: f64) -> i32 {
    #[expect(clippy::cast_possible_truncation, reason = "clamped to i32")]
    let ms = (seconds * 1_000.0)
        .round()
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
    ms
}

/// Where `version` of `item` falls on the broadcast clock.
fn clock(archive: &Archive, item: ItemId, version: VersionId) -> ChatOpened {
    let map = archive
        .catalog()
        .items
        .get(&item)
        .and_then(|entry| {
            entry
                .record
                .versions()
                .iter()
                .find(|found| found.id == version)
        })
        .map(|version| {
            version
                .map
                .iter()
                .map(|span| ClockSpan {
                    at: millis(span.at),
                    broadcast: millis(span.broadcast),
                })
                .collect()
        })
        .unwrap_or_default();
    ChatOpened { map }
}
