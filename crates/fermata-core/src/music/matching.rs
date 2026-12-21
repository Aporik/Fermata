//! One body to at most one song. When unsure, nothing links.

use std::collections::BTreeSet;

use uuid::Uuid;

use super::catalog::{Basis, Catalog, Recording};
use super::parse::without_brackets;
use super::{artist_pieces, credit_boundary, key, split_labels, strip_labels};
use crate::archive::music::{SongKind, SongLink};

/// How a body separates title and artist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Slash,
    FullSlash,
    Dash,
    Bar,
    Quoted,
    By,
    Paren,
    Whole,
}

/// The side of a separated body that holds the title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Match {
    Song {
        link: SongLink,
        /// Milliseconds.
        length: Option<u32>,
        /// The written artist matched, which overrides a talk label.
        by_artist: bool,
        layout: Layout,
        side: Side,
    },
    /// Several songs fit. The title shows when they all share it.
    Several {
        title: Option<String>,
    },
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Interpretation {
    pub title: String,
    pub artist: Option<String>,
    pub layout: Layout,
    pub side: Side,
}

pub(crate) const SEPARATORS: &[(&str, Layout)] = &[
    (" // ", Layout::Slash),
    ("//", Layout::Slash),
    (" / ", Layout::Slash),
    ("/", Layout::Slash),
    ("／", Layout::FullSlash),
    (" - ", Layout::Dash),
    (" – ", Layout::Dash),
    (" — ", Layout::Dash),
    (" ｜ ", Layout::Bar),
    ("｜", Layout::Bar),
    (" | ", Layout::Bar),
];

fn push(
    out: &mut Vec<Interpretation>,
    title: &str,
    artist: Option<&str>,
    layout: Layout,
    side: Side,
) {
    let title = title.trim();
    let artist = artist.map(str::trim).filter(|a| !key(a).is_empty());
    if key(title).is_empty()
        || out
            .iter()
            .any(|i| i.title == title && i.artist.as_deref() == artist)
    {
        return;
    }
    out.push(Interpretation {
        title: title.to_owned(),
        artist: artist.map(str::to_owned),
        layout,
        side,
    });
}

/// Both orders at the first and last occurrence of each separator.
fn split(out: &mut Vec<Interpretation>, text: &str) {
    for &(separator, layout) in SEPARATORS {
        let first = text.find(separator);
        let last = text.rfind(separator);
        for at in first.into_iter().chain(last.filter(|&l| Some(l) != first)) {
            let (left, right) = (&text[..at], &text[at + separator.len()..]);
            push(out, left, Some(right), layout, Side::Left);
            push(out, right, Some(left), layout, Side::Right);
        }
    }
}

/// Readings of a body, most common layouts first, ending with the whole body as a title.
pub(crate) fn interpretations(body: &str) -> Vec<Interpretation> {
    let mut out = Vec::new();
    let trimmed = body.trim();
    if let Some((open, close)) = [('「', '」'), ('『', '』')]
        .into_iter()
        .find(|(open, _)| trimmed.starts_with(*open))
        && let Some(at) = trimmed.find(close)
    {
        let inner = &trimmed[open.len_utf8()..at];
        let rest = trimmed[at + close.len_utf8()..]
            .trim_start_matches(|c: char| c.is_whitespace() || "/／-–—|｜:：".contains(c));
        push(&mut out, inner, Some(rest), Layout::Quoted, Side::Left);
        // `「title／artist」Nameさんソロ` names the artist inside the quotes.
        split(&mut out, inner);
    }
    split(&mut out, trimmed);
    for at in [
        find_ascii_ci(trimmed, " by "),
        rfind_ascii_ci(trimmed, " by "),
    ]
    .into_iter()
    .flatten()
    {
        push(
            &mut out,
            &trimmed[..at],
            Some(&trimmed[at + 4..]),
            Layout::By,
            Side::Left,
        );
    }
    for (open, close) in [('(', ')'), ('（', '）')] {
        if let Some(inner) = trimmed.strip_suffix(close)
            && let Some(at) = inner.rfind(open)
        {
            let artist = &inner[at + open.len_utf8()..];
            push(
                &mut out,
                &trimmed[..at],
                Some(artist),
                Layout::Paren,
                Side::Left,
            );
        }
    }
    push(&mut out, trimmed, None, Layout::Whole, Side::Left);
    out
}

fn rfind_ascii_ci(text: &str, needle: &str) -> Option<usize> {
    text.char_indices().map(|(i, _)| i).rfind(|&i| {
        text.get(i..i + needle.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(needle))
    })
}

fn find_ascii_ci(text: &str, needle: &str) -> Option<usize> {
    text.char_indices().map(|(i, _)| i).find(|&i| {
        text.get(i..i + needle.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(needle))
    })
}

