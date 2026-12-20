//! Raw setlist text to timed entries. Line numbers refer to the original text, so corrections
//! keyed by them survive any change to these rules.

use super::key;
use super::words::{self, KEYS};
use crate::archive::music::{SourceKind, Stamp};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// One-based line of the start time, or of the body when untimed.
    pub line: usize,
    /// The body's own line when a time stands alone.
    pub body_line: Option<usize>,
    /// Romaji and notes under the entry, with their line and without tree glyphs. Never matched.
    pub aux: Vec<(usize, String)>,
    /// Seconds.
    pub start: Option<u32>,
    /// A written end, never from chapters.
    pub end: Option<u32>,
    pub body: String,
    pub talk: Option<Talk>,
    pub(super) song_header: Option<usize>,
    pub(super) after_blank: bool,
    pub(super) performance: bool,
}

/// Why an entry is not a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Talk {
    /// Empty, decoration only, or led by a talk emoji. Nothing overrides it.
    Marker,
    /// A non-song word. A unique title and artist match overrides it.
    Word,
    /// A numbered MC or opening label. Counts toward the size of a possible talk list.
    Label,
    /// Inside a talk section. A unique title and artist match overrides it.
    Section,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Blank,
    Text,
    TimeOnly,
    TimeText,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    start: usize,
    end: usize,
    seconds: u32,
}

struct Line {
    chars: Vec<char>,
    tokens: Vec<Token>,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Song,
    Talk,
}

/// Parse one source. Stamps are removed by their UTF-16 spans first, except talk markers.
pub fn parse(text: &str, stamps: &[Stamp], kind: SourceKind) -> Vec<Entry> {
    let raw: Vec<_> = text.split('\n').collect();
    let text = strip_stamps(text, stamps);
    let mut lines: Vec<Line> = text
        .split('\n')
        .map(|line| {
            let chars: Vec<char> = line.trim_end_matches('\r').chars().collect();
            let tokens = tokens(&chars);
            let mut line = Line {
                chars,
                tokens,
                kind: Kind::Blank,
            };
            line.kind = classify(&line);
            line
        })
        .collect();
    drop_wall_clocks(&mut lines);

    let mut used = vec![false; lines.len()];
    let texts: Vec<Option<String>> = lines
        .iter()
        .map(|line| (line.kind == Kind::Text).then(|| clean(&line.chars)))
        .collect();
    let song_text = |i: usize| {
        texts[i]
            .as_ref()
            .filter(|body| talk(body).is_none() && header(&lines[i].chars).is_none())
    };
    let next = |i: usize| (i + 1..lines.len()).find(|&j| lines[j].kind != Kind::Blank);
    // A note under a time-only title such as `1/2` stays a note. A date tag takes the tree line.
    let own = |i: usize| {
        let (_, _, residue) = timed(&lines[i], kind);
        let own = clean(&residue);
        !own.is_empty() && !bracket_tag(&own)
    };
    let forward =
        |i: usize| next(i).filter(|&j| song_text(j).is_some() && !(aux_line(&lines[j]) && own(i)));
    let previous = |i: usize| {
        (0..i)
            .rev()
            .find(|&p| lines[p].kind != Kind::Blank)
            .filter(|&p| song_text(p).is_some())
    };
    // Titles sit above their times only when no line pairs a time with its own text, the first
    // time has a title above it and the last time has none below it.
    let alone: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].kind == Kind::TimeOnly)
        .collect();
    let backward = !lines.iter().any(|line| line.kind == Kind::TimeText)
        && alone.first().is_some_and(|&i| previous(i).is_some())
        && alone.last().is_some_and(|&i| forward(i).is_none());

    let mut entries = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !matches!(line.kind, Kind::TimeOnly | Kind::TimeText) {
            continue;
        }
        let (start, end, residue) = timed(line, kind);
        let mut entry = Entry {
            line: i + 1,
            body_line: None,
            aux: Vec::new(),
            start: Some(start),
            end,
            body: clean(&residue),
            talk: None,
            song_header: None,
            after_blank: false,
            performance: false,
        };
        if line.kind == Kind::TimeOnly {
            let body = if backward { previous(i) } else { forward(i) };
            if let Some(j) = body.filter(|&j| !used[j]) {
                used[j] = true;
                entry.body_line = Some(j + 1);
                entry
                    .body
                    .clone_from(texts[j].as_ref().expect("a text line"));
            }
        }
        entries.push(entry);
    }
    if entries.is_empty() {
        for (i, line) in lines.iter().enumerate() {
            if line.kind == Kind::Text
                && !aux_line(line)
                && !bare_header(&line.chars)
                && let Some(body) = texts[i].as_ref().filter(|body| !body.is_empty())
            {
                used[i] = true;
                entries.push(Entry {
                    line: i + 1,
                    body_line: None,
                    aux: Vec::new(),
                    start: None,
                    end: None,
                    body: body.clone(),
                    talk: None,
                    song_header: None,
                    after_blank: false,
                    performance: false,
                });
            }
        }
    }
    for entry in &mut entries {
        let last = entry.line.max(entry.body_line.unwrap_or(0));
        for j in last..lines.len() {
            if lines[j].kind != Kind::Text || used[j] || !aux_line(&lines[j]) {
                break;
            }
            used[j] = true;
            entry.aux.push((j + 1, aux_text(&lines[j].chars)));
        }
        promote(entry, &lines);
    }

    let mut section = Section::Song;
    let mut song_header = None;
    let mut after_blank = false;
    let mut entries = entries.into_iter().peekable();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.kind == Kind::Text
            && !used[i]
            && let Some(next) = header(&line.chars)
        {
            section = next;
            song_header = (next == Section::Song).then_some(i + 1);
            after_blank = false;
        }
        after_blank |= raw[i].trim().is_empty();
        while let Some(mut entry) = entries.next_if(|e| e.line == i + 1) {
            // Classify new labels after pairing, so a label above its time cannot
            // change which side of the times the entire list reads its titles from.
            entry.talk = talk(&entry.body)
                .or_else(|| words::talk_label(&entry.body).then_some(Talk::Label))
                .or((section == Section::Talk).then_some(Talk::Section));
            entry.song_header = song_header;
            entry.after_blank = after_blank;
            after_blank = false;
            if song_header.is_some() {
                // Cleanup strips singing emoji and ordinals from either line.
                entry.performance = words::performance(raw[i])
                    || entry
                        .body_line
                        .is_some_and(|n| words::performance(raw[n - 1]));
            }
            out.push(entry);
        }
    }
    out
}

