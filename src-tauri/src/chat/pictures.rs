//! Fetches the pictures that chats show, each once for its channel, and keeps them in the
//! Archive. One thread fetches one picture at a time, signed out. What a chat shows now goes
//! first, then the rest of each chat that was saved or opened. Nothing about it is stored, so a
//! picture that a run did not reach is asked for when its chat is opened again.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use fermata_core::archive::{ChannelId, ItemId};
use fermata_core::youtube::Backoff;
use fermata_core::youtube::chat::playback::ChatMessage;
use fermata_core::youtube::chat::playback::picture::{ChatPicture, HOSTS, pictures};
use fermata_core::youtube::posts::http::{HttpImages, ImageError};
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;
use tauri::{State, ipc::Channel as Events};

use super::{chat_file, chat_files};
use crate::media::{Library, Opened, blocking, lock};

/// Between two pictures.
const GAP: Duration = Duration::from_secs(1);
/// How often the thread looks for a disconnected Archive to return.
const RECONNECT: Duration = Duration::from_secs(30);
/// The longest single wait, so time asleep, which a wait may not count, delays nothing long.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// Pictures of one channel's chat that the Archive keeps.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatPictures {
    channel: ChannelId,
    kept: Vec<KeptPicture>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KeptPicture {
    /// As a message names it.
    id: String,
    /// In the channel's `chat-pictures` folder.
    file: String,
}

/// What is still to fetch, and who is told of what arrived.
#[derive(Default)]
pub struct Pictures {
    state: Mutex<Wanted>,
    changed: Condvar,
    listeners: Mutex<Vec<Events<ChatPictures>>>,
}

type Picture = (ChannelId, ChatPicture);

#[derive(Default)]
struct Wanted {
    /// The next to fetch comes first.
    pictures: VecDeque<Picture>,
    /// Chats to read whole.
    chats: VecDeque<ItemId>,
    /// Chat files read whole, with their size then.
    read: HashSet<(PathBuf, u64)>,
    /// Of each channel whose kept pictures were looked up, those kept, waiting, or refused in
    /// this run, so each is asked for once.
    asked: HashMap<ChannelId, HashSet<String>>,
}

impl Wanted {
    /// Adds the pictures not asked for yet, and puts them before the others when `shown`.
    fn ask(&mut self, channel: ChannelId, found: Vec<ChatPicture>, shown: bool) {
        let asked = self.asked.entry(channel).or_default();
        let mut first = Vec::new();
        for picture in found {
            if !asked.insert(picture.id.clone()) {
                let waits = |(of, other): &Picture| *of == channel && other.id == picture.id;
                let Some(place) = self.pictures.iter().position(waits).filter(|_| shown) else {
                    continue;
                };
                self.pictures.remove(place);
            }
            if shown {
                first.push((channel, picture));
            } else {
                self.pictures.push_back((channel, picture));
            }
        }
        for picture in first.into_iter().rev() {
            self.pictures.push_front(picture);
        }
    }

    fn is_empty(&self) -> bool {
        self.pictures.is_empty() && self.chats.is_empty()
    }
}

impl Pictures {
    /// Asks for the pictures of `messages` of `item`, which a page is about to show.
    pub(super) fn show(&self, library: &Library, item: ItemId, messages: &[ChatMessage]) {
        let found: Vec<_> = (messages.iter().flat_map(ChatMessage::pictures))
            .cloned()
            .collect();
        if !found.is_empty()
            && let Some(channel) = self.channel(library, item)
        {
            lock(&self.state).ask(channel, found, true);
            self.changed.notify_all();
        }
    }

    /// Asks for every picture of the item's saved chat.
    pub(crate) fn collect(&self, item: ItemId) {
        let mut state = lock(&self.state);
        if !state.chats.contains(&item) {
            state.chats.push_back(item);
            self.changed.notify_all();
        }
    }

    /// The item's channel, once what it keeps is known. Without its index nothing could be kept.
    fn channel(&self, library: &Library, item: ItemId) -> Option<ChannelId> {
        let archive = lock(&library.archive);
        let channel = archive.catalog().items.get(&item)?.owner;
        let mut state = lock(&self.state);
        if let Entry::Vacant(asked) = state.asked.entry(channel) {
            let kept = archive.chat_pictures(channel).ok()?;
            asked.insert(kept.into_keys().collect());
        }
        Some(channel)
    }

    /// The next picture to fetch, reading a waiting chat when no picture waits. `None` when
    /// nothing waits.
    fn next(&self, library: &Library) -> Option<Picture> {
        loop {
            let item = {
                let mut state = lock(&self.state);
                if let Some(next) = state.pictures.pop_front() {
                    return Some(next);
                }
                state.chats.pop_front()?
            };
            if let Some(channel) = self.channel(library, item) {
                let found = self.read(library, item);
                lock(&self.state).ask(channel, found, false);
            }
        }
    }

