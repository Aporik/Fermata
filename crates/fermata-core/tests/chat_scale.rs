//! Opens a generated 12-hour chat of 500,000 messages, as the player does, and checks that the
//! index stays small and that a window reads fast. Then reduces such a chat to what a replay lacks
//! and checks that memory stays far below the file's size. Run it with `mise run check:chat-scale`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fermata_core::archive::{
    Archive, Attachment, AttachmentKind, Channel, ChatMode, ChatSource, ChatView, Item, SourceId,
};
use fermata_core::index::Workspace;
use fermata_core::youtube::chat::live;
use fermata_core::youtube::chat::playback::ChatIndex;

/// Counts the bytes this test binary holds, and the most it held.
struct Counting;

static HELD: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to `System` unchanged. The counters only observe.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let held = HELD.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(held, Ordering::Relaxed);
        // SAFETY: the caller's contract passes through.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract passes through.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MESSAGES: u32 = 500_000;
const HOURS: u32 = 12;
const MIB: usize = 1 << 20;

/// A text message shaped like what YouTube serves, about 1 KB.
fn message(number: u32, ms: u32) -> String {
    format!(
        concat!(
            r#"{{"clickTrackingParams":"CAEQl98BIhMI{number:010}","replayChatItemAction":{{"actions":[{{"#,
            r#""clickTrackingParams":"CAEQl98BIhMI{number:010}","addChatItemAction":{{"item":{{"#,
            r#""liveChatTextMessageRenderer":{{"message":{{"runs":[{{"text":"message {number} "}},"#,
            r#"{{"emoji":{{"emojiId":"😀","shortcuts":[":grinning:"],"searchTerms":["grinning"],"#,
            r#""image":{{"thumbnails":[{{"url":"https://example.invalid/emoji.svg"}}],"#,
            r#""accessibility":{{"accessibilityData":{{"label":"😀"}}}}}}}}}}]}},"#,
            r#""authorName":{{"simpleText":"Viewer {author}"}},"authorPhoto":{{"thumbnails":["#,
            r#"{{"url":"https://example.invalid/photo-{author}-s32.jpg","width":32,"height":32}},"#,
            r#"{{"url":"https://example.invalid/photo-{author}-s64.jpg","width":64,"height":64}}]}},"#,
            r#""contextMenuEndpoint":{{"clickTrackingParams":"CAEQl98BIhMI{number:010}","#,
            r#""commandMetadata":{{"webCommandMetadata":{{"ignoreNavigation":true}}}},"#,
            r#""liveChatItemContextMenuEndpoint":{{"params":"Q2g0S0dnb1lRMmhuZ{number:010}"}}}},"#,
            r#""id":"ChwKGkNMbV{number:010}","timestampUsec":"17000000{ms:010}000","#,
            r#""authorExternalChannelId":"UC{author:022}","contextMenuAccessibility":{{"#,
            r#""accessibilityData":{{"label":"Chat actions"}}}},"timestampText":{{"simpleText":"0:00"}}}}}},"#,
            r#""clientId":"CLmP{number:010}"}}}}],"videoOffsetTimeMsec":"{ms}"}}}}"#,
        ),
        number = number,
        ms = ms,
        author = number % 9_973,
    )
}

fn megabytes(bytes: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "a report")]
    let megabytes = bytes as f64 / MIB as f64;
    megabytes
}

