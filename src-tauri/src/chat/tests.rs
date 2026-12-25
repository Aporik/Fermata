use std::fs;

use fermata_core::MediaKind;
use fermata_core::archive::{self, Channel, ChatSource, Item, Live, Origin, Span};
use jiff::Timestamp;
use serde_json::json;

use super::*;

pub(crate) fn say(id: &str, ms: i64) -> String {
    json!({ "replayChatItemAction": {
        "actions": [{ "addChatItemAction": { "item": { "liveChatTextMessageRenderer": {
            "id": id,
            "message": { "runs": [{ "text": id }] },
            "authorName": { "simpleText": "Viewer" },
        }}}}],
        "videoOffsetTimeMsec": ms.to_string(),
    }})
    .to_string()
}

pub(super) fn chat(file: &str, source: Option<(ChatMode, ChatView)>) -> Attachment {
    Attachment {
        file: file.into(),
        kind: AttachmentKind::LiveChat,
        chat: source.map(|(mode, view)| ChatSource {
            mode,
            view,
            at: Timestamp::UNIX_EPOCH,
            gaps: vec![],
        }),
    }
}

/// A Library over a disposable Archive with a recorded live item that starts 60 seconds into
/// the broadcast and has `chats`, each written with its lines. The folder comes first, so a
/// destructuring `let` drops it last, after the Library closes its files.
pub(super) fn library(
    chats: Vec<(Attachment, Vec<String>)>,
) -> (tempfile::TempDir, Library, ItemId, VersionId) {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut workspace = fermata_core::index::Workspace::open(dir.path().join("index.db")).unwrap();
    let channel = Channel::new("Creator", vec![]);
    let _: archive::Saved = archive.create_channel(&channel, &mut workspace).unwrap();
    let mut media = archive
        .stage_media(MediaKind::Video, Origin::Recording)
        .unwrap();
    media.set_map(vec![Span {
        at: 0.0,
        broadcast: 60.0,
        length: 3_600.0,
        estimated: false,
    }]);
    fs::write(media.path(), b"payload").unwrap();
    let staged: Vec<_> = chats
        .into_iter()
        .map(|(attachment, lines)| {
            let staged = archive.stage_attachment(attachment).unwrap();
            fs::write(staged.path(), lines.join("\n") + "\n").unwrap();
            staged
        })
        .collect();
    let mut item = Item::new("Stream", None);
    item.live = Some(Live::Provisional);
    let _: archive::Saved = archive
        .create_item(channel.id(), &item, Some(&media), &staged, &mut workspace)
        .unwrap();
    drop((staged, workspace));
    let ids = (item.id(), media.version().id);
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    (dir, library, ids.0, ids.1)
}

fn ids(window: &ChatWindow) -> Vec<&str> {
    window
        .messages
        .iter()
        .map(|message| message.id.as_str())
        .collect()
}

#[test]
fn opens_the_full_replay_first_and_reads_windows_around_a_time() {
    let replay: Vec<_> = (0..10).map(|n| say(&format!("r{n}"), n * 1_000)).collect();
    let (_dir, library, item, version) = library(vec![
        (
            chat(
                "live_chat.realtime.json",
                Some((ChatMode::Realtime, ChatView::Full)),
            ),
            vec![say("realtime", 0)],
        ),
        (chat("live_chat.json", None), vec![say("yt-dlp", 0)]),
        (
            chat("live_chat-2.json", Some((ChatMode::Replay, ChatView::Full))),
            replay,
        ),
    ]);
    let archive = lock(&library.archive);
    assert_eq!(
        clock(&archive, item, version),
        ChatOpened {
            map: vec![ClockSpan {
                at: 0,
                broadcast: 60_000
            }]
        }
    );
    drop(archive);

    let index = index_of(&library, item).unwrap();
    assert!(index.index.path().ends_with("live_chat-2.json"));
    let around = window(&index, 3, 6).unwrap();
    assert_eq!(around.index, index.id);
    assert_eq!(ids(&around), ["r3", "r4", "r5"]);
    assert_eq!((around.total, around.from, around.to), (10, 3, 6));
    assert_eq!((around.first, around.last), (Some(3_000), Some(5_000)));
    let past = window(&index, 8, 20).unwrap();
    assert_eq!((past.from, past.to, ids(&past).len()), (8, 10, 2));
    let none = window(&index, 30, 40).unwrap();
    assert_eq!((none.from, none.to, none.first), (10, 10, None));
    // The same file is indexed once while it is unchanged.
    assert!(Arc::ptr_eq(&index, &index_of(&library, item).unwrap()));
    // A changed file is indexed again under another number, so the page reads it afresh.
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(index.index.path())
        .unwrap();
    std::io::Write::write_all(&mut file, (say("r10", 10_000) + "\n").as_bytes()).unwrap();
    drop(file);
    let changed = index_of(&library, item).unwrap();
    assert_ne!(changed.id, index.id);
    assert_eq!(window(&changed, 0, 20).unwrap().total, 11);
}

