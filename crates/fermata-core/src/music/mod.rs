//! Setlist parsing and song matching. Results derive from raw text and the catalogs on read.

mod catalog;
pub mod detection;
mod display;
mod matching;
mod online;
mod parse;
mod placement;
mod refine;
mod setlist;
pub mod stats;
pub mod tracks;
mod words;

use icu_normalizer::ComposingNormalizerBorrowed;

pub use catalog::{
    Basis, Cached, Catalog, Entity, Hit, Installed, Layers, OpenError, Recording, UserSongs,
    WorkLink, resolve,
};
pub(crate) use matching::interpretations;
pub use matching::{Layout, Match, SUGGESTIONS, Side, match_body, suggest};
pub use online::{Answers, Cache, LookupError, MusicBrainz, Paced, Query, Transport};
pub use parse::{Entry, Talk, parse};
pub use placement::{On, place, remote_version};
pub use refine::{Display, Refined, Status, refine};
pub use setlist::{
    Candidate, Change, Edit, EditError, Label, NewRow, Row, RowKey, RowTime, Song, Start, TextTime,
    View, apply, link_key, text_key, view,
};

/// The comparison key shared with the song database build. NFKC, scalar lowercase, hiragana as
/// katakana, then only Unicode letters and digits. Variant kanji stay distinct.
pub fn key(text: &str) -> String {
    ComposingNormalizerBorrowed::new_nfkc()
        .normalize(text)
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '\u{3041}'..='\u{3096}' | '\u{309d}'..='\u{309e}' => {
                char::from_u32(u32::from(c) + 0x60).unwrap_or(c)
            }
            _ => c,
        })
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// The base key of a name with one separate trailing live label, as the build shortens titles.
pub fn live_base(name: &str) -> Option<String> {
    let folded = ComposingNormalizerBorrowed::new_nfkc().normalize(name);
    let text = folded.trim();
    let (base, label) = if let Some(text) = text.strip_suffix(')') {
        text.rsplit_once('(')?
    } else if let Some(text) = text.strip_suffix(']') {
        text.rsplit_once('[')?
    } else {
        text.trim_end_matches(['-', '–', '—'])
            .rsplit_once(['-', '–', '—'])?
    };
    let label = label.trim().to_lowercase();
    let live = matches!(
        label.as_str(),
        "live" | "live ver." | "live ver" | "live version" | "ライブ" | "ライヴ"
    ) || label.starts_with("live at ")
        || label.starts_with("live in ")
        || label.starts_with("live from ");
    let base = key(base);
    (live && !base.is_empty()).then_some(base)
}

/// The name without known trailing version labels such as `(piano ver.)` or `-TV size-`.
pub fn strip_labels(name: &str) -> &str {
    split_labels(name).0
}

/// The name without known trailing version labels, and the labels' keys.
pub(crate) fn split_labels(name: &str) -> (&str, Vec<String>) {
    let mut text = name.trim();
    let mut labels = Vec::new();
    while let Some((base, label)) = strip_label(text) {
        text = base;
        labels.push(label);
    }
    (text, labels)
}

fn strip_label(text: &str) -> Option<(&str, String)> {
    let (base, label) = if let Some((open, close)) = words::BRACKETS
        .iter()
        .find(|(_, close)| text.ends_with(*close))
    {
        let inner = &text[..text.len() - close.len_utf8()];
        let at = inner.rfind(*open)?;
        (&text[..at], &inner[at + open.len_utf8()..])
    } else if let Some(inner) = text.strip_suffix(['-', '－', '~', '〜', '～']) {
        let (at, mark) = inner
            .char_indices()
            .rfind(|(_, c)| "-－~〜～".contains(*c))?;
        (&text[..at], &inner[at + mark.len_utf8()..])
    } else {
        let at = text.rfind(" - ")?;
        (&text[..at], &text[at + 3..])
    };
    let base = base.trim_end();
    let whole = key(label);
    let labels = &words::KEYS.version_labels;
    // `cover` ends in `ver` too, so try the whole label first.
    let label = std::iter::once(whole.as_str())
        .chain(
            ["version", "ver"]
                .iter()
                .filter_map(|s| whole.strip_suffix(s)),
        )
        .find(|label| labels.contains(*label))?
        .to_owned();
    (!key(base).is_empty()).then_some((base, label))
}

/// Whether a credit word such as `feat.` may follow. Japanese and Korean names take one unspaced.
pub(crate) fn credit_boundary(before: char) -> bool {
    !before.is_alphanumeric() || !before.is_ascii()
}

/// Artist pieces of a written artist, without the whole text. Each key has two or more chars.
pub(crate) fn artist_pieces(artist: &str) -> Vec<String> {
    let lower = ComposingNormalizerBorrowed::new_nfkc()
        .normalize(artist)
        .to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let mut pieces = vec![String::new()];
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if words::ARTIST_MARKS.contains(&c) {
            pieces.push(String::new());
            i += 1;
            continue;
        }
        let boundary = i == 0 || credit_boundary(chars[i - 1]);
        let word = boundary
            .then(|| {
                words::ARTIST_WORDS.iter().find(|word| {
                    let end = i + word.chars().count();
                    chars[i..].iter().copied().take(end - i).eq(word.chars())
                        && chars.get(end).is_none_or(|c| !c.is_alphabetic())
                })
            })
            .flatten();
        if let Some(word) = word {
            pieces.push(String::new());
            i += word.chars().count();
            continue;
        }
        if let Some(last) = pieces.last_mut() {
            last.push(c);
        }
        i += 1;
    }
    let whole = key(artist);
    let mut keys: Vec<String> = Vec::new();
    let names = pieces
        .iter()
        .flat_map(|piece| std::iter::once(piece.as_str()).chain(piece.split('・')));
    for piece in names {
        let piece = key(piece);
        if piece.chars().count() >= 2 && piece != whole && !keys.contains(&piece) {
            keys.push(piece);
        }
    }
    keys
}

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests;
