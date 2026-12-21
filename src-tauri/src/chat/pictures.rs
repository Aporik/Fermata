//! Fetches the pictures that chats show, each once for its channel, and keeps them in the
//! Archive. One thread fetches one picture at a time, signed out. What a chat shows now goes
//! first, then the rest of each chat that was saved or opened. Nothing about it is stored, so a
//! picture that a run did not reach is asked for when its chat is opened again.

use std::collections::{HashSet, VecDeque};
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
    /// Of messages that a page shows.
    shown: VecDeque<Picture>,
    /// Of the rest of the chats read whole.
    rest: VecDeque<Picture>,
    /// Chats to read whole.
    chats: VecDeque<ItemId>,
    /// Chat files read whole, with their size then.
    read: HashSet<(PathBuf, u64)>,
    /// Channels whose kept pictures are in `asked`.
    loaded: HashSet<ChannelId>,
    /// Kept, waiting, or refused by YouTube in this run, so each is asked for once.
    asked: HashSet<(ChannelId, String)>,
}

impl Wanted {
    fn ask(&mut self, channel: ChannelId, pictures: Vec<ChatPicture>, shown: bool) {
        for picture in pictures {
            let fresh = self.asked.insert((channel, picture.id.clone()));
            if shown && !fresh {
                // It waited behind another chat.
                let waiting = |(of, other): &Picture| *of == channel && other.id == picture.id;
                let Some(place) = self.rest.iter().position(waiting) else {
                    continue;
                };
                self.rest.remove(place);
            } else if !fresh {
                continue;
            }
            let queue = if shown {
                &mut self.shown
            } else {
                &mut self.rest
            };
            queue.push_back((channel, picture));
        }
    }
}

impl Pictures {
    /// Asks for the pictures of `messages` of `item`, which a page is about to show.
    pub(super) fn show(&self, library: &Library, item: ItemId, messages: &[ChatMessage]) {
        let found: Vec<_> = (messages.iter().flat_map(ChatMessage::pictures))
            .cloned()
            .collect();
        if !found.is_empty() {
            self.ask(library, item, found, true);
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

    fn ask(&self, library: &Library, item: ItemId, found: Vec<ChatPicture>, shown: bool) {
        let (channel, kept) = {
            let archive = lock(&library.archive);
            let Some(entry) = archive.catalog().items.get(&item) else {
                return;
            };
            let channel = entry.owner;
            if lock(&self.state).loaded.contains(&channel) {
                (channel, None)
            } else {
                // Without its index nothing could be kept.
                let Ok(kept) = archive.chat_pictures(channel) else {
                    return;
                };
                (channel, Some(kept))
            }
        };
        let mut state = lock(&self.state);
        if let Some(kept) = kept
            && state.loaded.insert(channel)
        {
            let kept = kept.into_keys().map(|id| (channel, id));
            state.asked.extend(kept);
        }
        state.ask(channel, found, shown);
        self.changed.notify_all();
    }

    /// The next picture to fetch, reading a waiting chat when no picture waits. `None` when
    /// nothing waits.
    fn next(&self, library: &Library) -> Option<Picture> {
        loop {
            let item = {
                let mut state = lock(&self.state);
                let next = state.shown.pop_front().or_else(|| state.rest.pop_front());
                if next.is_some() {
                    return next;
                }
                state.chats.pop_front()?
            };
            for found in self.read(library, item) {
                self.ask(library, item, found, false);
            }
        }
    }

    /// The pictures of each chat file of `item` that this run did not read yet.
    fn read(&self, library: &Library, item: ItemId) -> Vec<Vec<ChatPicture>> {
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
                let found = pictures(&file.0, &|| false).ok()?;
                lock(&self.state).read.insert(file);
                Some(found)
            })
            .collect()
    }

    /// Lets `picture` be asked for again.
    fn forget(&self, (channel, picture): Picture) {
        lock(&self.state).asked.remove(&(channel, picture.id));
    }

