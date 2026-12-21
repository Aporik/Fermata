//! Reads a chat file that a realtime collection still appends to, in the order lines arrived.
//!
//! [`last`] reads back from an end and [`after`] reads on from there. Both stop at the last line
//! break, so a line still being written waits for the next read. Places are bytes in the file,
//! which hold while it grows. The saved chat's [`super::ChatIndex`] sorts by time and would
//! renumber its lines.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use super::{ChatMessage, MAX_LINE, adds_messages, offset_ms, parse_line, trim};

/// The first read back from an end, which grows until it holds enough lines.
const STEP: u64 = 256 << 10;
/// Most bytes one read holds. Above [`MAX_LINE`], so it always holds a whole readable line.
const MOST: u64 = 4 << 20;
const _: () = assert!(MOST > MAX_LINE as u64);

/// The lines from byte `from` up to byte `to`, and what they add, in the order they arrived.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// Where the lines before these end. 0 at the start of the file.
    pub from: u64,
    /// Where the next read continues.
    pub to: u64,
    pub messages: Vec<ChatMessage>,
}

/// The last lines that end by byte `before`, or in the whole file, up to `lines` of them that
/// add messages. The page can hold fewer, and `from` still says where to read on.
pub fn last(path: &Path, before: Option<u64>, lines: usize) -> io::Result<Page> {
    let mut file = File::open(path)?;
    let end = file.metadata()?.len();
    let end = before.map_or(end, |before| before.min(end));
    let mut size = STEP;
    loop {
        let start = end.saturating_sub(size);
        let bytes = read(&mut file, start, end)?;
        // Before the first line break lies the rest of a line that starts earlier.
        let skipped = if start == 0 {
            0
        } else {
            memchr::memchr(b'\n', &bytes).map_or(bytes.len(), |at| at + 1)
        };
        let whole = whole(&bytes).max(skipped);
        let from = start + skipped as u64;
        let mut found = adding(&bytes[skipped..whole], from);
        if found.len() < lines && start > 0 && size < MOST {
            size = (size * 4).min(MOST);
            continue;
        }
        let cut = found.len().saturating_sub(lines);
        let found = found.split_off(cut);
        return Ok(Page {
            from: match found.first() {
                Some(&(at, _)) if cut > 0 => at,
                // A line longer than one read holds is passed over.
                _ if skipped == bytes.len() => start,
                _ => from,
            },
            to: start + whole as u64,
            messages: messages(&found),
        });
    }
}

/// The lines from byte `from`, where an earlier page ended, up to the last line break. One page
/// holds at most [`MOST`] bytes, so read on until a page adds nothing. A file now shorter than
/// `from` is another file, whose `lines` last lines come instead, from another place.
pub fn after(path: &Path, from: u64, lines: usize) -> io::Result<Page> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    if length < from {
        drop(file);
        return last(path, None, lines);
    }
    let bytes = read(&mut file, from, length.min(from + MOST))?;
    let whole = match whole(&bytes) {
        // A line longer than one page is passed over, and its rest reads as a broken line.
        0 if bytes.len() as u64 == MOST => bytes.len(),
        whole => whole,
    };
    Ok(Page {
        from,
        to: from + whole as u64,
        messages: messages(&adding(&bytes[..whole], from)),
    })
}

/// What the lines from byte `from` up to byte `to` add, both where an earlier page began or ended.
/// Of more than one read holds only the last of it.
pub fn between(path: &Path, from: u64, to: u64) -> io::Result<Vec<ChatMessage>> {
    let start = from.max(to.saturating_sub(MOST));
    let mut file = File::open(path)?;
    let bytes = read(&mut file, start, to.max(start))?;
    let skipped = if start == from {
        0
    } else {
        memchr::memchr(b'\n', &bytes).map_or(bytes.len(), |at| at + 1)
    };
    let whole = whole(&bytes).max(skipped);
    Ok(messages(&adding(
        &bytes[skipped..whole],
        start + skipped as u64,
    )))
}