/// Every time written in the text, as a UTF-16 range with its seconds.
pub(crate) fn times(text: &str) -> Vec<(usize, usize, u32)> {
    let mut found = Vec::new();
    let mut offset = 0;
    for line in text.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        let mut units = vec![0];
        for c in &chars {
            units.push(units.last().copied().unwrap_or(0) + c.len_utf16());
        }
        for token in tokens(&chars) {
            let colon = |c: char| matches!(c, ':' | '：');
            let (mut start, mut end) = (token.start, token.end);
            while start < end && colon(chars[start]) {
                start += 1;
            }
            while end > start && colon(chars[end - 1]) {
                end -= 1;
            }
            found.push((offset + units[start], offset + units[end], token.seconds));
        }
        offset += units[chars.len()] + 1;
    }
    found
}

fn strip_stamps(text: &str, stamps: &[Stamp]) -> String {
    let mut offsets = Vec::new();
    let mut at = 0;
    for c in text.chars() {
        offsets.push(at);
        at += c.len_utf16();
    }
    let chars: Vec<char> = text.chars().collect();
    let removed: Vec<&Stamp> = stamps
        .iter()
        .filter(|stamp| {
            !chars.iter().zip(&offsets).all(|(c, at)| {
                !(stamp.start..stamp.end).contains(at)
                    || words::TALK_EMOJI.contains(c)
                    || words::TITLE_SYMBOLS.contains(c)
                    || matches!(c, '‼' | '⁉' | '\u{fe0f}')
            })
        })
        .collect();
    let mut out = String::with_capacity(text.len());
    let mut skipping = false;
    for (c, at) in chars.iter().zip(&offsets) {
        let inside = removed.iter().any(|s| (s.start..s.end).contains(at));
        if inside && !matches!(c, '\n' | '\r') {
            if !skipping {
                out.push(' ');
            }
            skipping = true;
        } else {
            out.push(*c);
            skipping = false;
        }
    }
    out
}

