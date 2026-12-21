//! Title and artist for unlinked entries, read in the layout most of the list uses.

use super::key;
use super::matching::{Layout, Match, Side};
use super::parse::{Entry, Talk};
use super::refine::{Display, Refined, Status};
use super::words;

/// Display layouts, in tie order.
const LAYOUTS: &[Layout] = &[
    Layout::Slash,
    Layout::FullSlash,
    Layout::Dash,
    Layout::Quoted,
    Layout::By,
];

pub(super) fn infer(entries: Vec<Entry>, matches: Vec<Match>) -> Vec<Refined> {
    let tidy: Vec<String> = entries.iter().map(|e| tidy(&e.body)).collect();
    let statuses: Vec<Status> = entries
        .iter()
        .zip(&matches)
        .map(|(entry, found)| status(entry.talk, found))
        .collect();
    let candidates = || {
        tidy.iter()
            .zip(&statuses)
            .filter(|(_, s)| **s != Status::NonSong)
            .map(|(body, _)| body)
    };
    let layout = LAYOUTS
        .iter()
        .map(|&layout| (layout, candidates().filter(|b| has(b, layout)).count()))
        .filter(|&(_, count)| count > 0)
        .fold(None, |best: Option<(Layout, usize)>, next| match best {
            Some(best) if best.1 >= next.1 => Some(best),
            _ => Some(next),
        })
        .map(|(layout, _)| layout);
    let flipped = layout.is_some_and(|layout| {
        if !matches!(layout, Layout::Slash | Layout::FullSlash | Layout::Dash) {
            return false;
        }
        let side = |wanted: Side| {
            matches
                .iter()
                .zip(&statuses)
                .filter(|(found, status)| {
                    matches!(status, Status::Song { .. })
                        && matches!(found, Match::Song { layout: l, side, by_artist: true, .. }
                            if *l == layout && *side == wanted)
                })
                .count()
        };
        side(Side::Right) > side(Side::Left)
    });
    entries
        .into_iter()
        .zip(statuses)
        .zip(matches)
        .zip(tidy)
        .map(|(((entry, status), found), body)| {
            let display = match (&status, &found) {
                (Status::Song { link, .. }, _) => Display {
                    title: link.title.clone(),
                    artist: Some(link.artist.clone()),
                },
                (Status::NonSong, _) => Display {
                    title: body,
                    artist: None,
                },
                (_, Match::Several { title: Some(title) }) => Display {
                    title: title.clone(),
                    artist: split(&body, layout, flipped).1,
                },
                _ => {
                    let (title, artist) = split(&body, layout, flipped);
                    Display { title, artist }
                }
            };
            Refined {
                entry,
                status,
                display,
            }
        })
        .collect()
}

fn status(talk: Option<Talk>, found: &Match) -> Status {
    match (talk, found) {
        (Some(Talk::Marker), _) => Status::NonSong,
        (None, Match::Song { link, length, .. })
        | (
            Some(_),
            Match::Song {
                link,
                length,
                by_artist: true,
                ..
            },
        ) => Status::Song {
            link: link.clone(),
            length: *length,
        },
        (Some(_), _) => Status::NonSong,
        (None, Match::Several { .. }) => Status::Several,
        (None, _) => Status::Parsed,
    }
}

