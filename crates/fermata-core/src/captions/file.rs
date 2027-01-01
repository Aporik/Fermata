//! Caption files as served, read into cues on their own seconds. Files stay unchanged on disk.

use std::ops::Range;

use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};

use super::{Line, caption_clock};
use crate::archive::music::SetlistTime;
use crate::archive::{Attachment, AttachmentKind, Item};
use crate::music::{On, place};

/// How long an LRC line lasts at most, since LRC gives no end.
const LYRIC_MS: u64 = 10_000;

/// A caption file's format, named by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// YouTube's timed text, which yt-dlp saves as `srv3`.
    Srv3,
    WebVtt,
    SubRip,
    /// Advanced SubStation Alpha, and SubStation Alpha before it.
    Ass,
    Lrc,
}

impl Format {
    /// The format of a file named `name`, by its extension in any case.
    pub fn of(name: &str) -> Option<Self> {
        let (_, extension) = name.rsplit_once('.')?;
        Some(match extension.to_ascii_lowercase().as_str() {
            "srv3" => Self::Srv3,
            "vtt" => Self::WebVtt,
            "srt" => Self::SubRip,
            "ass" | "ssa" => Self::Ass,
            "lrc" => Self::Lrc,
            _ => return None,
        })
    }
}

/// One cue on its file's seconds, with plain text in lines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// The rows of a caption attachment from its file's bytes. `None` for an attachment that holds
/// no captions or a format Fermata does not read.
pub fn read(item: &Item, attachment: &Attachment, bytes: &[u8]) -> Option<Vec<Line>> {
    Some(rows(item, cues(attachment, bytes)?))
}

/// The cues of a caption attachment from its file's bytes, as [`parse`] reads them. `None` for an
/// attachment that holds no captions or a format Fermata does not read.
pub fn cues(attachment: &Attachment, bytes: &[u8]) -> Option<Vec<Cue>> {
    let automatic = match attachment.kind {
        AttachmentKind::Subtitles(_) => false,
        AttachmentKind::AutomaticCaptions(_) => true,
        _ => return None,
    };
    let format = Format::of(&attachment.file)?;
    Some(parse(format, &decode(bytes), automatic))
}

/// Caption rows from cues on their file's seconds. Those count the online video's own seconds
/// and place through R6's remote VOD rule, except on an item Fermata never downloaded, where they
/// count the item's clock. They come in order of their start on the item's clock, then unplaced
/// ones by their own seconds.
pub fn rows(item: &Item, cues: impl IntoIterator<Item = Cue>) -> Vec<Line> {
    let clock = caption_clock(item);
    let lines = cues.into_iter().map(|cue| Line {
        start: SetlistTime {
            clock,
            seconds: cue.start,
        },
        end: SetlistTime {
            clock,
            seconds: cue.end,
        },
        text: cue.text,
    });
    let mut placed: Vec<_> = lines
        .map(|line| (place(item, line.start, On::Item, false), line))
        .collect();
    let key = |(at, line): &(Option<f64>, Line)| (at.is_none(), at.unwrap_or(line.start.seconds));
    placed.sort_by(|a, b| {
        let (a, b) = (key(a), key(b));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    placed.into_iter().map(|(_, line)| line).collect()
}

/// Cues in order of their start, then their end, with styling and markup removed. A cue whose
/// time does not parse, that ends before it starts, or that has no text is left out.
///
/// Automatic captions roll: each cue stays on screen while the next one shows, and in formats
/// other than srv3 a cue repeats the lines of the one before it. Their repeated lines are removed,
/// a cue left without text goes, and each cue ends no later than the next one starts.
pub fn parse(format: Format, text: &str, automatic: bool) -> Vec<Cue> {
    let mut cues = match format {
        Format::Srv3 => srv3(text),
        Format::WebVtt => timed_blocks(text, false),
        Format::SubRip => timed_blocks(text, true),
        Format::Ass => ass(text),
        Format::Lrc => lrc(text),
    };
    cues.retain(|cue| cue.ms.start < cue.ms.end && !cue.text.is_empty());
    cues.sort_by_key(|cue| (cue.ms.start, cue.ms.end));
    if automatic {
        if format != Format::Srv3 {
            cues = without_repeats(cues);
        }
        let starts: Vec<u64> = cues.iter().map(|cue| cue.ms.start).collect();
        for cue in &mut cues {
            let next = starts.partition_point(|&start| start <= cue.ms.start);
            if let Some(next) = starts.get(next) {
                cue.ms.end = cue.ms.end.min(*next);
            }
        }
    }
    #[expect(clippy::cast_precision_loss, reason = "milliseconds far below 2^52")]
    let seconds = |ms: u64| ms as f64 / 1000.0;
    (cues.into_iter())
        .map(|cue| Cue {
            start: seconds(cue.ms.start),
            end: seconds(cue.ms.end),
            text: cue.text,
        })
        .collect()
}

/// A cue in milliseconds while it is read.
struct Timed {
    ms: Range<u64>,
    text: String,
}

/// Text from UTF-8, or UTF-16 with its byte order mark, without the mark. Bytes that do not
/// decode become U+FFFD.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(unit)
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        _ => {
            let text = String::from_utf8_lossy(bytes);
            text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned()
        }
    }
}