/// The title keys to look up. Bracket removal needs a verified artist; labels never do.
pub(crate) fn variants(title: &str, artist: bool) -> Vec<(String, bool)> {
    let exact = key(title);
    let mut out = vec![(exact.clone(), false)];
    let unfeatured = without_feat(title);
    let mut shortened = vec![strip_labels(title), unfeatured, strip_labels(unfeatured)];
    let bare = without_brackets(title);
    let base = without_subtitle(&bare);
    if artist {
        shortened.push(&bare);
        shortened.push(strip_labels(&bare));
        shortened.push(base);
    }
    for text in shortened {
        let k = key(text);
        if !k.is_empty() && !out.iter().any(|(o, _)| *o == k) {
            out.push((k, true));
        }
    }
    out.retain(|(k, _)| !k.is_empty());
    out
}

/// The title before a trailing `～subtitle～`.
fn without_subtitle(title: &str) -> &str {
    let wave = ['~', '～', '〜'];
    title
        .trim_end()
        .strip_suffix(wave)
        .and_then(|inner| Some(&inner[..inner.rfind(wave)?]))
        .unwrap_or(title)
}

/// The title before a `feat.` or `ft.` credit.
fn without_feat(title: &str) -> &str {
    let lower = title.to_ascii_lowercase();
    let cut = ["feat.", "feat ", "ft.", "featuring "]
        .iter()
        .filter_map(|word| {
            lower
                .match_indices(word)
                .map(|(at, _)| at)
                .find(|&at| at > 0 && lower[..at].chars().next_back().is_some_and(credit_boundary))
        })
        .min();
    match cut {
        Some(at) => {
            title[..at].trim_end_matches(|c: char| c.is_whitespace() || "([（【".contains(c))
        }
        None => title,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    Exact,
    Direct,
    Indirect,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SongId {
    kind: Kind,
    id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Work,
    ArtistTitle,
    User,
}

struct Candidate {
    recording: Recording,
    tier: Tier,
    /// The whole written artist matched, not only a piece.
    whole: bool,
    /// A written artist is among the credited artists.
    credited: bool,
    /// A written artist appears in the credit text itself.
    in_text: bool,
    interpretation: usize,
}

impl Candidate {
    fn evidence(&self) -> (Tier, bool) {
        (self.tier, !self.whole)
    }
}

fn identity(recording: &Recording) -> Option<SongId> {
    if recording.user {
        return Some(SongId {
            kind: Kind::User,
            id: recording.mbid.to_string(),
        });
    }
    match recording.works.as_slice() {
        [work] => Some(SongId {
            kind: Kind::Work,
            id: work.mbid.to_string(),
        }),
        [] => {
            let base = key(strip_labels(&recording.name));
            let artist = recording.artists.first()?;
            (!base.is_empty()).then(|| SongId {
                kind: Kind::ArtistTitle,
                id: format!("{artist}:{base}"),
            })
        }
        _ => None,
    }
}

struct Written {
    whole: String,
    pieces: Vec<String>,
    whole_ids: BTreeSet<Uuid>,
    piece_ids: BTreeSet<Uuid>,
}

impl Written {
    fn new(artist: &str, catalog: &dyn Catalog) -> rusqlite::Result<Self> {
        let whole = key(artist);
        let pieces = artist_pieces(artist);
        let whole_ids = catalog.artists(&whole)?;
        let mut piece_ids = BTreeSet::new();
        for piece in &pieces {
            piece_ids.extend(catalog.artists(piece)?);
        }
        Ok(Self {
            whole,
            pieces,
            whole_ids,
            piece_ids,
        })
    }
}

/// Match one body against all layers.
pub fn match_body(body: &str, catalog: &dyn Catalog) -> rusqlite::Result<Match> {
    match_readings(&interpretations(body), catalog)
}

pub(super) fn match_readings(
    interpretations: &[Interpretation],
    catalog: &dyn Catalog,
) -> rusqlite::Result<Match> {
    let mut candidates = Vec::new();
    for (n, interpretation) in interpretations.iter().enumerate() {
        let Some(artist) = &interpretation.artist else {
            continue;
        };
        let written = Written::new(artist, catalog)?;
        for (title, shortened) in variants(&interpretation.title, true) {
            for hit in catalog.titles(&title)? {
                let recording = hit.recording;
                let credit = key(&recording.credit);
                let writers = recording.works.iter().flat_map(|w| &w.writers);
                let all: BTreeSet<&Uuid> = recording.artists.iter().chain(writers).collect();
                let text_whole = credit == written.whole;
                let text_piece = written.pieces.contains(&credit);
                let whole = text_whole || all.iter().any(|id| written.whole_ids.contains(id));
                let piece = text_piece || all.iter().any(|id| written.piece_ids.contains(id));
                if !whole && !piece {
                    continue;
                }
                let credited = text_whole
                    || text_piece
                    || recording
                        .artists
                        .iter()
                        .any(|id| written.whole_ids.contains(id) || written.piece_ids.contains(id));
                let in_text = credit.contains(written.whole.as_str())
                    || written.pieces.iter().any(|p| credit.contains(p.as_str()));
                candidates.push(Candidate {
                    tier: tier(shortened, hit.basis),
                    recording,
                    whole,
                    credited,
                    in_text,
                    interpretation: n,
                });
            }
        }
    }
    let by_artist = !candidates.is_empty();
    if !by_artist
        && let Some(n) = interpretations
            .iter()
            .position(|i| i.layout == Layout::Whole)
    {
        for (title, shortened) in variants(&interpretations[n].title, false) {
            for hit in catalog.titles(&title)? {
                candidates.push(Candidate {
                    tier: tier(shortened, hit.basis),
                    recording: hit.recording,
                    whole: false,
                    credited: false,
                    in_text: false,
                    interpretation: n,
                });
            }
        }
    }
    let Some(best) = candidates.iter().map(Candidate::evidence).min() else {
        return Ok(Match::None);
    };
    let top: Vec<usize> = (0..candidates.len())
        .filter(|&i| candidates[i].evidence() == best)
        .collect();

    // A unique Work absorbs Work-less versions, such as live or alias recordings.
    let mut ids: Vec<Option<SongId>> = candidates.iter().map(|c| identity(&c.recording)).collect();
    let mut absorbed = vec![false; candidates.len()];
    let mut levels: Vec<(Tier, bool)> = candidates.iter().map(Candidate::evidence).collect();
    levels.sort();
    levels.dedup();
    let works = levels.iter().find_map(|&level| {
        let works: BTreeSet<Uuid> = candidates
            .iter()
            .filter(|c| c.evidence() == level)
            .flat_map(|c| c.recording.works.iter().map(|w| w.mbid))
            .collect();
        (!works.is_empty()).then_some(works)
    });
    if let Some(works) = works
        && let [work] = works.into_iter().collect::<Vec<_>>().as_slice()
    {
        let linked = || {
            candidates
                .iter()
                .filter(|c| c.recording.works.iter().any(|w| w.mbid == *work))
        };
        let firsts: BTreeSet<Uuid> = linked()
            .filter_map(|c| c.recording.artists.first().copied())
            .collect();
        // Only a version read the same way joins, never the reversed or a split reading.
        let readings: BTreeSet<usize> = linked().map(|c| c.interpretation).collect();
        for &i in &top {
            let recording = &candidates[i].recording;
            if recording.works.is_empty()
                && !recording.user
                && readings.contains(&candidates[i].interpretation)
                && (by_artist
                    || recording
                        .artists
                        .first()
                        .is_some_and(|a| firsts.contains(a)))
            {
                absorbed[i] = true;
                ids[i] = Some(SongId {
                    kind: Kind::Work,
                    id: work.to_string(),
                });
            }
        }
    }

    let mut remaining: BTreeSet<Option<SongId>> = top.iter().map(|&i| ids[i].clone()).collect();
    let titles = |remaining: &BTreeSet<Option<SongId>>| -> Option<BTreeSet<String>> {
        remaining
            .iter()
            .map(|id| {
                let id = id.as_ref()?;
                let i = top.iter().copied().find(|&i| ids[i].as_ref() == Some(id))?;
                Some(key(&display_title(&candidates, i, id)))
            })
            .collect()
    };
    if remaining.len() > 1 && by_artist && titles(&remaining).is_some_and(|t| t.len() == 1) {
        let narrow = |remaining: &mut BTreeSet<Option<SongId>>,
                      keep: &dyn Fn(&Candidate) -> bool| {
            let kept: BTreeSet<Option<SongId>> = top
                .iter()
                .filter(|&&i| remaining.contains(&ids[i]) && keep(&candidates[i]))
                .map(|&i| ids[i].clone())
                .collect();
            if !kept.is_empty() {
                *remaining = kept;
            }
        };
        narrow(&mut remaining, &|c| c.in_text);
        narrow(&mut remaining, &|c| c.recording.studio());
    }
    let id = match remaining.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(id)] => id.clone(),
        several => {
            let several: BTreeSet<Option<SongId>> = several.iter().cloned().collect();
            let title = titles(&several).filter(|t| t.len() == 1).and_then(|_| {
                let id = several.first()?.as_ref()?;
                let i = top.iter().copied().find(|&i| ids[i].as_ref() == Some(id))?;
                Some(display_title(&candidates, i, id))
            });
            return Ok(Match::Several { title });
        }
    };

    // The representative: the written artist's own credit, then its studio original.
    let representative = (0..candidates.len())
        .filter(|&i| ids[i].as_ref() == Some(&id))
        .min_by_key(|&i| {
            let c = &candidates[i];
            let (base, _) = split_labels(&c.recording.name);
            (
                !c.credited,
                !c.in_text,
                !c.recording.studio(),
                absorbed[i],
                c.tier,
                c.recording.artists.len(),
                base.len() != c.recording.name.trim().len(),
                // A shorter twin is usually an unlabelled TV edit.
                std::cmp::Reverse(c.recording.length),
                c.recording.mbid,
            )
        })
        .expect("the chosen ID has a candidate");
    let chosen = &candidates[representative];
    let recording = &chosen.recording;
    let interpretation = &interpretations[chosen.interpretation];
    let mut length = recording.length.filter(|_| recording.studio());
    if length.is_none() {
        length = (0..candidates.len())
            .filter(|&i| ids[i].as_ref() == Some(&id) && candidates[i].recording.studio())
            .find_map(|i| candidates[i].recording.length);
    }
    if length.is_none()
        && id.kind == Kind::Work
        && let Ok(work) = Uuid::parse_str(&id.id)
    {
        length = catalog.work_length(work)?;
    }
    let link = SongLink {
        kind: match id.kind {
            Kind::Work => SongKind::Work,
            Kind::ArtistTitle => SongKind::ArtistTitle,
            Kind::User => SongKind::User,
        },
        title: display_title(&candidates, representative, &id),
        artist: recording.credit.clone(),
        recording: (!recording.user).then_some(recording.mbid),
        id: id.id,
    };
    Ok(Match::Song {
        link,
        length: length.or(recording.length),
        by_artist,
        layout: interpretation.layout,
        side: interpretation.side,
    })
}