#[test]
fn falls_back_to_the_next_chat_when_one_cannot_be_read() {
    let (_dir, library, item, _) = library(vec![
        (
            chat(
                "live_chat.realtime.json",
                Some((ChatMode::Realtime, ChatView::Full)),
            ),
            vec![say("realtime", 0)],
        ),
        (chat("live_chat.json", None), vec![say("yt-dlp", 0)]),
    ]);
    let folder = lock(&library.archive).item_folder(item).unwrap();
    fs::remove_file(folder.join("live_chat.json")).unwrap();
    let index = index_of(&library, item).unwrap();
    assert_eq!(ids(&window(&index, 0, 5).unwrap()), ["realtime"]);
}

#[test]
fn chat_for_the_memory_is_read_whole_or_not_at_all() {
    let said: Vec<_> = (0..3).map(|n| say(&format!("m{n}"), n * 1_000)).collect();
    let (_dir, library, item, _) = library(vec![
        (chat("live_chat.json", None), said),
        (chat("live_chat-2.json", None), vec!["{}".into()]),
        (chat("live_chat-3.json", None), vec![say("gone", 0)]),
    ]);
    let folder = lock(&library.archive).item_folder(item).unwrap();
    fs::remove_file(folder.join("live_chat-3.json")).unwrap();
    let (counts, entries) = memory_chat(&library, item).unwrap();
    assert_eq!((counts.len(), entries.len()), (3, 3));

    let path = folder.join("live_chat.json");
    let index = ChatIndex::open(&path).unwrap();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(file.metadata().unwrap().len() / 2).unwrap();
    assert!(messages(&index).is_err());
}

#[test]
fn an_item_without_chat_has_none() {
    let (_dir, library, item, _) = library(vec![]);
    assert!(
        chat_files(&lock(&library.archive), item)
            .unwrap()
            .is_empty()
    );
    assert!(index_of(&library, item).is_err());
}

#[test]
fn counts_the_chat_of_each_slice_where_the_bar_plays_it() {
    let lines = [-500, 0, 9_999, 10_000, 25_000, 60_000, 64_000, 90_000];
    let (_dir, library, item, _) = library(vec![(
        chat("live_chat.json", None),
        lines.iter().map(|&ms| say(&ms.to_string(), ms)).collect(),
    )]);
    let kept = index_of(&library, item).unwrap();
    let counts = |map: &[ClockSpan], length| activity(&kept.index, map, length, 4);
    // What was said before the start or past the end is not on the bar.
    assert_eq!(counts(&[], 40_000), [2, 1, 1, 0]);
    // The bar leaves out the broadcast from 25 s to 60 s, inside its third slice.
    let cut = [
        ClockSpan {
            at: 0,
            broadcast: 0,
        },
        ClockSpan {
            at: 25_000,
            broadcast: 60_000,
        },
    ];
    assert_eq!(counts(&cut, 40_000), [2, 1, 2, 0]);
    let late = [ClockSpan {
        at: 0,
        broadcast: 60_000,
    }];
    assert_eq!(counts(&late, 40_000), [2, 0, 0, 1]);
    assert_eq!(counts(&[], 0), [0; 4]);
}