/// Drop first-time and footnote marks, talk emoji and edge rules.
pub(super) fn tidy(body: &str) -> String {
    let mut text = body.to_owned();
    // Quotes hold titles.
    let brackets = words::BRACKETS
        .iter()
        .filter(|(open, _)| !"「『".contains(*open));
    for (open, close) in brackets {
        let mut from = 0;
        while let Some(at) = text[from..].find(*open).map(|at| at + from) {
            from = at + open.len_utf8();
            // Every mark is shorter. An unclosed bracket must not scan the rest of a long line.
            let near = text[from..].char_indices().take(8);
            if let Some((len, _)) = near.into_iter().find(|(_, c)| c == close)
                && words::KEYS
                    .first_marks
                    .contains(&key(&text[from..from + len]))
            {
                text.replace_range(at..from + len + close.len_utf8(), " ");
                from = at;
            }
        }
    }
    while let Some(at) = text.find('※') {
        let end = text[at + '※'.len_utf8()..]
            .char_indices()
            .find(|(_, c)| !c.is_ascii_digit())
            .map_or(text.len(), |(i, _)| at + '※'.len_utf8() + i);
        text.replace_range(at..end, " ");
    }
    text.retain(|c| !words::TALK_EMOJI.contains(&c));
    let edge =
        |c: char| c.is_whitespace() || words::TREE.contains(&c) || "─━═―＝=~〜～".contains(c);
    unwrap(text.trim_matches(edge))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `「title／artist」` without the brackets around the whole pair.
fn unwrap(text: &str) -> &str {
    words::BRACKETS
        .iter()
        .find_map(|(open, close)| {
            let inner = text.strip_prefix(*open)?.strip_suffix(*close)?;
            (inner.contains(['/', '／']) && !inner.contains([*open, *close])).then_some(inner)
        })
        .unwrap_or(text)
}

fn has(body: &str, layout: Layout) -> bool {
    match layout {
        Layout::Slash => body.contains('/'),
        Layout::FullSlash => body.contains('／'),
        Layout::Dash => body.contains(" - "),
        Layout::Quoted => quoted(body).is_some(),
        Layout::By => by(body).is_some(),
        _ => false,
    }
}

fn quoted(body: &str) -> Option<(&str, &str)> {
    let (open, close) = [('「', '」'), ('『', '』')]
        .into_iter()
        .find(|(open, _)| body.starts_with(*open))?;
    let at = body.find(close)?;
    let rest = body[at + close.len_utf8()..]
        .trim_start_matches(|c: char| c.is_whitespace() || "/／-–—|｜:：".contains(c));
    Some((&body[open.len_utf8()..at], rest))
}

fn by(body: &str) -> Option<(&str, &str)> {
    let at = body.char_indices().map(|(i, _)| i).find(|&i| {
        body.get(i..i + 4)
            .is_some_and(|s| s.eq_ignore_ascii_case(" by "))
    })?;
    Some((&body[..at], &body[at + 4..]))
}

fn split(body: &str, layout: Option<Layout>, flipped: bool) -> (String, Option<String>) {
    let parts = match layout {
        Some(Layout::Slash) => [" // ", " / ", "//", "/"]
            .iter()
            .find_map(|s| body.split_once(s)),
        Some(Layout::FullSlash) => body.split_once('／'),
        Some(Layout::Dash) => body.split_once(" - "),
        Some(Layout::Quoted) => quoted(body),
        Some(Layout::By) => by(body),
        _ => None,
    };
    let Some((left, right)) = parts else {
        return (body.to_owned(), None);
    };
    let (title, artist) = if flipped && layout != Some(Layout::Quoted) && layout != Some(Layout::By)
    {
        (right, left)
    } else {
        (left, right)
    };
    // Separators inside a name, as in `-ERROR` or `DISH//`, stay.
    let trim = |s: &str| s.trim().to_owned();
    let (title, artist) = (trim(title), trim(&drop_note(artist)));
    if title.is_empty() {
        return (body.to_owned(), None);
    }
    (title, (!artist.is_empty()).then_some(artist))
}

/// One trailing parenthetical, such as a producer note.
fn drop_note(artist: &str) -> String {
    let trimmed = artist.trim_end();
    for (open, close) in [('(', ')'), ('（', '）')] {
        if let Some(inner) = trimmed.strip_suffix(close)
            && let Some(at) = inner.rfind(open)
            && !inner[..at].trim().is_empty()
        {
            return inner[..at].trim_end().to_owned();
        }
    }
    trimmed.to_owned()
}
