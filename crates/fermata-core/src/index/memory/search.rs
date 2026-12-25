//! Searches talk by words and by meaning.

use std::collections::HashMap;

use rusqlite::{params, params_from_iter};
use serde::Serialize;

use super::super::transcripts::grams_query;
use super::super::{Error, Result, Workspace};
use super::read::{narrows, near_song, places};
use super::{LINE, id, line};
use crate::archive::{ChannelId, ItemId};
use crate::library::{fold, query_words};
use crate::memory::search::{Candidate, Match, Meaning, rank};
use crate::memory::{DistributionStream, MemoryLine, SearchFilter, SearchHit, Today};

/// Seconds between talk and a moment that it still belongs to.
const NEAR_MOMENT: f64 = 30.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MemorySearch {
    /// The best first.
    pub hits: Vec<SearchHit>,
    /// The broadcasts that match most.
    pub streams: Vec<DistributionStream>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TermAppearance {
    pub item: ItemId,
    pub line_idx: u32,
    pub line: MemoryLine,
}

/// Which words of a query a talk line holds, one bit each.
struct LineWords {
    item: ItemId,
    idx: u32,
    /// In the line itself or its translation.
    own: u32,
    /// Only in the line joined with the next one.
    joined: u32,
    line: MemoryLine,
}

/// When the moments that a filter asks for happen, or `None` when it asks for none.
struct Moments(Option<HashMap<ItemId, Vec<f64>>>);

impl Moments {
    /// Whether talk from `start_s` to `end_s` belongs to one of them.
    fn hold(&self, item: ItemId, start_s: f64, end_s: f64) -> bool {
        let near = start_s - NEAR_MOMENT..=end_s + NEAR_MOMENT;
        self.0.as_ref().is_none_or(|moments| {
            (moments.get(&item)).is_some_and(|times| times.iter().any(|at| near.contains(at)))
        })
    }
}

impl Workspace {
    /// Finds the chunks whose talk or its translation holds every word of `query`, as
    /// [`fold`] writes them.
    pub fn search_memory_lexical(
        &self,
        channel: ChannelId,
        query: &str,
        filter: &SearchFilter,
        today: Today,
        limit: usize,
    ) -> Result<MemorySearch> {
        self.search_chunks(channel, query, None, filter, today, limit)
    }

    /// Finds the chunks closest to `query` in meaning, where any of its words counts too. Items
    /// without vectors of the store's model are found by their words alone.
    pub fn search_memory(
        &self,
        channel: ChannelId,
        query: &str,
        meaning: Meaning,
        filter: &SearchFilter,
        today: Today,
        limit: usize,
    ) -> Result<MemorySearch> {
        self.search_chunks(channel, query, Some(meaning), filter, today, limit)
    }

    fn search_chunks(
        &self,
        channel: ChannelId,
        query: &str,
        meaning: Option<Meaning>,
        filter: &SearchFilter,
        today: Today,
        limit: usize,
    ) -> Result<MemorySearch> {
        let query = fold(query);
        let words = query_words(&query);
        if words.is_empty() && meaning.is_none() {
            return Ok(MemorySearch::default());
        }
        // The rows of a hit are read last, and must still be those that were ranked.
        let _read = self.read()?;
        let items = self.memory_scope(channel, filter, today)?;
        let model = meaning.as_ref().map(|meaning| meaning.vectors.model());
        let mut candidates = self.memory_candidates(&items, filter, model)?;
        let lines = self.lines_with(&items, &words)?;
        weigh(&mut candidates, &lines, words.len(), meaning.is_none());
        let (matches, streams) = rank(&candidates, meaning, limit).map_err(Error::Vectors)?;
        let hits = (matches.iter())
            .map(|found| self.memory_hit(&candidates[found.candidate], found))
            .collect::<Result<_>>()?;
        Ok(MemorySearch { hits, streams })
    }

    /// Every talk line of the channel that holds `term`, the oldest first.
    pub fn channel_memory_term_appearances(
        &self,
        channel: ChannelId,
        term: &str,
        filter: &SearchFilter,
        today: Today,
    ) -> Result<Vec<TermAppearance>> {
        let term = fold(term.trim());
        if term.is_empty() {
            return Ok(Vec::new());
        }
        let items = self.memory_scope(channel, filter, today)?;
        let moments = self.moments_of(&items, filter)?;
        let mut found = Vec::new();
        for one in self.lines_with(&items, &[&term])? {
            let anchor = filter.anchor.as_ref();
            let kept = one.own != 0
                && anchor.is_none_or(|anchor| anchor.holds(&one.line))
                && moments.hold(one.item, one.line.start_s, one.line.end_s);
            if kept {
                found.push(TermAppearance {
                    item: one.item,
                    line_idx: one.idx,
                    line: one.line,
                });
            }
        }
        let places = places(&items);
        found.sort_by_key(|one| (std::cmp::Reverse(places[&one.item]), one.line_idx));
        Ok(found)
    }

    fn moments_of(&self, items: &[ItemId], filter: &SearchFilter) -> Result<Moments> {
        let Some(kind) = filter.moment else {
            return Ok(Moments(None));
        };
        let mut statement = self.db.prepare_cached(
            "SELECT item, t_s FROM memory_moments
             WHERE kind = ?1 AND item IN (SELECT value FROM json_each(?2))",
        )?;
        let mut rows = statement.query([kind.key(), &serde_json::to_string(items)?])?;
        let mut found: HashMap<_, Vec<_>> = HashMap::new();
        while let Some(row) = rows.next()? {
            (found.entry(id(row, 0)?).or_default()).push(row.get(1)?);
        }
        Ok(Moments(Some(found)))
    }

    /// The chunks of `items` that `filter` allows, in the order of `items`.
    fn memory_candidates(
        &self,
        items: &[ItemId],
        filter: &SearchFilter,
        model: Option<&str>,
    ) -> Result<Vec<Candidate>> {
        let (near, song) = near_song(filter, "l.idx BETWEEN m.first_line AND m.last_line", "m");
        let narrows = narrows(filter);
        let mut found = self
            .db
            .prepare_cached(&format!(
                "SELECT m.item, m.idx, m.start_s, m.end_s, m.first_line, m.last_line, {near},
                    i.embedded_model IS ?3 AND ?3 IS NOT NULL
                 FROM memory_chunks m JOIN memory_items i ON i.item = m.item
                 WHERE m.item IN (SELECT value FROM json_each(?1)) ORDER BY m.item, m.idx"
            ))?
            .query_and_then(params![serde_json::to_string(items)?, song, model], |row| {
                Ok(Candidate {
                    item: id(row, 0)?,
                    chunk_idx: row.get(1)?,
                    start_s: row.get(2)?,
                    end_s: row.get(3)?,
                    first_line: row.get(4)?,
                    last_line: row.get(5)?,
                    near_song: row.get(6)?,
                    embedded: row.get(7)?,
                    lexical: 0.0,
                    lexical_line: None,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let moments = self.moments_of(items, filter)?;
        found.retain(|one| {
            (one.near_song || !narrows) && moments.hold(one.item, one.start_s, one.end_s)
        });
        let places = places(items);
        found.sort_by_key(|one| places[&one.item]);
        Ok(found)
    }

    /// The talk lines of `items` that hold any of the folded `words`, in the order of their items'
    /// IDs and then in time.
    fn lines_with(&self, items: &[ItemId], words: &[&str]) -> Result<Vec<LineWords>> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        // A word without letters or digits is in no gram, so every line may hold it.
        let grams: Option<Vec<_>> = words.iter().map(|word| grams_query(&[word])).collect();
        let grams = grams.map(|grams| grams.join(" OR "));
        // The plus keeps SQLite from reading every line of the items instead of the grams' rows.
        let narrowed = match &grams {
            Some(_) => {
                "l.rowid IN (SELECT rowid FROM memory_lines_fts WHERE memory_lines_fts MATCH ?2)
                 AND +l.item"
            }
            None => "l.item",
        };
        let mut statement = self.db.prepare_cached(&format!(
            "SELECT l.item, l.idx, l.folded, coalesce(n.folded, ''), {LINE} FROM memory_lines l
             LEFT JOIN memory_lines n ON n.item = l.item AND n.idx = l.idx + 1 AND NOT n.is_lyric
             WHERE NOT l.is_lyric AND {narrowed} IN (SELECT value FROM json_each(?1))
             ORDER BY l.item, l.idx"
        ))?;
        let bound = [serde_json::to_string(items)?].into_iter().chain(grams);
        let mut rows = statement.query(params_from_iter(bound))?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let (folded, next): (String, String) = (row.get(2)?, row.get(3)?);
            let line = line(row, 4)?;
            let korean = line.text_ko.as_deref().map(fold);
            let held = |held: &dyn Fn(&str) -> bool| {
                (words.iter().enumerate())
                    .filter(|(_, word)| held(word))
                    .fold(0, |bits, (at, _)| bits | 1 << at)
            };
            let own = held(&|word| {
                folded.contains(word) || korean.as_ref().is_some_and(|text| text.contains(word))
            });
            let both = [folded.as_str(), &next].concat();
            let joined = held(&|word| both.contains(word) && !next.contains(word)) & !own;
            if own | joined != 0 {
                found.push(LineWords {
                    item: id(row, 0)?,
                    idx: row.get(1)?,
                    own,
                    joined,
                    line,
                });
            }
        }
        Ok(found)
    }

    fn memory_line(&self, item: ItemId, idx: u32) -> Result<MemoryLine> {
        self.db
            .prepare_cached(&format!(
                "SELECT {LINE} FROM memory_lines l WHERE l.item = ?1 AND l.idx = ?2"
            ))?
            .query_row(params![item.to_string(), idx], |row| Ok(line(row, 0)))?
    }

    fn memory_hit(&self, of: &Candidate, found: &Match) -> Result<SearchHit> {
        let text = self
            .db
            .prepare_cached("SELECT text FROM memory_chunks WHERE item = ?1 AND idx = ?2")?
            .query_row(params![of.item.to_string(), of.chunk_idx], |row| row.get(0))?;
        Ok(SearchHit {
            item: of.item,
            chunk_idx: of.chunk_idx,
            start_s: of.start_s,
            end_s: of.end_s,
            text,
            score: found.score,
            line_idx: found.line_idx,
            line: self.memory_line(of.item, found.line_idx)?,
        })
    }
}

/// Sets how well each candidate holds the words of `lines`: the share of the `words` it holds,
/// more with more of such lines, up to 1 for the best. With `every`, a chunk without all of them
/// holds none.
fn weigh(candidates: &mut [Candidate], lines: &[LineWords], words: usize, every: bool) {
    let mut by_item: HashMap<ItemId, &[LineWords]> = HashMap::new();
    for of in lines.chunk_by(|a, b| a.item == b.item) {
        by_item.insert(of[0].item, of);
    }
    let mut most = 0.0_f32;
    for one in candidates.iter_mut() {
        let Some(lines) = by_item.get(&one.item) else {
            continue;
        };
        let from = lines.partition_point(|line| line.idx < one.first_line);
        let to = lines.partition_point(|line| line.idx <= one.last_line);
        let held = |line: &LineWords| line.own | line.joined;
        let lines = &lines[from..to];
        let all = lines
            .iter()
            .fold(0, |all, line| all | held(line))
            .count_ones() as usize;
        if all == 0 || every && all < words {
            continue;
        }
        let often = lines.len() as f32 / (lines.len() + 1) as f32;
        one.lexical = all as f32 / words as f32 * often;
        // The last of equals wins in `max_by_key`, so the lines are read backwards.
        let best = lines
            .iter()
            .rev()
            .max_by_key(|line| held(line).count_ones());
        one.lexical_line = best.map(|line| line.idx);
        most = most.max(often);
    }
    for one in candidates.iter_mut().filter(|one| one.lexical > 0.0) {
        one.lexical /= most;
    }
}