fn ascii_digit(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        '０'..='９' => Some(c as u32 - '０' as u32),
        _ => None,
    }
}

/// ASCII-colon tokens, else full-width ones. A token never touches another digit or a colon of
/// its own kind, except a colon that only separates it from text, as in `START:0:01:14`.
fn tokens(chars: &[char]) -> Vec<Token> {
    let read = |separator: char| -> Vec<Token> {
        let mut found = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if ascii_digit(chars[i]).is_some() || chars[i] == separator {
                let start = i;
                while i < chars.len() && (ascii_digit(chars[i]).is_some() || chars[i] == separator)
                {
                    i += 1;
                }
                found.extend(token(chars, start, i, separator));
            } else {
                i += 1;
            }
        }
        found
    };
    let ascii = read(':');
    if ascii.is_empty() { read('：') } else { ascii }
}

fn token(chars: &[char], run_start: usize, run_end: usize, separator: char) -> Option<Token> {
    let (mut start, mut end) = (run_start, run_end);
    while start < end && chars[start] == separator {
        start += 1;
    }
    while end > start && chars[end - 1] == separator {
        end -= 1;
    }
    let mut parts = vec![Vec::new()];
    for &c in &chars[start..end] {
        if c == separator {
            parts.push(Vec::new());
        } else {
            parts.last_mut()?.push(ascii_digit(c)?);
        }
    }
    let number = |digits: &Vec<u32>| digits.iter().fold(0, |n, d| n * 10 + d);
    let seconds = match parts.as_slice() {
        [h, m, s] if (1..=2).contains(&h.len()) && (1..=2).contains(&m.len()) && s.len() == 2 => {
            let (m, s) = (number(m), number(s));
            (m < 60 && s < 60).then(|| number(h) * 3600 + m * 60 + s)?
        }
        [m, s] if (1..=3).contains(&m.len()) && s.len() == 2 => {
            let s = number(s);
            (s < 60).then(|| number(m) * 60 + s)?
        }
        _ => return None,
    };
    // Blank the separating colons with the token.
    Some(Token {
        start: run_start,
        end: run_end,
        seconds,
    })
}

fn classify(line: &Line) -> Kind {
    if line.chars.iter().all(|c| c.is_whitespace()) {
        Kind::Blank
    } else if line.tokens.is_empty() {
        Kind::Text
    } else if filler(&residue(line, &line.tokens, None)) {
        Kind::TimeOnly
    } else {
        Kind::TimeText
    }
}