/// Bytes `from` up to `to`, or fewer when the file ends before.
fn read(file: &mut File, from: u64, to: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(from))?;
    file.take(to - from).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// How many of `bytes` end in a line break.
fn whole(bytes: &[u8]) -> usize {
    memchr::memrchr(b'\n', bytes).map_or(0, |at| at + 1)
}

/// The lines of `bytes` that add messages, with where each starts in the file.
fn adding(bytes: &[u8], from: u64) -> Vec<(u64, &[u8])> {
    let mut found = Vec::new();
    let mut at = from;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        let text = trim(line.strip_suffix(b"\n").unwrap_or(line));
        if text.len() <= MAX_LINE && adds_messages(text) {
            found.push((at, text));
        }
        at += line.len() as u64;
    }
    found
}

fn messages(lines: &[(u64, &[u8])]) -> Vec<ChatMessage> {
    let mut messages = Vec::new();
    for &(at, line) in lines {
        if let Some(ms) = offset_ms(line) {
            let place = u32::try_from(at).unwrap_or(u32::MAX);
            parse_line(line, place, ms, &mut messages);
        }
    }
    messages
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;

    use super::super::tests::{ids, say};
    use super::*;

    /// A chat file of `lines`, each with its line break.
    fn chat(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live_chat.realtime.json");
        fs::write(&path, "").unwrap();
        append(
            &path,
            &lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
        );
        (dir, path)
    }

    fn append(path: &Path, text: &str) {
        let mut file = File::options().append(true).open(path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn follows_appended_lines_in_the_order_they_arrived() {
        let (_dir, path) = chat(&[say("a", 1_000), say("b", 2_000)]);
        let opened = last(&path, None, 10).unwrap();
        assert_eq!((opened.from, ids(&opened.messages)), (0, vec!["a", "b"]));

        let nothing = after(&path, opened.to, 10).unwrap();
        assert_eq!((nothing.from, nothing.to), (opened.to, opened.to));
        assert!(nothing.messages.is_empty());

        // A reopened view adds older messages after newer ones.
        append(
            &path,
            &format!("{}\n{}\n", say("d", 4_000), say("c", 3_000)),
        );
        let next = after(&path, opened.to, 10).unwrap();
        assert_eq!(ids(&next.messages), ["d", "c"]);
        assert_eq!(next.messages[1].at, 3_000);
        assert_ne!(next.messages[0].line, next.messages[1].line);
        assert_eq!(next.to, fs::metadata(&path).unwrap().len());
    }

    #[test]
    fn reads_again_what_a_page_held() {
        let (_dir, path) = chat(&[say("a", 1_000), say("b", 2_000), say("c", 3_000)]);
        let page = last(&path, None, 10).unwrap();
        assert_eq!(between(&path, page.from, page.to).unwrap(), page.messages);
        let places: Vec<_> = page.messages.iter().map(|m| u64::from(m.line)).collect();
        assert_eq!(
            between(&path, places[1], places[2]).unwrap(),
            page.messages[1..2]
        );
        // The file became another one that ends before.
        assert!(between(&path, page.to, page.to + 10).unwrap().is_empty());
        assert!(between(&path, page.to, page.from).unwrap().is_empty());

        let most = usize::try_from(MOST).unwrap();
        append(
            &path,
            &format!("{}\n{}\n", "x".repeat(most), say("d", 4_000)),
        );
        let length = fs::metadata(&path).unwrap().len();
        assert_eq!(ids(&between(&path, 0, length).unwrap()), ["d"]);
    }

    #[test]
    fn a_torn_last_line_waits_for_its_line_break() {
        let (_dir, path) = chat(&[say("a", 1_000)]);
        let line = say("b", 2_000);
        // Cut inside a character.
        let torn = line.replace("\"b\"", "\"안녕\"");
        let cut = torn.find('녕').unwrap() + 1;
        let mut file = File::options().append(true).open(&path).unwrap();
        file.write_all(&torn.as_bytes()[..cut]).unwrap();
        let opened = last(&path, None, 10).unwrap();
        assert_eq!(ids(&opened.messages), ["a"]);
        assert!(after(&path, opened.to, 10).unwrap().messages.is_empty());

        file.write_all(&torn.as_bytes()[cut..]).unwrap();
        assert!(after(&path, opened.to, 10).unwrap().messages.is_empty());
        file.write_all(b"\n").unwrap();
        let next = after(&path, opened.to, 10).unwrap();
        assert_eq!(ids(&next.messages), ["안녕"]);

        // A failed write leaves half a line, and its retry starts a new one.
        append(&path, &format!("{}\n{line}\n", &line[..line.len() / 2]));
        assert_eq!(ids(&after(&path, next.to, 10).unwrap().messages), ["b"]);
    }

    #[test]
    fn reads_back_page_by_page_without_a_gap() {
        // Lines that add nothing lie between, more of them than the first step holds.
        let ticker = format!("{{\"x\":\"{}\"}}", "t".repeat(60_000));
        let mut lines = Vec::new();
        for n in 0..40 {
            lines.push(say(&format!("m{n}"), n * 1_000));
            lines.push(ticker.clone());
        }
        let (_dir, path) = chat(&lines);
        let mut page = last(&path, None, 7).unwrap();
        assert_eq!(page.messages.len(), 7);
        let mut read = page.messages.clone();
        while page.from > 0 {
            let older = last(&path, Some(page.from), 7).unwrap();
            assert_eq!(older.to, page.from);
            assert!(older.from < page.from);
            read.splice(0..0, older.messages.clone());
            page = older;
        }
        let expected: Vec<String> = (0..40).map(|n| format!("m{n}")).collect();
        assert_eq!(ids(&read), expected);
    }

    #[test]
    fn passes_over_a_line_longer_than_a_read() {
        let long = "x".repeat(usize::try_from(MOST).unwrap() * 2);
        let (_dir, path) = chat(&[say("a", 1_000), long, say("b", 2_000)]);
        let (mut at, mut on) = (0, Vec::new());
        loop {
            let page = after(&path, at, 10).unwrap();
            if page.to == at {
                break;
            }
            at = page.to;
            on.extend(page.messages);
        }
        assert_eq!(ids(&on), ["a", "b"]);

        let mut page = last(&path, None, 10).unwrap();
        let mut back = page.messages.clone();
        while page.from > 0 {
            page = last(&path, Some(page.from), 10).unwrap();
            back.splice(0..0, page.messages.clone());
        }
        assert_eq!(ids(&back), ["a", "b"]);
    }

    #[test]
    fn keeps_the_line_before_one_longer_than_a_read() {
        // The first read back from the long line's end starts inside `m`.
        let most = usize::try_from(MOST).unwrap();
        let earlier = "{\"x\":1}".to_owned();
        let m = say(&"m".repeat(2_000), 1_000);
        let long = "x".repeat(most - 1_000);
        let (_dir, path) = chat(&vec![earlier; 10]);
        append(&path, &format!("{m}\n{long}"));
        let mut page = last(&path, None, 10).unwrap();
        let mut back = page.messages.clone();
        while page.from > 0 {
            let older = last(&path, Some(page.from), 10).unwrap();
            assert!(older.from < page.from);
            back.splice(0..0, older.messages.clone());
            page = older;
        }
        assert_eq!(back.len(), 1);
    }

    #[test]
    fn a_shorter_file_starts_over_from_its_end() {
        let (_dir, path) = chat(&[say("a", 1_000), say("b", 2_000), say("c", 3_000)]);
        let opened = last(&path, None, 10).unwrap();
        fs::write(&path, format!("{}\n", say("z", 9_000))).unwrap();
        let next = after(&path, opened.to, 10).unwrap();
        assert_ne!(next.from, opened.to);
        assert_eq!(ids(&next.messages), ["z"]);
    }

    #[test]
    fn an_empty_or_missing_file_adds_nothing() {
        let (dir, path) = chat(&[]);
        assert_eq!(last(&path, None, 10).unwrap(), Page::default());
        assert_eq!(after(&path, 0, 10).unwrap(), Page::default());
        assert!(last(&dir.path().join("none"), None, 10).is_err());
    }
}
