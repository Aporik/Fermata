//! Opens a generated 12-hour chat of 500,000 messages, as the player does, and checks that the
//! index stays small and that a window reads fast. Run it with `mise run check:chat-scale`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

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