    /// The pictures of the item's chat files that this run did not read yet.
    fn read(&self, library: &Library, item: ItemId) -> Vec<ChatPicture> {
        let (root, files) = {
            let archive = lock(&library.archive);
            let Ok(files) = chat_files(&archive, item) else {
                return Vec::new();
            };
            (archive.root().to_owned(), files)
        };
        (files.into_iter())
            .filter_map(|path| {
                chat_file(&root, &path).ok()?;
                let length = path.metadata().ok()?.len();
                let file = (path, length);
                if lock(&self.state).read.contains(&file) {
                    return None;
                }
                let found = pictures(&file.0).ok()?;
                lock(&self.state).read.insert(file);
                Some(found)
            })
            .flatten()
            .collect()
    }

    /// Fetches the next picture and keeps it. Returns whether there was one.
    pub(super) fn step(
        &self,
        library: &Library,
        limit: &mut Backoff,
        fetch: impl FnOnce(&str) -> Result<Vec<u8>, ImageError>,
    ) -> bool {
        let Some(wanted) = self.next(library) else {
            return false;
        };
        let started = Timestamp::now();
        match fetch(&wanted.1.url) {
            Ok(bytes) => {
                limit.succeeded(started);
                self.keep(library, wanted, &bytes);
            }
            Err(ImageError::Limited(429)) => {
                limit.throttled(Timestamp::now());
                lock(&self.state).pictures.push_front(wanted);
            }
            // YouTube no longer serves it, or not to anyone.
            Err(
                ImageError::Limited(_) | ImageError::Unavailable(_) | ImageError::Unsupported(_),
            ) => {}
            Err(ImageError::Transient(_)) => {
                let (channel, picture) = wanted;
                let mut state = lock(&self.state);
                if let Some(asked) = state.asked.get_mut(&channel) {
                    asked.remove(&picture.id);
                }
                // Opening its chat again finds it again.
                state.read.clear();
            }
        }
        true
    }

    fn keep(&self, library: &Library, wanted: Picture, bytes: &[u8]) {
        let (channel, picture) = &wanted;
        let saved = lock(&library.archive).save_chat_picture(*channel, &picture.id, bytes);
        match saved {
            Ok(Some(file)) => {
                let kept = ChatPictures {
                    channel: *channel,
                    kept: vec![KeptPicture {
                        id: picture.id.clone(),
                        file,
                    }],
                };
                lock(&self.listeners).retain(|listener| listener.send(kept.clone()).is_ok());
            }
            // Not a picture the page can show.
            Ok(None) => {}
            // It waits for the Archive to return.
            Err(_) if !library.refresh_connection() => {
                lock(&self.state).pictures.push_front(wanted);
            }
            // The next run asks again. A live chat would otherwise fetch it over and over.
            Err(error) => eprintln!("chat_pictures: {error}"),
        }
    }

    /// Waits until something is asked for.
    fn wait(&self) {
        let state = lock(&self.state);
        let _woken = self
            .changed
            .wait_while(state, |state| state.is_empty())
            .expect("mutex poisoned");
    }
}

/// Fetches what `library`'s chats ask for until the app quits. Holds back while the Archive is
/// away or `anonymous`, the signed-out context's backoff, lasts. A limit on pictures holds back
/// only pictures.
pub fn start(library: Arc<Library>, anonymous: Arc<Mutex<Backoff>>) {
    thread::spawn(move || {
        let images =
            HttpImages::with_allowed_prefixes(HOSTS.map(str::to_owned).into_iter().collect());
        let mut limit = Backoff::default();
        loop {
            library.pictures.wait();
            let now = Timestamp::now();
            let until = lock(&anonymous).until(now).max(limit.until(now));
            if let Some(until) = until {
                let left = Duration::try_from(now.duration_until(until)).unwrap_or_default();
                pause(left.min(LONGEST_WAIT));
            } else if !library.refresh_connection() {
                pause(RECONNECT);
            } else if (library.pictures).step(&library, &mut limit, |url| images.fetch_bytes(url)) {
                pause(GAP);
            }
        }
    });
}

fn pause(time: Duration) {
    #[expect(
        clippy::disallowed_methods,
        reason = "pacing waits for a time, not a condition"
    )]
    thread::sleep(time);
}

/// The pictures that the Archive keeps for the chat of `item`.
#[tauri::command]
#[specta::specta]
pub async fn chat_pictures(
    item: ItemId,
    opened: State<'_, Opened>,
) -> Result<ChatPictures, String> {
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let channel = (archive.catalog().items.get(&item))
            .ok_or("the item is not in the Archive")?
            .owner;
        let kept = archive
            .chat_pictures(channel)
            .map_err(|error| error.to_string())?;
        Ok(ChatPictures {
            channel,
            kept: (kept.into_iter())
                .map(|(id, file)| KeptPicture { id, file })
                .collect(),
        })
    })
    .await
}