#[test]
#[ignore = "writes about 600 MB; run with `mise run check:chat-scale`"]
fn a_twelve_hour_chat_opens_with_a_small_index_and_fast_windows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live_chat.json");
    let mut file = BufWriter::with_capacity(MIB, File::create(&path).unwrap());
    let span = HOURS * 3_600_000;
    for number in 0..MESSAGES {
        writeln!(file, "{}", message(number, number * (span / MESSAGES))).unwrap();
        // Tickers and deletions are not messages.
        if number % 100 == 0 {
            writeln!(
                file,
                r#"{{"replayChatItemAction":{{"actions":[{{"markChatItemAsDeletedAction":{{"targetItemId":"x"}}}}],"videoOffsetTimeMsec":"{}"}}}}"#,
                number * (span / MESSAGES)
            )
            .unwrap();
        }
    }
    file.into_inner().unwrap().sync_all().unwrap();
    let size = usize::try_from(path.metadata().unwrap().len()).unwrap();

    let before = HELD.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let started = Instant::now();
    let index = ChatIndex::open(&path).unwrap();
    let opened = started.elapsed();
    let peak = PEAK.load(Ordering::Relaxed) - before;
    let held = HELD.load(Ordering::Relaxed) - before;
    assert_eq!(index.len(), MESSAGES as usize);

    let mut slowest = Duration::ZERO;
    let mut window_peak = 0;
    for step in 0..50 {
        let at = i32::try_from(step * (span / 50)).unwrap();
        let position = index.position(at);
        let base = HELD.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let started = Instant::now();
        let messages = index
            .read(position.saturating_sub(150)..position + 300)
            .unwrap();
        slowest = slowest.max(started.elapsed());
        window_peak = window_peak.max(PEAK.load(Ordering::Relaxed) - base);
        assert!(!messages.is_empty());
        assert!(messages.windows(2).all(|pair| pair[0].at <= pair[1].at));
    }

    println!(
        "file {:.0} MB, opened in {opened:.2?}, index {:.1} MB held, {:.1} MB peak while opening, \
         slowest window of 450 lines {slowest:.2?} with {:.1} MB peak",
        megabytes(size),
        megabytes(held),
        megabytes(peak),
        megabytes(window_peak),
    );
    // 16 bytes a message, independent of the file's size.
    assert!(index.heap_bytes() <= MESSAGES as usize * 16);
    assert!(held <= 10 * MIB, "the index holds {held} bytes");
    // The sort's buffer and the read buffer on top of the index.
    assert!(peak <= 32 * MIB, "opening held {peak} bytes at most");
    assert!(
        window_peak <= 8 * MIB,
        "a window held {window_peak} bytes at most"
    );
    assert!(opened < Duration::from_secs(10), "opening took {opened:?}");
    assert!(
        slowest < Duration::from_millis(250),
        "a window took {slowest:?}"
    );
}

/// Writes every message that `held` picks, and a deletion of one message in 100.
fn write_chat(path: &Path, held: impl Fn(u32) -> bool) -> io::Result<()> {
    let mut file = BufWriter::with_capacity(MIB, File::create(path)?);
    for number in (0..MESSAGES).filter(|number| held(*number)) {
        writeln!(file, "{}", message(number, number * 86))?;
        if number % 100 == 0 {
            writeln!(
                file,
                r#"{{"replayChatItemAction":{{"actions":[{{"markChatItemAsDeletedAction":{{"targetItemId":"ChwKGkNMbV{number:010}"}}}}]}}}}"#
            )?;
        }
    }
    file.into_inner()?.sync_all()
}

/// Reduces a realtime chat of 500,000 messages against a replay with the messages that `held`
/// picks. Returns how many lines stay, and the most bytes it held.
fn reduce(held: fn(u32) -> bool) -> (usize, usize) {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
    let _ = archive.create_channel(&channel, &mut workspace).unwrap();
    let chat = |file: &str, mode| Attachment {
        file: file.to_owned(),
        kind: AttachmentKind::LiveChat,
        chat: Some(ChatSource {
            mode,
            view: ChatView::Full,
            at: "2026-12-17T00:00:00Z".parse().unwrap(),
            gaps: Vec::new(),
        }),
    };
    let staged = [
        chat("live_chat.realtime.json", ChatMode::Realtime),
        chat("live_chat.json", ChatMode::Replay),
    ]
    .map(|chat| archive.stage_attachment(chat).unwrap());
    write_chat(staged[0].path(), |_| true).unwrap();
    write_chat(staged[1].path(), held).unwrap();
    let size = fs::metadata(staged[0].path()).unwrap().len();
    let item = Item::new("Live", Some(SourceId::youtube("live-video")));
    let _ = archive
        .create_item(channel.id(), &item, None, &staged, &mut workspace)
        .unwrap();
    let path = (archive.item_folder(item.id()).unwrap()).join("live_chat.realtime.json");
    let (archive, workspace) = (Mutex::new(archive), Mutex::new(workspace));

    let before = HELD.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let started = Instant::now();
    live::reduce(&archive, &workspace, item.id()).unwrap();
    let took = started.elapsed();
    let peak = PEAK.load(Ordering::Relaxed) - before;
    let kept = match File::open(&path) {
        Ok(file) => BufReader::new(file).split(b'\n').count(),
        Err(error) => {
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
            0
        }
    };
    println!(
        "reduced {:.0} MB to {kept} lines in {took:.2?}, {:.1} MB peak",
        megabytes(usize::try_from(size).unwrap()),
        megabytes(peak),
    );
    (kept, peak)
}

#[test]
#[ignore = "writes about 2 GB; run with `mise run check:chat-scale`"]
fn reducing_a_twelve_hour_chat_holds_no_message_text() {
    // Each message that the replay lacks stays with its deletion.
    let (kept, peak) = reduce(|number| number % 100 != 0);
    assert_eq!(kept, MESSAGES as usize / 100 * 2);
    assert!(peak <= 128 * MIB, "reducing held {peak} bytes at most");

    let (kept, peak) = reduce(|_| true);
    assert_eq!(kept, 0);
    assert!(peak <= 128 * MIB, "reducing held {peak} bytes at most");
}