/// Every `<p t d>` paragraph, with the text of its spans and `<br>` as a line break.
fn srv3(text: &str) -> Vec<Timed> {
    let Ok(document) = Document::parse(text) else {
        return Vec::new();
    };
    let number = |node: Node, name: &str| node.attribute(name)?.parse::<u64>().ok();
    (document.descendants())
        .filter(|node| node.has_tag_name("p"))
        .filter_map(|p| {
            let start = number(p, "t")?;
            let end = start.checked_add(number(p, "d")?)?;
            let mut text = String::new();
            for node in p.descendants() {
                if node.has_tag_name("br") {
                    text.push('\n');
                } else if let Some(piece) = node.is_text().then(|| node.text()).flatten() {
                    text.push_str(piece);
                }
            }
            Some(Timed {
                ms: start..end,
                text: lines(&text),
            })
        })
        .collect()
}

/// WebVTT or SubRip: a `start --> end` line, then the cue's text until a blank line. WebVTT ends
/// a cue only at an empty line, since YouTube's rolling captions hold lines of spaces.
fn timed_blocks(text: &str, subrip: bool) -> Vec<Timed> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let ends = |line: &str| {
        if subrip {
            line.trim().is_empty()
        } else {
            line.is_empty()
        }
    };
    let mut cues = Vec::new();
    let mut lines_left = text.lines().peekable();
    while let Some(line) = lines_left.next() {
        let Some((start, rest)) = line.split_once("-->") else {
            continue;
        };
        let mut body = Vec::new();
        while let Some(text) = lines_left.next_if(|line| !ends(line) && !line.contains("-->")) {
            body.push(text);
        }
        let end = rest.split_whitespace().next().and_then(ms);
        let (Some(start), Some(end)) = (ms(start.trim()), end) else {
            continue;
        };
        let body = strip_tags(&body.join("\n"), subrip);
        let body = if subrip { body } else { entities(&body) };
        cues.push(Timed {
            ms: start..end,
            text: lines(&body),
        });
    }
    cues
}

/// `Dialogue` lines of the `[Events]` section, read by its `Format` line.
fn ass(text: &str) -> Vec<Timed> {
    const FIELDS: &str = "Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";
    let names = |format: &str| -> Vec<String> {
        (format.split(','))
            .map(|name| name.trim().to_ascii_lowercase())
            .collect()
    };
    let mut fields = names(FIELDS);
    let mut events = false;
    let mut cues = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            events = line.eq_ignore_ascii_case("[events]");
            continue;
        }
        let Some((key, value)) = line.split_once(':').filter(|_| events) else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "format" => fields = names(value),
            "dialogue" => {
                let parts: Vec<&str> = value.splitn(fields.len(), ',').collect();
                let field = |name| {
                    let index = fields.iter().position(|field| field == name)?;
                    parts.get(index).copied()
                };
                let start = field("start").and_then(|time| ms(time.trim()));
                let end = field("end").and_then(|time| ms(time.trim()));
                if let (Some(start), Some(end), Some(text)) = (start, end, field("text")) {
                    cues.push(Timed {
                        ms: start..end,
                        text: lines(&ass_text(text)),
                    });
                }
            }
            _ => {}
        }
    }
    cues
}

/// Without `{…}` override blocks, with `\N` and `\n` as line breaks and `\h` as a space.
fn ass_text(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        plain.push_str(&rest[..open]);
        rest = rest[open..]
            .find('}')
            .map_or("", |close| &rest[open + close + 1..]);
    }
    plain.push_str(rest);
    plain
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
}