/// Tells of each picture once the Archive keeps it.
#[tauri::command]
#[specta::specta]
pub fn subscribe_chat_pictures(
    on_event: Events<ChatPictures>,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    lock(&library.pictures.listeners).push(on_event);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use fermata_core::archive::{ChatMode, ChatView};
    use serde_json::json;

    use super::super::tests::{chat, library, say};
    use super::*;

    fn emoji(id: &str, ms: i64, pictures: &[&str]) -> String {
        let runs: Vec<_> = (pictures.iter())
            .map(|picture| {
                json!({ "emoji": {
                    "isCustomEmoji": true,
                    "shortcuts": [":_e:"],
                    "image": { "thumbnails": [
                        { "url": format!("https://yt3.ggpht.com/{picture}=w48"), "width": 48 },
                    ] },
                }})
            })
            .collect();
        json!({ "replayChatItemAction": {
            "actions": [{ "addChatItemAction": { "item": { "liveChatTextMessageRenderer": {
                "id": id, "message": { "runs": runs },
            }}}}],
            "videoOffsetTimeMsec": ms.to_string(),
        }})
        .to_string()
    }

    fn png(picture: &str) -> Vec<u8> {
        [b"\x89PNG\r\n\x1a\n", picture.as_bytes()].concat()
    }

    #[test]
    fn fetches_what_shows_first_and_every_picture_once() {
        let replay = chat("live_chat.json", Some((ChatMode::Replay, ChatView::Full)));
        let (_dir, library, item, _) = library(vec![(
            replay,
            vec![
                emoji("1", 1_000, &["a", "b"]),
                emoji("2", 2_000, &["gone", "a", "c"]),
                say("3", 3_000),
            ],
        )]);
        let of = &library.pictures;
        let mut limit = Backoff::default();
        let mut fetched = Vec::new();
        let mut step = |answer: Option<ImageError>| {
            let limited = matches!(answer, Some(ImageError::Limited(429)));
            let stepped = of.step(&library, &mut limit, |url| {
                let picture = url.trim_start_matches("https://yt3.ggpht.com/");
                fetched.push(picture.trim_end_matches("=w48").to_owned());
                answer.map_or_else(|| Ok(png(picture)), Err)
            });
            assert_eq!(limit.until(Timestamp::now()).is_some(), limited);
            stepped
        };
        of.collect(item);
        assert!(step(None));
        // The page then shows the second message.
        let shown = super::super::index_of(&library, item).unwrap();
        let shown = shown.index.read(1..2).unwrap();
        of.show(&library, item, &shown);
        assert!(step(Some(ImageError::Unavailable(404))));
        assert!(step(Some(ImageError::Limited(429))));
        assert!(step(None));
        assert!(step(Some(ImageError::Transient("offline".into()))));
        assert!(!step(None));
        // Opening it again asks only for what the network failed to bring.
        of.collect(item);
        assert!(step(None));
        assert!(!step(None));
        of.collect(item);
        assert!(!step(None));
        assert_eq!(fetched, ["a", "gone", "c", "c", "b", "b"]);

        let archive = lock(&library.archive);
        let channel = archive.catalog().items[&item].owner;
        let kept = archive.chat_pictures(channel).unwrap();
        assert_eq!(kept.keys().collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(archive.catalog().problems, []);
    }

    #[test]
    fn a_later_run_fetches_no_kept_picture() {
        let replay = chat("live_chat.json", Some((ChatMode::Replay, ChatView::Full)));
        let (_dir, library, item, _) =
            library(vec![(replay, vec![emoji("1", 1_000, &["a", "b"])])]);
        {
            let mut archive = lock(&library.archive);
            let channel = archive.catalog().items[&item].owner;
            archive.save_chat_picture(channel, "a", &png("a")).unwrap();
        }
        library.pictures.collect(item);
        let mut fetched = Vec::new();
        let mut limit = Backoff::default();
        while library.pictures.step(&library, &mut limit, |url| {
            fetched.push(url.to_owned());
            Ok(png("b"))
        }) {}
        assert_eq!(fetched, ["https://yt3.ggpht.com/b=w48"]);
    }

    #[test]
    fn a_picture_waits_for_the_archive_to_return() {
        let replay = chat("live_chat.json", Some((ChatMode::Replay, ChatView::Full)));
        let (dir, library, item, _) = library(vec![(replay, vec![emoji("1", 1_000, &["a"])])]);
        library.pictures.collect(item);
        let mut limit = Backoff::default();
        let marker = dir.path().join("archive/archive.json");
        let away = dir.path().join("away.json");
        let step = |limit: &mut Backoff, leaves: bool| {
            library.pictures.step(&library, limit, |_| {
                if leaves {
                    fs::rename(&marker, &away).unwrap();
                }
                Ok(png("a"))
            })
        };
        assert!(step(&mut limit, true));
        assert!(!library.connected());
        fs::rename(&away, &marker).unwrap();
        assert!(library.refresh_connection());
        assert!(step(&mut limit, false));
        assert!(!step(&mut limit, false));
        let archive = lock(&library.archive);
        let channel = archive.catalog().items[&item].owner;
        assert_eq!(archive.chat_pictures(channel).unwrap().len(), 1);
    }
}
