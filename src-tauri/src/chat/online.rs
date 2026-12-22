//! Chat of a video that plays online, read signed out from YouTube while its page asks for it.
//! Nothing of it is saved.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use fermata_core::archive::ItemId;
use fermata_core::import::Cancel;
use fermata_core::translation::Key;
use fermata_core::youtube::Backoff;
use fermata_core::youtube::chat::online::{Lines, LiveChat, OnlineChat, ReplayChat};
use fermata_core::youtube::chat::{Backed, Http, Request, Transport, TransportError};
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;
use tauri::State;

use super::live::{ChatPlace, LiveChatPage};
use super::{ChatWindow, MOST_LINES};
use crate::background::Background;
use crate::media::{Opened, blocking, lock};

/// How a page reads an online chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum OnlineChatKind {
    /// In the order it arrives, as from a recording.
    Live,
    /// At the player's position, as from a saved chat.
    Replay,
}

/// The one online chat that a page has open.
#[derive(Default)]
pub struct Online {
    page: Mutex<Page>,
    /// After HTTP 429. Apart from the anonymous context's, so watching never holds back the
    /// monitor.
    limit: Arc<Mutex<Backoff>>,
}

#[derive(Default)]
struct Page {
    /// Stops the page's requests.
    cancel: Cancel,
    item: Option<ItemId>,
    /// Once it opened.
    chat: Option<Arc<OnlineChat>>,
    /// Its lines in Korean, which no other chat reuses.
    korean: HashMap<Key, Option<String>>,
}

impl Online {
    /// Finds the chat of `video` for the page that [`Self::replace`] gave `cancel`.
    fn open(
        &self,
        cancel: &Cancel,
        video: &str,
        transport: Arc<dyn Transport>,
    ) -> Result<Option<OnlineChatKind>, String> {
        let chat = OnlineChat::open(transport, cancel.clone(), video)
            .map_err(|error| error.to_string())?;
        let mut page = lock(&self.page);
        let Some(chat) = chat.filter(|_| !cancel.is_cancelled()) else {
            return Ok(None);
        };
        let kind = match chat {
            OnlineChat::Live(_) => OnlineChatKind::Live,
            OnlineChat::Replay(_) => OnlineChatKind::Replay,
        };
        page.chat = Some(Arc::new(chat));
        Ok(Some(kind))
    }

    /// Ends the page's chat for one of `item`, and returns what stops that.
    fn replace(&self, item: ItemId) -> Cancel {
        let mut page = lock(&self.page);
        page.cancel.cancel();
        *page = Page {
            item: Some(item),
            ..Page::default()
        };
        page.cancel.clone()
    }

    fn close(&self, item: ItemId) {
        let mut page = lock(&self.page);
        if page.item == Some(item) {
            page.cancel.cancel();
            *page = Page::default();
        }
    }

    fn chat(&self, item: ItemId) -> Result<Arc<OnlineChat>, String> {
        let page = lock(&self.page);
        (page.chat.clone())
            .filter(|_| page.item == Some(item))
            .ok_or_else(|| "no online chat is open for the item".to_owned())
    }

    /// The item's chat while its lines are numbered by `index`.
    pub(super) fn numbered(&self, item: ItemId, index: u32) -> Option<Arc<OnlineChat>> {
        self.chat(item).ok().filter(|chat| chat.index() == index)
    }

    /// Keeps the Korean of a line until the page leaves its chat.
    pub(crate) fn keep_korean(&self, key: Key, korean: Option<String>) {
        lock(&self.page).korean.insert(key, korean);
    }

    /// What of `keys` was kept.
    pub(crate) fn korean(&self, keys: &[Key]) -> HashMap<Key, Option<String>> {
        let page = lock(&self.page);
        (keys.iter())
            .filter_map(|key| Some((*key, page.korean.get(key)?.clone())))
            .collect()
    }
}

/// Sends signed out, unless the anonymous context or watching itself is limited.
struct Anonymous {
    http: Http,
    context: Arc<Mutex<Backoff>>,
    limit: Arc<Mutex<Backoff>>,
}