/// Songs whose title keys start with the query, from local layers only. A single Latin letter
/// or digit matches only that exact key.
pub fn suggest(query: &str, catalog: &dyn Catalog) -> rusqlite::Result<Vec<SongLink>> {
    let prefix = key(query);
    let mut chars = prefix.chars();
    let exact =
        matches!((chars.next(), chars.next()), (Some(c), None) if c.is_ascii_alphanumeric());
    if prefix.is_empty() {
        return Ok(Vec::new());
    }
    let mut hits = catalog.prefix(&prefix, exact, SUGGEST_READ)?;
    // Closer keys first, then the studio original of each song.
    hits.sort_by_key(|(key, hit)| {
        (
            key.chars().count(),
            key.clone(),
            !hit.recording.studio(),
            hit.recording.mbid,
        )
    });
    let mut songs: Vec<SongLink> = Vec::new();
    for (_, hit) in hits {
        let Some(id) = identity(&hit.recording) else {
            continue;
        };
        if songs.len() == SUGGESTIONS {
            break;
        }
        let kind = match id.kind {
            Kind::Work => SongKind::Work,
            Kind::ArtistTitle => SongKind::ArtistTitle,
            Kind::User => SongKind::User,
        };
        if songs.iter().any(|s| s.kind == kind && s.id == id.id) {
            continue;
        }
        let title = match id.kind {
            Kind::Work => (hit.recording.works.iter())
                .find(|w| w.mbid.to_string() == id.id)
                .map(|w| w.name.clone()),
            _ => None,
        }
        .unwrap_or_else(|| strip_labels(&hit.recording.name).to_owned());
        songs.push(SongLink {
            kind,
            title,
            artist: hit.recording.credit.clone(),
            recording: (!hit.recording.user).then_some(hit.recording.mbid),
            id: id.id,
        });
    }
    Ok(songs)
}

/// Song suggestions offered at once.
pub const SUGGESTIONS: usize = 8;
/// Title keys read per suggestion list, shortest first, so versions of one song leave room for
/// others.
const SUGGEST_READ: usize = 16;

fn tier(shortened: bool, basis: Basis) -> Tier {
    match (shortened, basis) {
        (false, Basis::Name) => Tier::Exact,
        (_, Basis::Work) => Tier::Indirect,
        _ => Tier::Direct,
    }
}

/// The Work name, else the recording name without version labels.
fn display_title(candidates: &[Candidate], at: usize, id: &SongId) -> String {
    if id.kind == Kind::Work
        && let Some(work) = candidates
            .iter()
            .flat_map(|c| &c.recording.works)
            .find(|w| w.mbid.to_string() == id.id)
    {
        return work.name.clone();
    }
    strip_labels(&candidates[at].recording.name).to_owned()
}

#[cfg(test)]
#[path = "matching_tests.rs"]
mod tests;
