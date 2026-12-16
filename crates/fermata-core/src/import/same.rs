//! When two copies of a thumbnail, a subtitle track, or a description are the same.
//!
//! - Thumbnails are the same when their bytes are identical.
//! - Descriptions are the same when their lines match after removing trailing whitespace and
//!   blank lines at either end.
//! - WebVTT and SubRip subtitles are the same when their cues have the same start, end, and text
//!   lines. Headers, styles, cue settings, and cue numbers are not compared. Other formats are
//!   never the same as another copy.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::Cancel;

pub(super) fn same_text(a: &str, b: &str) -> bool {
    lines(a).eq(lines(b))
}

pub(super) fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.trim_end()
        .lines()
        .map(str::trim_end)
        .skip_while(|line| line.is_empty())
}

/// One subtitle cue: start and end in milliseconds, and its text.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Cue {
    start: u64,
    end: u64,
    text: String,
}

/// Parses WebVTT or SubRip. `None` when a timing line does not parse or there is no cue.
pub(super) fn cues(text: &str) -> Option<Vec<Cue>> {
    let mut cues = Vec::new();
    let mut lines = text.lines().map(str::trim_end).peekable();
    while let Some(line) = lines.next() {
        let Some((start, rest)) = line.split_once("-->") else {
            continue;
        };
        let end = rest.split_whitespace().next()?;
        let mut body = Vec::new();
        while let Some(text) = lines.next_if(|line| !line.is_empty()) {
            body.push(text);
        }
        cues.push(Cue {
            start: millis(start.trim())?,
            end: millis(end)?,
            text: body.join("\n"),
        });
    }
    (!cues.is_empty()).then_some(cues)
}

/// `01:02:03.004`, `02:03.004`, or SubRip's `01:02:03,004`.
fn millis(time: &str) -> Option<u64> {
    let (clock, fraction) = time.split_once(['.', ','])?;
    let mut seconds = 0u64;
    for part in clock.split(':') {
        seconds = seconds.checked_mul(60)?.checked_add(part.parse().ok()?)?;
    }
    let fraction: u64 = fraction.get(..3)?.parse().ok()?;
    seconds.checked_mul(1000)?.checked_add(fraction)
}

/// Lowercase hex SHA-256 of a file. `None` when cancelled first.
pub(crate) fn sha256(path: &Path, cancel: Option<&Cancel>) -> io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        if cancel.is_some_and(Cancel::is_cancelled) {
            return Ok(None);
        }
        match file.read(&mut buffer)? {
            0 => return Ok(Some(format!("{:x}", hasher.finalize()))),
            read => hasher.update(&buffer[..read]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subtitle_cues_ignore_headers_settings_and_line_endings() {
        let vtt = "WEBVTT\nKind: captions\n\nNOTE x\n\n1\n00:01.000 --> 00:02.500 align:start\nHi\nthere\n";
        let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\nHi\r\nthere\r\n\r\n";
        assert_eq!(cues(vtt), cues(srt));
        assert!(cues(vtt).is_some());
        assert_ne!(cues(vtt), cues(&srt.replace("there", "where")));
        assert_eq!(cues("WEBVTT\n\n"), None);
        assert!(same_text("a  \r\nb\n\n", "\na\nb"));
        assert!(!same_text("a\nb", "a\n\nb"));
    }

    #[test]
    fn indentation_is_significant() {
        assert!(!same_text("  first\nsecond", "first\nsecond"));
        assert!(same_text(" \n  first  \nsecond\n ", "  first\nsecond"));
    }
}
