//! Finds segments of each item's shown transcript. Reads only the Workspace's cache.

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;

use super::{LibraryItem, SearchScope, fold, library_item, query_words};
use crate::archive::music::{SetlistTime, Timebase};
use crate::archive::{
    Channel, ChannelId, EditSegment, Item, ItemEntry, ItemId, Segment, TranscriptSource,
};
use crate::index::{self, SearchRow, Source, TranscriptHead, Workspace};
use crate::music::stats::{Play, play_at};
use crate::music::{On, place};
use crate::transcripts::view::GENERATED;
use crate::transcripts::{self, Pick, caption_clock, sort_by_start, start_of};

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TranscriptResults {
    /// By broadcast, newest first unless sorted by the oldest, then by start.
    pub hits: Vec<TranscriptHit>,
    /// Total matching segments, before the limit.
    pub count: u32,
    /// The channels of every segment that matches when the scope names no channel.
    pub channels: BTreeSet<ChannelId>,
}

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TranscriptHit {
    pub item: LibraryItem,
    /// The segment's text, followed by the next segment's when only both hold every word, in
    /// parts with the matches marked.
    pub text: Vec<TextPart>,
    /// On the item's clock, where placed.
    pub start: Option<f64>,
    /// On the online video's own seconds, where placed.
    pub remote: Option<f64>,
    /// Where it can play, if anywhere.
    pub play: Option<Play>,
    /// The source it was found in, as the watch panel names it: [`GENERATED`] or the caption
    /// attachment's file name.
    pub source: String,
    /// The words span this segment and the next, which the watch panel reveals together.
    pub joined: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextPart {
    pub text: String,
    pub marked: bool,
}

/// Hits read through the index cost about as much as this many rows read without it, about
/// what an hour of speech holds. Common words read the items that the limit reaches in full.
const ROWS_PER_ITEM: usize = 1000;

/// An item whose shown source holds hits.
struct Found<'a> {
    entry: &'a ItemEntry,
    channel: &'a Channel,
    /// The shown caption file, or `None` for Fermata's transcript.
    caption: Option<String>,
    count: u32,
    /// The hits, when they had to be worked out to be counted.
    hits: Option<Vec<Hit>>,
}

/// A hit before it is shown.
struct Hit {
    time: SetlistTime,
    text: String,
    /// The next segment's text, when only both hold every word.
    joined: Option<String>,
}

