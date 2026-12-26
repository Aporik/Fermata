//! Chat of a video that plays online, read signed out from YouTube while its page asks for it.
//! Its messages are not saved. The pictures they show are kept under the item's channel.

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
use crate::media::{Library, Opened, blocking, lock};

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
    blocking(opened, move |library| shown_replay(&library, item, read)).await
}

fn shown_replay(
    library: &Library,
    item: ItemId,
    read: impl FnOnce(&ReplayChat) -> Result<Lines, fermata_core::youtube::chat::Error>,
) -> Result<ChatWindow, String> {
    let lines = match &*library.online.chat(item)? {
        OnlineChat::Replay(chat) => read(chat).map_err(|error| error.to_string())?,
        OnlineChat::Live(_) => return Err("the broadcast is live".to_owned()),
    };
    library.pictures.show(library, item, &lines.messages);
    Ok(lines.into())
}

async fn live(
    opened: State<'_, Opened>,
    item: ItemId,
    read: impl FnOnce(&LiveChat) -> Lines + Send + 'static,
) -> Result<LiveChatPage, String> {
    blocking(opened, move |library| shown_live(&library, item, read)).await
}

fn shown_live(
    library: &Library,
    item: ItemId,
    read: impl FnOnce(&LiveChat) -> Lines,
) -> Result<LiveChatPage, String> {
    let lines = match &*library.online.chat(item)? {
        OnlineChat::Live(chat) => read(chat),
        OnlineChat::Replay(_) => return Err("the broadcast is over".to_owned()),
    };
    library.pictures.show(library, item, &lines.messages);
    Ok(lines.into())
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::super::tests::{library, say};
    use super::*;

    struct Chat {
        live: bool,
        actions: Vec<Value>,
    }

    impl Transport for Chat {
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
            let header = |full: bool| {
                json!({ "liveChatHeaderRenderer": { "viewSelector": {
                    "sortFilterSubMenuRenderer": { "subMenuItems": [
                        view("Top chat", !full), view("Live chat", full),
                    ]},
                }}})
            };
            let full = match request {
                Request::Watch { video } if video == "gone" => {
                    return Err(TransportError::Status(429));
                }
                Request::Watch { .. } => {
                    let data = json!({ "contents": { "twoColumnWatchNextResults": {
                        "conversationBar": { "liveChatRenderer": {
                            "isReplay": !self.live, "continuations": next("Top chat"),
                        }},
                    }}});
                    return Ok(format!("<script>var ytInitialData = {data};</script>"));
                }
                Request::LivePopout { .. } if self.live => {
                    let data = json!({ "contents": { "liveChatRenderer": {
                        "header": header(false),
                    }}});
                    return Ok(format!(
                        "<script>window[\"ytInitialData\"] = {data};</script>"
                    ));
                }
                Request::Live { continuation } if self.live => continuation == "Live chat",
                Request::Replay { continuation, .. } if !self.live => continuation == "Live chat",
                request => panic!("the chat sent {request:?}"),
            };
            Ok(json!({ "continuationContents": { "liveChatContinuation": {
                "actions": self.actions, "header": header(full),
            }}})
            .to_string())
        }

        fn signed_in(&self) -> bool {
            false
        }
    }

    fn japanese() -> Arc<Chat> {
        let lines = [say("空が好きです", 0), say("また明日ね", 1_000)];
        Arc::new(Chat {
            live: false,
            actions: (lines.iter())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect(),
        })
    }

    fn open(library: &Library, item: ItemId, chat: Arc<Chat>) -> OnlineChatKind {
        let cancel = library.online.replace(item);
        let kind = library.online.open(&cancel, "video", chat);
        kind.unwrap().unwrap()
    }

    /// Opens a replay of two Japanese lines for `item`, and returns its index.
    pub(crate) fn open_replay(library: &Library, item: ItemId) -> u32 {
        assert_eq!(open(library, item, japanese()), OnlineChatKind::Replay);
        let window = shown_replay(library, item, |chat| chat.window(0, 10, 10));
        window.unwrap().index
    }

    fn pictured() -> Vec<Value> {
        let image = |picture: &str| {
            json!({ "thumbnails": [
                { "url": format!("https://yt3.ggpht.com/{picture}=w96"), "width": 96 },
            ]})
        };
        let add = |renderer: &str, second: u32, mut message: Value| {
            message["id"] = json!(second.to_string());
            message["timestampUsec"] = json!((second * 1_000_000).to_string());
            json!({ "addChatItemAction": { "item": { renderer: message } } })
        };
        vec![
            add(
                "liveChatTextMessageRenderer",
                0,
                json!({ "message": { "runs": [{ "emoji": {
                    "isCustomEmoji": true, "shortcuts": [":_e:"], "image": image("emoji"),
                }}]}}),
            ),
            add(
                "liveChatTextMessageRenderer",
                1,
                json!({
                    "message": { "runs": [{ "text": "hi" }] },
                    "authorBadges": [{ "liveChatAuthorBadgeRenderer": {
                        "customThumbnail": image("badge"),
                    }}],
                }),
            ),
            add(
                "liveChatPaidStickerRenderer",
                2,
                json!({
                    "purchaseAmountText": { "simpleText": "¥500" }, "sticker": image("sticker"),
                }),
            ),
        ]
    }

    fn fetch(library: &Library) -> Vec<String> {
        let mut fetched = Vec::new();
        let mut limit = Backoff::default();
        while library.pictures.step(library, &mut limit, |url| {
            let picture = url.trim_start_matches("https://yt3.ggpht.com/");
            fetched.push(picture.trim_end_matches("=w96").to_owned());
            Ok([b"\x89PNG\r\n\x1a\n", url.as_bytes()].concat())
        }) {}
        fetched
    }

    fn kept(library: &Library, item: ItemId) -> Vec<String> {
        let archive = lock(&library.archive);
        let channel = archive.catalog().items[&item].owner;
        let kept = archive.chat_pictures(channel).unwrap();
        kept.into_keys().collect()
    }

    fn pictured_replay() -> Arc<Chat> {
        let actions = (pictured().into_iter().enumerate())
            .map(|(second, action)| {
                json!({ "replayChatItemAction": {
                    "actions": [action], "videoOffsetTimeMsec": (second * 1_000).to_string(),
                }})
            })
            .collect();
        Arc::new(Chat {
            live: false,
            actions,
        })
    }

    #[test]
    fn opening_online_chat_fetches_no_pictures() {
        let (_dir, library, item, _) = library(vec![]);
        assert_eq!(
            open(&library, item, pictured_replay()),
            OnlineChatKind::Replay
        );
        assert!(fetch(&library).is_empty());

        let live = Arc::new(Chat {
            live: true,
            actions: pictured(),
        });
        assert_eq!(open(&library, item, live), OnlineChatKind::Live);
        assert!(fetch(&library).is_empty());
    }

    #[test]
    fn a_replay_keeps_the_pictures_it_shows_once() {
        let (_dir, library, item, _) = library(vec![]);
        assert_eq!(
            open(&library, item, pictured_replay()),
            OnlineChatKind::Replay
        );

        let window = shown_replay(&library, item, |chat| chat.window(0, 1, 0)).unwrap();
        assert_eq!((window.from, window.to), (0, 1));
        assert_eq!(fetch(&library), ["emoji"]);
        shown_replay(&library, item, |chat| chat.lines(1, 3)).unwrap();
        assert_eq!(fetch(&library), ["badge", "sticker"]);
        assert_eq!(kept(&library, item), ["badge", "emoji", "sticker"]);

        shown_replay(&library, item, |chat| chat.window(0, 10, 10)).unwrap();
        assert!(fetch(&library).is_empty());
    }

    #[test]
    fn a_broadcast_keeps_the_pictures_it_shows_but_those_kept_before() {
        let (_dir, library, item, _) = library(vec![]);
        {
            let mut archive = lock(&library.archive);
            let channel = archive.catalog().items[&item].owner;
            let saved = archive.save_chat_picture(channel, "badge", b"\x89PNG\r\n\x1a\n");
            assert!(saved.unwrap().is_some());
        }
        let chat = Chat {
            live: true,
            actions: pictured(),
        };
        assert_eq!(open(&library, item, Arc::new(chat)), OnlineChatKind::Live);

        let last = shown_live(&library, item, |chat| chat.last(None, 1)).unwrap();
        assert_eq!(last.messages.len(), 1);
        assert_eq!(fetch(&library), ["sticker"]);
        shown_live(&library, item, |chat| chat.after(0, 3)).unwrap();
        assert_eq!(fetch(&library), ["emoji"]);
        assert_eq!(kept(&library, item), ["badge", "emoji", "sticker"]);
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
        assert!((library.online.open(&cancel, "gone", japanese())).is_err());
        assert!(library.online.chat(item).is_err());

        open_replay(&library, item);
        library.online.close(item);
        assert!(library.online.chat(item).is_err());
        assert!(super::super::known(&library, item, index).is_none());
        // A page that left before its chat opened sends nothing for it.
        let cancel = library.online.replace(item);
        library.online.close(item);
        assert!((library.online.open(&cancel, "video", japanese())).is_err());
    }
}