/// The line with the given tokens blanked, and optionally one more char removed.
fn residue(line: &Line, tokens: &[Token], skip: Option<usize>) -> Vec<char> {
    line.chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            if Some(i) == skip || tokens.iter().any(|t| (t.start..t.end).contains(&i)) {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// Nothing but decoration, separators and an ordinal.
fn filler(chars: &[char]) -> bool {
    let rest: String = chars
        .iter()
        .filter(|c| {
            !c.is_whitespace()
                && !words::RANGE.contains(c)
                && !words::TREE.contains(c)
                && !words::BRACKETS.iter().any(|(o, e)| o == *c || e == *c)
                && !"|｜/／:：.。．・,，、▶▷►→#＃".contains(**c)
        })
        .flat_map(|c| c.to_lowercase())
        .collect();
    !rest.chars().any(char::is_alphabetic) || ordinal_word(&rest)
}

/// `no3`, `m3`, `sp`, `3曲目`, `第三曲`, `1stsong`, `song3`.
fn ordinal_word(text: &str) -> bool {
    let mut rest = text;
    let mut marked = false;
    for prefix in ["track", "song", "no", "第", "sp", "m"] {
        if let Some(r) = rest.strip_prefix(prefix) {
            if prefix == "sp" && r.is_empty() {
                return true;
            }
            marked = prefix == "第";
            rest = r;
            break;
        }
    }
    loop {
        let before = rest;
        for suffix in ["曲目", "曲", "番", "song", "track", "st", "nd", "rd", "th"] {
            if let Some(r) = rest.strip_suffix(suffix) {
                marked |= suffix.starts_with('曲');
                rest = r;
                break;
            }
        }
        if rest == before {
            break;
        }
    }
    !rest.is_empty()
        && (rest.chars().all(char::is_numeric)
            || (marked && rest.chars().all(|c| "〇一二三四五六七八九十百".contains(c))))
}

/// In a mostly time-first text, a time inside a long note with text after it is a wall clock.
fn drop_wall_clocks(lines: &mut [Line]) {
    let leading = |line: &Line| {
        line.tokens
            .first()
            .is_some_and(|t| filler(&residue(line, &line.tokens, None)[..t.start]))
    };
    let timed: Vec<&Line> = lines.iter().filter(|l| !l.tokens.is_empty()).collect();
    let first = timed.iter().filter(|l| leading(l)).count();
    if timed.len() < 3 || first * 5 < timed.len() * 4 {
        return;
    }
    for line in lines.iter_mut().filter(|l| l.kind == Kind::TimeText) {
        let all = line.tokens.clone();
        let blank = residue(line, &all, None);
        let mut kept = Vec::new();
        let mut n = 0;
        while n < all.len() {
            // A range such as `20:00~21:00` is one clock.
            let mut last = n;
            while all
                .get(last + 1)
                .is_some_and(|next| range_between(&line.chars, all[last], *next).is_some())
            {
                last += 1;
            }
            let after = all.get(last + 1).map_or(blank.len(), |next| next.start);
            let before = &blank[..all[n].start];
            if filler(before)
                || before.iter().filter(|c| c.is_alphanumeric()).count() < 10
                || filler(&blank[all[last].end..after])
            {
                kept.extend_from_slice(&all[n..=last]);
            }
            n = last + 1;
        }
        if kept.len() != all.len() {
            line.tokens = kept;
            line.kind = classify(line);
        }
    }
}

/// The range character that alone joins two tokens.
fn range_between(chars: &[char], first: Token, second: Token) -> Option<usize> {
    let between: Vec<usize> = (first.end..second.start)
        .filter(|&i| !chars[i].is_whitespace())
        .collect();
    match between.as_slice() {
        [at] if words::RANGE.contains(&chars[*at]) => Some(*at),
        _ => None,
    }
}

/// Start, written end and the remaining text of a timed line.
fn timed(line: &Line, kind: SourceKind) -> (u32, Option<u32>, Vec<char>) {
    let first = line.tokens[0];
    let range = line.tokens.get(1).and_then(|second| {
        range_between(&line.chars, first, *second).map(|at| (at, second.seconds))
    });
    let end = range
        .map(|(_, end)| end)
        .filter(|&end| kind != SourceKind::Chapters && end > first.seconds);
    let residue = residue(line, &line.tokens, range.map(|(at, _)| at));
    (first.seconds, end, residue)
}

fn aux_line(line: &Line) -> bool {
    line.chars
        .iter()
        .find(|c| !c.is_whitespace())
        .is_some_and(|c| words::TREE.contains(c) || matches!(c, '(' | '（'))
}

fn aux_text(chars: &[char]) -> String {
    let text: String = chars.iter().collect();
    text.trim()
        .trim_start_matches(|c: char| words::TREE.contains(&c) || c.is_whitespace())
        .to_owned()
}

/// A date or first-time tag above a tree takes the first tree line as its body.
fn promote(entry: &mut Entry, lines: &[Line]) {
    if entry.body_line.is_some() || !bracket_tag(&entry.body) {
        return;
    }
    let Some(&(line, _)) = entry.aux.first() else {
        return;
    };
    let chars = &lines[line - 1].chars;
    if chars
        .iter()
        .find(|c| !c.is_whitespace())
        .is_some_and(|c| words::TREE.contains(c))
    {
        entry.aux.remove(0);
        entry.body_line = Some(line);
        entry.body = clean(chars);
    }
}

fn bracket_tag(body: &str) -> bool {
    let mut rest = body.trim();
    if rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        let Some((open, close)) = words::BRACKETS.iter().find(|(o, _)| rest.starts_with(*o)) else {
            return false;
        };
        let Some(at) = rest.find(*close) else {
            return false;
        };
        let inner = &rest[open.len_utf8()..at];
        if inner.chars().any(char::is_alphabetic)
            && !words::DISPLAY_MARKS
                .iter()
                .any(|mark| key(mark) == key(inner))
        {
            return false;
        }
        rest = rest[at + close.len_utf8()..].trim_start();
    }
    true
}

/// A line that is nothing but a header word, never an untimed song.
fn bare_header(chars: &[char]) -> bool {
    let k = key(&chars.iter().collect::<String>());
    KEYS.talk_headers.contains(&k) || KEYS.song_headers.contains(&k)
}

/// A short raw line that opens a song or talk section.
fn header(chars: &[char]) -> Option<Section> {
    if chars.len() > 50 {
        return None;
    }
    let k = key(&chars.iter().collect::<String>());
    if k.is_empty() {
        return None;
    }
    if KEYS.song_headers.iter().any(|h| k.contains(h.as_str()))
        && !KEYS.not_song_headers.iter().any(|h| k.contains(h.as_str()))
    {
        Some(Section::Song)
    } else if KEYS.talk_headers.contains(&k) {
        Some(Section::Talk)
    } else {
        None
    }
}

/// Non-song rules that need no catalog.
pub(super) fn talk(body: &str) -> Option<Talk> {
    if body.is_empty() || body.starts_with(words::TALK_EMOJI) {
        return Some(Talk::Marker);
    }
    let whole = key(body);
    let bare = key(&without_brackets(body));
    let bare = if bare.is_empty() { &whole } else { &bare };
    let header = || {
        let trimmed = body.trim_start();
        if let Some((open, close)) = words::BRACKETS
            .iter()
            .find(|(o, _)| trimmed.starts_with(*o))
        {
            let inner = &trimmed[open.len_utf8()..];
            return inner
                .find(*close)
                .is_some_and(|at| KEYS.header_words.contains(&key(&inner[..at])));
        }
        trimmed
            .find([':', '：'])
            .is_some_and(|at| KEYS.header_words.contains(&key(&trimmed[..at])))
    };
    let contains = |list: &[String]| list.iter().any(|word| whole.contains(word.as_str()));
    let word = KEYS.non_songs.contains(bare)
        || contains(&KEYS.non_song_parts)
        || header()
        || (contains(&KEYS.announced) && contains(&KEYS.schedule));
    word.then_some(Talk::Word)
}

pub(super) fn without_brackets(text: &str) -> String {
    let mut out = String::new();
    let mut closing: Vec<char> = Vec::new();
    for c in text.chars() {
        if let Some((_, close)) = words::BRACKETS.iter().find(|(open, _)| *open == c) {
            closing.push(*close);
        } else if closing.last() == Some(&c) {
            closing.pop();
        } else if closing.is_empty() {
            out.push(c);
        }
    }
    out
}

fn emoji(c: char) -> bool {
    !words::TITLE_SYMBOLS.contains(&c)
        && !words::TALK_EMOJI.contains(&c)
        && matches!(
            u32::from(c),
            0x1F000..=0x1FAFF
                | 0x2600..=0x27BF
                | 0x2B00..=0x2BFF
                | 0x231A..=0x231B
                | 0x23E9..=0x23FA
                | 0xFE00..=0xFE0F
                | 0xE0020..=0xE007F
                | 0x3030
                | 0x303D
                | 0x3297
                | 0x3299
        )
}

/// Body cleanup. Keeps title punctuation, musical symbols and talk markers.
pub(super) fn clean(chars: &[char]) -> String {
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // A `:_name:` custom emoji left as text.
        if c == ':'
            && chars.get(i + 1) == Some(&'_')
            && let Some(len) = chars[i + 2..]
                .iter()
                .position(|&c| c == ':' || c.is_whitespace())
                .filter(|&len| len > 0 && chars[i + 2 + len] == ':')
        {
            i += len + 3;
            continue;
        }
        match c {
            '\u{200d}' => i += 1,
            '\u{20e3}' => {
                if out
                    .last()
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, '#' | '*'))
                {
                    out.pop();
                }
            }
            _ if emoji(c) => {}
            _ => out.push(c),
        }
        i += 1;
    }
    let mut text: String = out.into_iter().collect();
    loop {
        let before = text.len();
        for (open, close) in words::BRACKETS {
            let mut from = 0;
            while let Some(at) = text[from..].find(*open).map(|at| at + from) {
                let inner_start = at + open.len_utf8();
                let inner: String = text[inner_start..]
                    .chars()
                    .take_while(|c| c.is_whitespace() || words::RANGE.contains(c))
                    .collect();
                let after = inner_start + inner.len();
                if text[after..].starts_with(*close) {
                    text.replace_range(at..after + close.len_utf8(), " ");
                } else {
                    from = inner_start;
                }
            }
        }
        if text.len() == before {
            break;
        }
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.trim_start_matches(|c: char| {
        c.is_whitespace()
            || words::TREE.contains(&c)
            || words::RANGE.contains(&c)
            || "|｜:：.。・,、▶▷►→".contains(c)
    });
    let text = strip_ordinal(text);
    let mut text = text.trim_end_matches(|c: char| {
        c.is_whitespace() || words::TREE.contains(&c) || "|｜".contains(c)
    });
    if let Some(rest) = text.strip_suffix(['/', '／'])
        && !rest.ends_with(['/', '／'])
    {
        text = rest.trim_end();
    }
    if text.chars().any(char::is_alphanumeric) {
        text.to_owned()
    } else {
        String::new()
    }
}