/// Segments of each item's shown transcript that hold every word, alone or joined with the next
/// segment of the same source on its clock. Blank finds nothing.
pub fn search_transcripts(
    workspace: &Workspace,
    scope: &SearchScope,
) -> index::Result<TranscriptResults> {
    let folded = fold(&scope.text);
    let limit = scope.limit();
    let mut found_channels = BTreeSet::new();
    let words = query_words(&folded);
    if words.is_empty() {
        return Ok(TranscriptResults {
            hits: Vec::new(),
            count: 0,
            channels: found_channels,
        });
    }
    let counts: HashMap<Source, u32> = (workspace.transcript_hit_counts(&words)?.into_iter())
        .map(|(item, caption, count)| ((item, caption), count))
        .collect();
    let counted = counts.keys().map(|(item, _)| *item).collect();
    let heads = workspace.transcript_heads(&counted)?;
    // Few items hold a rare word, and reading every item costs far more than finding it.
    let ids: Vec<ItemId> = heads.keys().copied().collect();
    let items = workspace.items_by_id(&ids)?;
    let owners = items.values().map(|entry| entry.owner).collect();
    let channels = workspace.channels_by_id(&owners)?;
    let facts = workspace.item_facts_of(&ids)?;
    let hidden = workspace.hidden_of(&ids)?;
    let mut found = Vec::new();
    for (id, head) in &heads {
        let Some(entry) = items.get(id).filter(|_| !hidden.contains(id)) else {
            continue;
        };
        let Some(channel) = channels.get(&entry.owner) else {
            continue;
        };
        let item = &entry.record;
        let deferred = (head.deferred && head.fermata)
            .then(|| workspace.fermata_rows(*id))
            .transpose()?
            .map(|rows| deferred_rows(item, rows));
        let fermata = (deferred.as_ref()).map_or(head.fermata, |rows| {
            rows.iter().any(|row| !row.text.trim().is_empty())
        });
        let Some(shown) = shown_source(item, head, fermata) else {
            continue;
        };
        let caption = match shown {
            TranscriptSource::Generated => None,
            TranscriptSource::Caption(file) => Some(file),
        };
        let (count, hits) = if let (None, Some(rows)) = (&caption, &deferred) {
            let hits: Vec<Hit> = (rows.iter())
                .filter_map(|row| hit(row, None, &words))
                .collect();
            (u32::try_from(hits.len()).unwrap_or(u32::MAX), Some(hits))
        } else {
            let count = counts.get(&(*id, caption.clone())).copied();
            (count.unwrap_or(0), None)
        };
        if count == 0 {
            continue;
        }
        found_channels.insert(entry.owner);
        if scope.holds(entry.owner) {
            found.push(Found {
                entry,
                channel: &channel.record,
                caption,
                count,
                hits,
            });
        }
    }
    found.sort_by_cached_key(|found| {
        let item = &found.entry.record;
        (scope.by_date(facts.at(item)), item.id())
    });
    let count = found
        .iter()
        .map(|found| found.count)
        .fold(0, u32::saturating_add);
    // Only the items that the limit reaches are read again.
    let mut reached = 0;
    let found: Vec<Found> = (found.into_iter())
        .take_while(|found| {
            let more = reached < limit;
            reached += found.count as usize;
            more
        })
        .collect();
    let unread: Vec<Source> = (found.iter())
        .filter(|found| found.hits.is_none())
        .map(|found| (found.entry.record.id(), found.caption.clone()))
        .collect();
    let narrow = (count as usize) < unread.len() * ROWS_PER_ITEM;
    let mut rows = workspace.transcript_hits(&unread, &words, narrow)?;
    let mut shown = Vec::new();
    for found in found {
        let item = &found.entry.record;
        let key = (found.caption.clone()).unwrap_or_else(|| GENERATED.to_owned());
        let hits = match found.hits {
            Some(hits) => hits,
            None => {
                let clock = found.caption.as_ref().map(|_| caption_clock(item));
                let source = (item.id(), found.caption);
                (rows.remove(&source).unwrap_or_default().iter())
                    .filter_map(|row| hit(row, clock, &words))
                    .collect()
            }
        };
        let summary = library_item(found.entry, found.channel, &facts);
        for hit in sort_by_start(item, hits, |hit| hit.time) {
            if shown.len() == limit {
                break;
            }
            let start = place(item, hit.time, On::Item, false);
            let remote = place(item, hit.time, On::Remote, false);
            shown.push(TranscriptHit {
                item: summary.clone(),
                text: marked(&hit.text, hit.joined.as_deref(), &words),
                start,
                remote,
                play: play_at(found.entry, start, remote),
                source: key.clone(),
                joined: hit.joined.is_some(),
            });
        }
    }
    Ok(TranscriptResults {
        hits: shown,
        count,
        channels: found_channels,
    })
}

fn shown_source(item: &Item, head: &TranscriptHead, fermata: bool) -> Option<TranscriptSource> {
    transcripts::shown_source(item, head.source.as_ref(), fermata, |file| {
        head.captions.iter().any(|held| held == file)
    })
}

/// Whether `folded` alone holds every word, or only joined with `next` while `next` alone does
/// not, which would make that segment the hit. `None` when neither.
fn judge(words: &[&str], folded: &str, next: Option<&str>) -> Option<bool> {
    let holds = |text: &str| words.iter().all(|word| text.contains(word));
    if holds(folded) {
        return Some(false);
    }
    let next = next?;
    (holds(&format!("{folded}{next}")) && !holds(next)).then_some(true)
}

