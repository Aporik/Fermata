//! Chat of a broadcast that is still being recorded, read from the file its collection appends to.

use std::path::PathBuf;

use fermata_core::archive::{Archive, ChatMode, ItemId};
use fermata_core::youtube::chat::online::Lines;
use fermata_core::youtube::chat::playback::ChatMessage;
use fermata_core::youtube::chat::playback::tail::{self, Page};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use super::{MOST_LINES, chat_file, item_chats};
use crate::media::{Library, Opened, blocking, lock};

/// A byte in the chat file, or a line of chat read online.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(transparent)]
// A JS number holds every size a chat file reaches.
pub struct ChatPlace(#[specta(type = u32)] pub(super) u64);

/// Chat in the order it arrived.
#[derive(Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LiveChatPage {
    /// Names the numbering of the places of chat read online, as a saved chat's index does. `None`
    /// for places in the recording's file.
    index: Option<u32>,
    /// Where older chat ends, 0 when nothing is older.
    from: ChatPlace,
    /// Where the next read continues.
    to: ChatPlace,
    messages: Vec<ChatMessage>,
}

impl From<Page> for LiveChatPage {
    fn from(page: Page) -> Self {
        Self {
            index: None,
            from: ChatPlace(page.from),
            to: ChatPlace(page.to),
            messages: page.messages,
        }
    }
}

impl From<Lines> for LiveChatPage {
    fn from(lines: Lines) -> Self {
        Self {
            index: Some(lines.index),
            from: ChatPlace(lines.from.into()),
            to: ChatPlace(lines.to.into()),
            messages: lines.messages,
        }
    }
}

/// The newest `lines` lines of chat that the item's recording collected, or those that end at
/// `before`. `None` until the first chat arrives.
#[tauri::command]
#[specta::specta]
pub async fn live_chat_last(
    item: ItemId,
    before: Option<ChatPlace>,
    lines: u32,
    opened: State<'_, Opened>,
) -> Result<Option<LiveChatPage>, String> {
    blocking(opened, move |library| {
        read(
            &library,
            item,
            |path, lines| tail::last(path, before.map(|place| place.0), lines),
            lines,
        )
    })
    .await
}

/// The chat collected since `from`, where an earlier page ended. A page that starts elsewhere
/// replaces what was read before, since the file is another one.
#[tauri::command]
#[specta::specta]
pub async fn live_chat_after(
    item: ItemId,
    from: ChatPlace,
    lines: u32,
    opened: State<'_, Opened>,
) -> Result<Option<LiveChatPage>, String> {
    blocking(opened, move |library| {
        read(
            &library,
            item,
            |path, lines| tail::after(path, from.0, lines),
            lines,
        )
    })
    .await
}

fn read(
    library: &Library,
    item: ItemId,
    page: impl FnOnce(&std::path::Path, usize) -> std::io::Result<Page>,
    lines: u32,
) -> Result<Option<LiveChatPage>, String> {
    let Some(path) = file(library, item)? else {
        return Ok(None);
    };
    let page = page(&path, lines.min(MOST_LINES) as usize)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    library.pictures.show(library, item, &page.messages);
    Ok(Some(page.into()))
}

/// The messages from `from` up to `to`, both where an earlier page or message began or ended.
/// None once the file is away.
pub(crate) fn between(
    library: &Library,
    item: ItemId,
    from: ChatPlace,
    to: ChatPlace,
) -> Vec<ChatMessage> {
    if from.0 >= to.0 {
        return Vec::new();
    }
    let Ok(Some(path)) = file(library, item) else {
        return Vec::new();
    };
    tail::between(&path, from.0, to.0).unwrap_or_default()
}

fn file(library: &Library, item: ItemId) -> Result<Option<PathBuf>, String> {
    if !library.connected() {
        return Err("the Archive is disconnected".to_owned());
    }
    let (root, path) = {
        let archive = lock(&library.archive);
        (archive.root().to_owned(), collected(&archive, item)?)
    };
    if let Some(path) = &path {
        chat_file(&root, path)?;
    }
    Ok(path)
}

/// The file that the item's collection appends to, the first realtime one the record lists, as the
/// collection picks it. It is listed before its first line.
fn collected(archive: &Archive, item: ItemId) -> Result<Option<PathBuf>, String> {
    let (folder, chats) = item_chats(archive, item)?;
    Ok(chats
        .into_iter()
        .find(|chat| (chat.chat.as_ref()).is_some_and(|source| source.mode == ChatMode::Realtime))
        .map(|chat| folder.join(&chat.file)))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};
    use std::io::Write;

    use fermata_core::archive::ChatView;

    use super::super::tests::{chat, library, say};
    use super::*;

    fn last(library: &Library, item: ItemId) -> Result<Option<LiveChatPage>, String> {
        read(
            library,
            item,
            |path, lines| tail::last(path, None, lines),
            100,
        )
    }

    fn ids(page: &LiveChatPage) -> Vec<&str> {
        (page.messages.iter())
            .map(|message| message.id.as_str())
            .collect()
    }

    #[test]
    fn follows_the_realtime_file_and_never_a_replay() {
        let realtime = chat(
            "live_chat.realtime.json",
            Some((ChatMode::Realtime, ChatView::Full)),
        );
        let (_dir, library, item, _) = library(vec![
            (
                chat("live_chat.json", Some((ChatMode::Replay, ChatView::Full))),
                vec![say("replay", 0)],
            ),
            (realtime, vec![say("a", 5_000)]),
        ]);
        let opened = last(&library, item).unwrap().unwrap();
        assert_eq!(ids(&opened), ["a"]);
        let folder = lock(&library.archive).item_folder(item).unwrap();
        // The collection keeps its own handle open for appending while the page reads.
        let mut file = OpenOptions::new()
            .append(true)
            .open(folder.join("live_chat.realtime.json"))
            .unwrap();
        write!(file, "{}\n{}", say("b", 1_000), &say("c", 6_000)[..20]).unwrap();
        let next = read(
            &library,
            item,
            |path, lines| tail::after(path, opened.to.0, lines),
            100,
        )
        .unwrap()
        .unwrap();
        assert_eq!((next.from, ids(&next)), (opened.to, vec!["b"]));
    }

    #[test]
    fn waits_for_the_first_chat_and_fails_while_the_file_is_away() {
        let (_dir, empty, item, _) = library(vec![]);
        assert_eq!(last(&empty, item), Ok(None));

        let (_dir, library, item, _) = library(vec![(
            chat(
                "live_chat.realtime.json",
                Some((ChatMode::Realtime, ChatView::Full)),
            ),
            vec![say("a", 0)],
        )]);
        let folder = lock(&library.archive).item_folder(item).unwrap();
        fs::remove_file(folder.join("live_chat.realtime.json")).unwrap();
        assert!(last(&library, item).is_err());
    }
}