impl Transport for Anonymous {
    fn send(&self, request: &Request) -> Result<String, TransportError> {
        if lock(&self.context).until(Timestamp::now()).is_some() {
            return Err(TransportError::HeldBack);
        }
        let backed = Backed {
            transport: &self.http,
            backoff: &self.limit,
        };
        backed.send(request)
    }

    fn signed_in(&self) -> bool {
        false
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

impl From<Lines> for ChatWindow {
    fn from(lines: Lines) -> Self {
        Self {
            index: lines.index,
            total: lines.total,
            from: lines.from,
            to: lines.to,
            first: Some(lines.first),
            last: Some(lines.last),
            messages: lines.messages,
        }
    }
}

/// Looks on YouTube for the chat of an item that plays online. Null when a signed-out viewer sees
/// none.
#[tauri::command]
#[specta::specta]
pub async fn open_online_chat(
    item: ItemId,
    opened: State<'_, Opened>,
    background: State<'_, Arc<Background>>,
) -> Result<Option<OnlineChatKind>, String> {
    let (_, context) = background.innertube();
    // Before any wait, so that a page that leaves meanwhile finds what it closes.
    let cancel = opened.inner().clone()?.online.replace(item);
    blocking(opened, move |library| {
        let video = (lock(&library.archive).catalog().items.get(&item))
            .and_then(|entry| entry.record.youtube_source())
            .map(|source| source.id.clone())
            .ok_or("the item is not from YouTube")?;
        let transport = Anonymous {
            http: Http::default(),
            context,
            limit: library.online.limit.clone(),
        };
        library.online.open(&cancel, &video, Arc::new(transport))
    })
    .await
}

/// The page no longer shows the item's online chat, so nothing more is asked for it.
#[tauri::command]
#[specta::specta]
pub fn close_online_chat(item: ItemId, opened: State<'_, Opened>) -> Result<(), String> {
    opened.inner().clone()?.online.close(item);
    Ok(())
}

/// `item_chat_window` of a replay online.
#[tauri::command]
#[specta::specta]
pub async fn online_chat_window(
    item: ItemId,
    at: i32,
    before: u32,
    after: u32,
    opened: State<'_, Opened>,
) -> Result<ChatWindow, String> {
    replay(opened, item, move |chat| {
        chat.window(at, before.min(MOST_LINES / 2), after.min(MOST_LINES / 2))
    })
    .await
}

/// `item_chat_lines` of a replay online.
#[tauri::command]
#[specta::specta]
pub async fn online_chat_lines(
    item: ItemId,
    from: u32,
    to: u32,
    opened: State<'_, Opened>,
) -> Result<ChatWindow, String> {
    replay(opened, item, move |chat| {
        chat.lines(from, to.min(from.saturating_add(MOST_LINES)))
    })
    .await
}

/// `live_chat_last` of a broadcast online.
#[tauri::command]
#[specta::specta]
pub async fn online_live_chat_last(
    item: ItemId,
    before: Option<ChatPlace>,
    lines: u32,
    opened: State<'_, Opened>,
) -> Result<LiveChatPage, String> {
    live(opened, item, move |chat| {
        chat.last(before.map(line), lines.min(MOST_LINES))
    })
    .await
}

/// `live_chat_after` of a broadcast online.
#[tauri::command]
#[specta::specta]
pub async fn online_live_chat_after(
    item: ItemId,
    from: ChatPlace,
    lines: u32,
    opened: State<'_, Opened>,
) -> Result<LiveChatPage, String> {
    live(opened, item, move |chat| {
        chat.after(line(from), lines.min(MOST_LINES))
    })
    .await
}

fn line(place: ChatPlace) -> u32 {
    u32::try_from(place.0).unwrap_or(u32::MAX)
}

async fn replay(
    opened: State<'_, Opened>,
    item: ItemId,
    read: impl FnOnce(&ReplayChat) -> Result<Lines, fermata_core::youtube::chat::Error> + Send + 'static,
) -> Result<ChatWindow, String> {
    blocking(opened, move |library| {
        match &*library.online.chat(item)? {
            OnlineChat::Replay(chat) => read(chat)
                .map(ChatWindow::from)
                .map_err(|error| error.to_string()),
            OnlineChat::Live(_) => Err("the broadcast is live".to_owned()),
        }
    })
    .await
}

async fn live(
    opened: State<'_, Opened>,
    item: ItemId,
    read: impl FnOnce(&LiveChat) -> Lines + Send + 'static,
) -> Result<LiveChatPage, String> {
    blocking(opened, move |library| {
        match &*library.online.chat(item)? {
            OnlineChat::Live(chat) => Ok(read(chat).into()),
            OnlineChat::Replay(_) => Err("the broadcast is over".to_owned()),
        }
    })
    .await
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::super::tests::{library, say};
    use super::*;
    use crate::media::Library;

    /// A replay of two messages, a second apart, for every video but `gone`.
    struct Replay;

    impl Transport for Replay {
        fn send(&self, request: &Request) -> Result<String, TransportError> {
            let next =
                |token: &str| json!([{ "reloadContinuationData": { "continuation": token } }]);
            let view = |title: &str, selected: bool| {
                json!({
                    "title": title,
                    "selected": selected,
                    "continuation": { "reloadContinuationData": { "continuation": title } },
                })
            };
            let (watch, full) = match request {
                Request::Watch { video } if video == "gone" => {
                    return Err(TransportError::Status(429));
                }
                Request::Watch { .. } => (true, false),
                Request::Replay { continuation, .. } => (false, continuation == "Live chat replay"),
                request => panic!("a replay sent {request:?}"),
            };
            if watch {
                let data = json!({ "contents": { "twoColumnWatchNextResults": {
                    "conversationBar": { "liveChatRenderer": {
                        "isReplay": true, "continuations": next("Top chat replay"),
                    }},
                }}});
                return Ok(format!("<script>var ytInitialData = {data};</script>"));
            }
            let lines = [say("空が好きです", 0), say("また明日ね", 1_000)];
            let actions: Vec<serde_json::Value> = (lines.iter())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            Ok(json!({ "continuationContents": { "liveChatContinuation": {
                "actions": actions,
                "header": { "liveChatHeaderRenderer": { "viewSelector": {
                    "sortFilterSubMenuRenderer": { "subMenuItems": [
                        view("Top chat replay", !full), view("Live chat replay", full),
                    ]},
                }}},
            }}})
            .to_string())
        }

        fn signed_in(&self) -> bool {
            false
        }
    }

    /// Opens a replay of two Japanese lines for `item`, and returns its index.
    pub(crate) fn open_replay(library: &Library, item: ItemId) -> u32 {
        let cancel = library.online.replace(item);
        let kind = library.online.open(&cancel, "video", Arc::new(Replay));
        assert_eq!(kind, Ok(Some(OnlineChatKind::Replay)));
        let OnlineChat::Replay(chat) = &*library.online.chat(item).unwrap() else {
            unreachable!("it opened a replay");
        };
        chat.window(0, 10, 10).unwrap().index
    }

    #[test]
    fn a_page_reads_its_own_chat_until_it_closes_or_another_opens() {
        let (_dir, library, item, _) = library(vec![]);
        let index = open_replay(&library, item);
        let chat = super::super::known(&library, item, index).unwrap();
        assert!(!chat.is_saved());
        assert_eq!(
            (chat.position(0), chat.read(1..9).unwrap().len()),
            (Some(1), 1)
        );

        let other = fermata_core::archive::Item::new("Other", None).id();
        // A page that already left closes nothing of the next one.
        library.online.close(other);
        assert!(library.online.chat(item).is_ok());
        let cancel = library.online.replace(other);
        assert!((library.online.open(&cancel, "gone", Arc::new(Replay))).is_err());
        assert!(library.online.chat(item).is_err());

        open_replay(&library, item);
        library.online.close(item);
        assert!(library.online.chat(item).is_err());
        assert!(super::super::known(&library, item, index).is_none());
        // A page that left before its chat opened sends nothing for it.
        let cancel = library.online.replace(item);
        library.online.close(item);
        assert!((library.online.open(&cancel, "video", Arc::new(Replay))).is_err());
    }
}