/// A row that the Workspace found as a hit. `clock` is the captions' clock, or `None` for
/// Fermata's transcript, whose rows name theirs.
fn hit(row: &SearchRow, clock: Option<Timebase>, words: &[&str]) -> Option<Hit> {
    let next = row.next.as_ref();
    let joined = judge(words, &row.folded, next.map(|(_, folded)| folded.as_str()))?;
    let time = match clock {
        Some(clock) => SetlistTime {
            clock,
            seconds: row.span.start(),
        },
        None => start_of(row.span),
    };
    Some(Hit {
        time,
        text: row.text.clone(),
        joined: joined.then(|| next.map(|(text, _)| text.clone())).flatten(),
    })
}

/// Fermata's shown rows with the person's edits applied, each with the next on its clock, when
/// which rows show and follow each other depends on the maps.
fn deferred_rows(item: &Item, rows: Vec<SearchRow>) -> Vec<SearchRow> {
    let (mut generated, mut edits) = (Vec::new(), Vec::new());
    let (mut generated_rows, mut edit_rows) = (Vec::new(), Vec::new());
    for row in rows {
        match row.edit {
            Some(id) => {
                edits.push(EditSegment::with_id(id, row.span, row.text.clone()));
                edit_rows.push(row);
            }
            None => {
                generated.push(Segment::new(row.span, row.text.clone()));
                generated_rows.push(row);
            }
        }
    }
    let row = |pick| match pick {
        Pick::Generated(at) => &generated_rows[at],
        Pick::Edited(at) => &edit_rows[at],
    };
    (transcripts::shown_sequence(item, &generated, &edits).into_iter())
        .map(|(pick, next)| SearchRow {
            next: next
                .map(row)
                .map(|next| (next.text.clone(), next.folded.clone())),
            ..row(pick).clone()
        })
        .collect()
}

/// `text`, then `joined` after a space, in parts with every folded word's matches marked.
fn marked(text: &str, joined: Option<&str>, words: &[&str]) -> Vec<TextPart> {
    let whole = format!("{text}{}", joined.unwrap_or(""));
    // Where each character boundary of `whole` falls in its folded text, in characters. Each
    // segment folds alone, as search matched it.
    let mut bounds: Vec<(usize, usize)> = Vec::new();
    let mut folded: Vec<char> = Vec::new();
    for (piece, from) in std::iter::once((text, 0)).chain(joined.map(|next| (next, text.len()))) {
        let base = folded.len();
        bounds.extend(
            (piece.char_indices().map(|(at, _)| at))
                .chain(std::iter::once(piece.len()))
                .map(|at| (from + at, base + fold(&piece[..at]).chars().count())),
        );
        folded.extend(fold(piece).chars());
    }
    bounds.dedup();
    let mut marks = vec![false; folded.len()];
    for word in words {
        let word: Vec<char> = word.chars().collect();
        for start in 0..folded.len().saturating_sub(word.len() - 1) {
            if folded[start..].starts_with(&word) {
                marks[start..start + word.len()].fill(true);
            }
        }
    }
    let mut parts: Vec<TextPart> = Vec::new();
    let mut push = |piece: &str, marked: bool| {
        if piece.is_empty() {
            return;
        }
        match parts.last_mut() {
            Some(last) if last.marked == marked => last.text.push_str(piece),
            _ => parts.push(TextPart {
                text: piece.to_owned(),
                marked,
            }),
        }
    };
    // A character that folds into the one before it, such as a combining mark, goes with it.
    let mut marked = false;
    for pair in bounds.windows(2) {
        let [(from, folded_from), (to, folded_to)] = [pair[0], pair[1]];
        if joined.is_some() && from == text.len() {
            push(" ", false);
        }
        if folded_from < folded_to {
            marked = (marks.get(folded_from..folded_to)).is_some_and(|marks| marks.contains(&true));
        }
        push(&whole[from..to], marked);
    }
    parts
}

#[cfg(test)]
#[path = "transcripts_tests.rs"]
mod tests;