    /// Fetches the next picture and keeps it. Returns whether there was one.
    fn step(
        &self,
        library: &Library,
        limit: &Mutex<Backoff>,
        fetch: impl FnOnce(&str) -> Result<Vec<u8>, ImageError>,
    ) -> bool {
        let Some(wanted) = self.next(library) else {
            return false;
        };
        if !library.connected() {
            self.forget(wanted);
            return true;
        }
        let started = Timestamp::now();
        match fetch(&wanted.1.url) {
            Ok(bytes) => {
                lock(limit).succeeded(started);
                self.keep(library, wanted, &bytes);
            }
            Err(ImageError::Limited(429)) => {
                lock(limit).throttled(Timestamp::now());
                lock(&self.state).shown.push_front(wanted);
            }
            // YouTube no longer serves it, or not to anyone.
            Err(
                ImageError::Limited(_) | ImageError::Unavailable(_) | ImageError::Unsupported(_),
            ) => {}
            Err(ImageError::Transient(_)) => self.forget(wanted),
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
            Err(error) => {
                eprintln!("chat_pictures: {error}");
                self.forget(wanted);
            }
        }
    }

    /// Waits until something is asked for.
    fn wait(&self) {
        let state = lock(&self.state);
        let _woken = self
            .changed
            .wait_while(state, |state| {
                state.shown.is_empty() && state.rest.is_empty() && state.chats.is_empty()
            })
            .expect("mutex poisoned");
    }
}

/// Fetches what `library`'s chats ask for until the app quits. Holds back while `anonymous`, the
/// signed-out context's backoff, lasts. A limit on pictures holds back only pictures.
pub fn start(library: Arc<Library>, anonymous: Arc<Mutex<Backoff>>) {
    thread::spawn(move || {
        let images =
            HttpImages::with_allowed_prefixes(HOSTS.map(str::to_owned).into_iter().collect());
        let limit = Mutex::new(Backoff::default());
        loop {
            library.pictures.wait();
            let now = Timestamp::now();
            let until = [&*anonymous, &limit].map(|limit| lock(limit).until(now));
            if let Some(until) = until.into_iter().flatten().max() {
                let left = Duration::try_from(now.duration_until(until)).unwrap_or_default();
                rest(left.min(LONGEST_WAIT));
                continue;
            }
            let fetched = library
                .pictures
                .step(&library, &limit, |url| images.fetch_bytes(url));
            if fetched {
                rest(GAP);
            }
        }
    });
}

fn rest(time: Duration) {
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
        let limit = Mutex::new(Backoff::default());
        let mut fetched = Vec::new();
        let mut step = |answer: Option<ImageError>| {
            of.step(&library, &limit, |url| {
                let picture = url.trim_start_matches("https://yt3.ggpht.com/");
                fetched.push(picture.trim_end_matches("=w48").to_owned());
                answer.map_or_else(|| Ok(png(picture)), Err)
            })
        };
        of.collect(item);
        assert!(step(None));
        // The page then shows the second message.
        let shown = super::super::index_of(&library, item).unwrap();
        let shown = shown.index.read(1..2).unwrap();
        of.show(&library, item, &shown);
        assert!(step(Some(ImageError::Unavailable(404))));
        assert!(step(Some(ImageError::Limited(429))));
        assert!(lock(&limit).until(Timestamp::now()).is_some());
        assert!(step(None));
        assert!(step(Some(ImageError::Transient("offline".into()))));
        assert!(!step(None));
        // Another look asks only for what the network failed to bring.
        of.collect(item);
        assert!(!step(None));
        let first = super::super::index_of(&library, item).unwrap();
        of.show(&library, item, &first.index.read(0..3).unwrap());
        assert!(step(None));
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
        let limit = Mutex::new(Backoff::default());
        while library.pictures.step(&library, &limit, |url| {
            fetched.push(url.to_owned());
            Ok(png("b"))
        }) {}
        assert_eq!(fetched, ["https://yt3.ggpht.com/b=w48"]);
    }
}