/// Lines led by one or more `[mm:ss.xx]` tags. Each line lasts until the next tag's time, at most
/// [`LYRIC_MS`]. An `[offset:<ms>]` tag moves every time earlier by that much.
fn lrc(text: &str) -> Vec<Timed> {
    let mut offset: i64 = 0;
    let mut tagged: Vec<(u64, String)> = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some(tag) = rest.strip_prefix('[')
            && let Some((tag, after)) = tag.split_once(']')
        {
            rest = after;
            if let Some(time) = ms(tag.trim()) {
                times.push(time);
            } else if let Some(value) = tag.strip_prefix("offset:") {
                offset = value.trim().parse().unwrap_or(0);
            }
        }
        let text = lines(&strip_tags(rest, false));
        tagged.extend(times.into_iter().map(|time| (time, text.clone())));
    }
    let shifted = |time: u64| {
        let time = i64::try_from(time).unwrap_or(i64::MAX);
        u64::try_from(time.saturating_sub(offset)).unwrap_or(0)
    };
    let mut times: Vec<(u64, String)> = (tagged.into_iter())
        .map(|(time, text)| (shifted(time), text))
        .collect();
    times.sort_by_key(|(time, _)| *time);
    (times.iter())
        .map(|(start, text)| {
            let next = times.partition_point(|(time, _)| time <= start);
            let next = times.get(next).map(|(time, _)| *time);
            let end = start.saturating_add(LYRIC_MS);
            Timed {
                ms: *start..next.map_or(end, |next| next.min(end)),
                text: text.clone(),
            }
        })
        .collect()
}

/// Leaves out lines that repeat the end of the cue before. A cue that only repeats goes.
fn without_repeats(cues: Vec<Timed>) -> Vec<Timed> {
    let mut previous: Vec<String> = Vec::new();
    let mut kept = Vec::new();
    for cue in cues {
        let current: Vec<String> = cue.text.lines().map(str::to_owned).collect();
        let repeated = (1..=current.len().min(previous.len()))
            .rev()
            .find(|&count| current[..count] == previous[previous.len() - count..])
            .unwrap_or(0);
        let text = current[repeated..].join("\n");
        previous = current;
        if !text.is_empty() {
            kept.push(Timed { ms: cue.ms, text });
        }
    }
    kept
}

/// `hh:mm:ss.fff`, `mm:ss.fff`, SubRip's `hh:mm:ss,fff`, ASS's `h:mm:ss.cc` or LRC's `mm:ss.xx`
/// in milliseconds.
fn ms(time: &str) -> Option<u64> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let (clock, fraction) = time.split_once(['.', ',']).unwrap_or((time, ""));
    let parts: Vec<&str> = clock.split(':').collect();
    if !(2..=3).contains(&parts.len()) || !parts.iter().all(|part| digits(part)) {
        return None;
    }
    if !fraction.is_empty() && !digits(fraction) {
        return None;
    }
    let mut seconds = 0u64;
    for part in parts {
        seconds = seconds.checked_mul(60)?.checked_add(part.parse().ok()?)?;
    }
    let fraction: u64 = format!("{:0<3}", fraction.get(..3).unwrap_or(fraction))
        .parse()
        .ok()?;
    seconds.checked_mul(1000)?.checked_add(fraction)
}

/// Without markup such as `<i>`, `</c>`, `<v Name>` or WebVTT's `<00:00:01.000>`, and on
/// SubRip without `{\an8}` positions. A `<` that starts no tag stays.
fn strip_tags(text: &str, subrip: bool) -> String {
    let mut plain = String::new();
    let mut rest = text;
    loop {
        let Some(open) = rest.find(['<', '{']) else {
            plain.push_str(rest);
            return plain;
        };
        let (opening, closing) = if rest[open..].starts_with('<') {
            ('<', '>')
        } else {
            ('{', '}')
        };
        let inner = &rest[open + 1..];
        let starts = match opening {
            '<' => inner.starts_with(|c: char| c.is_alphanumeric() || c == '/'),
            _ => subrip && inner.starts_with('\\'),
        };
        // A tag ends before the next one opens, so `I <3 you <i>` keeps its text.
        let tag = (starts.then(|| inner.find([opening, closing])).flatten())
            .filter(|&end| inner[end..].starts_with(closing))
            .map(|close| &inner[close + 1..]);
        plain.push_str(&rest[..open]);
        match tag {
            Some(after) => rest = after,
            None => {
                plain.push(opening);
                rest = inner;
            }
        }
    }
}

/// WebVTT's character references.
fn entities(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        plain.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.bytes().take(11).position(|byte| byte == b';');
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            let character = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{A0}',
                "lrm" => '\u{200E}',
                "rlm" => '\u{200F}',
                _ => {
                    let code = name.strip_prefix('#')?;
                    let code = match code.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => code.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((character, end))
        });
        match decoded {
            Some((character, end)) => {
                plain.push(character);
                rest = &rest[end + 1..];
            }
            None => {
                plain.push('&');
                rest = &rest[1..];
            }
        }
    }
    plain.push_str(rest);
    plain
}

/// Trimmed lines without blank ones.
fn lines(text: &str) -> String {
    (text.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