fn strip_ordinal(text: &str) -> String {
    let skip: usize = text
        .chars()
        .take_while(|c| words::ORDINAL_DECORATION.contains(c) || c.is_whitespace())
        .map(char::len_utf8)
        .sum();
    let (decoration, rest) = text.split_at(skip);
    let Some(len) = ordinal_len(rest) else {
        return text.to_owned();
    };
    let after = &rest[len..];
    if after.starts_with(['/', '／', '|', '｜']) {
        return text.to_owned();
    }
    let trimmed =
        after.trim_start_matches(|c: char| c.is_whitespace() || "|｜:：.。・,、".contains(c));
    let spaced_separator = trimmed.len() < after.len()
        && trimmed.starts_with(['-', '/', '|', '／', '｜', '–', '—', '~', '～'])
        && trimmed.chars().nth(1).is_some_and(char::is_whitespace);
    if !after.chars().any(char::is_alphanumeric) || spaced_separator {
        return text.to_owned();
    }
    format!("{decoration}{trimmed}")
}

/// Bytes of a leading ordinal such as `3.`, `#3`, `No.3`, `M3`, `sp.`, `①` or `3曲目`.
fn ordinal_len(text: &str) -> Option<usize> {
    let chars: Vec<char> = text.chars().collect();
    let bytes = |n: usize| chars[..n].iter().map(|c| c.len_utf8()).sum::<usize>();
    let digits = |from: usize| {
        chars[from..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let first = *chars.first()?;
    if matches!(u32::from(first), 0x2460..=0x249B | 0x24EA..=0x24FF | 0x2776..=0x2793) {
        return Some(bytes(1));
    }
    let lower: String = chars
        .iter()
        .take(3)
        .flat_map(|c| c.to_lowercase())
        .collect();
    if lower.starts_with("sp.") {
        return Some(bytes(3));
    }
    let numbered = |from: usize| {
        let n = digits(from);
        (n > 0).then_some(from + n)
    };
    let end = if matches!(first, '#' | '＃') {
        numbered(1)?
    } else if lower.starts_with("no.") {
        numbered(3)?
    } else if lower.starts_with("no") {
        numbered(2)?
    } else if matches!(first, 'M' | 'm') {
        let end = numbered(1)?;
        if chars.get(end).is_some_and(|c| c.is_alphanumeric()) {
            return None;
        }
        end
    } else {
        let n = digits(0);
        if n == 0 || n > 3 {
            return None;
        }
        let rest: String = chars[n..].iter().take(2).collect();
        if rest.starts_with("曲目") {
            n + 2
        } else if chars
            .get(n)
            .is_some_and(|c| matches!(c, '.' | '．' | ')' | '）' | '、'))
            && !chars.get(n + 1).is_some_and(char::is_ascii_digit)
        {
            n + 1
        } else {
            return None;
        }
    };
    Some(bytes(end))
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
