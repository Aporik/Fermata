//! Ranks the chunks of a search by meaning and words, and lays the scores along each broadcast.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use super::vectors::{ChannelVectors, normalized};
use super::{DistributionCell, DistributionStream};
use crate::archive::ItemId;

/// Chunks whose lines are read from the disk.
const SHORTLIST: usize = 200;
const MEANING: f32 = 0.7;
const WORDS: f32 = 0.3;
/// Talk next to the song that a search asks about.
const NEAR_SONG: f32 = 0.1;
/// Seconds of a [`DistributionCell`].
const CELL: f64 = 300.0;
/// Broadcasts that a distribution names.
const STREAMS: usize = 15;

/// A chunk that passed a search's filters.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub item: ItemId,
    pub chunk_idx: u32,
    pub start_s: f64,
    pub end_s: f64,
    pub first_line: u32,
    pub last_line: u32,
    /// How well it holds the words, from 0 to 1.
    pub lexical: f32,
    /// Its line that holds the most words.
    pub lexical_line: Option<u32>,
    pub near_song: bool,
    /// The store's vectors are of this item as it is now.
    pub embedded: bool,
}

/// A query's embedding and the vectors to compare it with.
#[derive(Debug)]
pub struct Meaning<'a> {
    pub vectors: &'a mut ChannelVectors,
    pub query: &'a [f32],
}

/// A candidate in the order of a search.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Match {
    /// Index of the candidate.
    pub candidate: usize,
    pub score: f32,
    pub line_idx: u32,
}

/// Ranks at most `limit` candidates, by words alone without `meaning`, and an item without vectors
/// always by words alone. Of overlapping chunks only the best stays, and equals keep their order.
/// The distribution covers every candidate.
pub fn rank(
    candidates: &[Candidate],
    mut meaning: Option<Meaning>,
    limit: usize,
) -> io::Result<(Vec<Match>, Vec<DistributionStream>)> {
    let mut similar = vec![None; candidates.len()];
    let mut lines = vec![None; candidates.len()];
    let mut query = Vec::new();
    if let Some(Meaning {
        vectors,
        query: raw,
    }) = &meaning
    {
        if raw.len() != vectors.dim() {
            let reason = "the query and the vectors have different lengths";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, reason));
        }
        query = normalized(raw);
        let asked = candidates.iter().map(|one| (one.item, one.chunk_idx));
        similar = vectors.chunks(&query, asked);
        for (similar, one) in similar.iter_mut().zip(candidates) {
            *similar = similar.filter(|_| one.embedded);
        }
    }
    let lowest = similar.iter().flatten().copied().reduce(f32::min);
    let floor = lowest.map_or(0.0, |lowest| MEANING * lowest);
    let streams = distribution_grid(
        (candidates.iter().zip(&similar)).map(|(one, similar)| {
            // No match, which counts for no more than the least alike.
            let unlike = similar.is_none() && one.lexical <= 0.0;
            (one, if unlike { floor } else { score(one, *similar) })
        }),
        floor,
    );
    let shortlist = shortlist(candidates, &similar);
    if let Some(Meaning { vectors, .. }) = &mut meaning {
        for &at in &shortlist {
            let one = &candidates[at];
            let Some(chunk) = similar[at] else { continue };
            let found = vectors.best_line(&query, one.item, one.first_line..=one.last_line)?;
            if let Some((line, near)) = found {
                lines[at] = Some(line);
                similar[at] = Some(chunk.max(near));
            }
        }
    }
    let ranked = shortlist.into_iter().map(|at| {
        let one = &candidates[at];
        let bonus = if one.near_song { NEAR_SONG } else { 0.0 };
        Match {
            candidate: at,
            score: score(one, similar[at]) + bonus,
            line_idx: one.lexical_line.or(lines[at]).unwrap_or(one.first_line),
        }
    });
    Ok((best(candidates, ranked.collect(), limit), streams))
}

fn score(one: &Candidate, similar: Option<f32>) -> f32 {
    similar.map_or(one.lexical, |similar| {
        MEANING * similar + WORDS * one.lexical
    })
}

/// The candidates closest in meaning and those that hold the most words, in their order. A chunk
/// that holds the words can be far from the query in meaning.
fn shortlist(candidates: &[Candidate], similar: &[Option<f32>]) -> BTreeSet<usize> {
    let top = |score: &dyn Fn(usize) -> Option<f32>, most: usize| {
        let mut scored: Vec<_> = (0..candidates.len())
            .filter_map(|at| Some((at, score(at)?)))
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        scored.into_iter().take(most).map(|(at, _)| at)
    };
    let words = |at: usize| Some(candidates[at].lexical).filter(|lexical| *lexical > 0.0);
    // Without vectors no line is read, so every chunk with the words can take part.
    let most = if similar.iter().any(Option::is_some) {
        SHORTLIST
    } else {
        usize::MAX
    };
    (top(&|at| similar[at], most))
        .chain(top(&words, most))
        .collect()
}

/// The best of `ranked`, without a chunk that shares lines with a better one.
fn best(candidates: &[Candidate], mut ranked: Vec<Match>, limit: usize) -> Vec<Match> {
    ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Match> = Vec::new();
    for one in ranked {
        if kept.len() == limit {
            break;
        }
        let of = &candidates[one.candidate];
        let shares = |other: &Match| {
            let other = &candidates[other.candidate];
            other.item == of.item
                && other.first_line <= of.last_line
                && other.last_line >= of.first_line
        };
        if !kept.iter().any(shares) {
            kept.push(one);
        }
    }
    kept
}

/// The broadcasts with the best chunks, best first. `scored` holds every chunk of each broadcast,
/// and one that scores `floor` or less does not match.
pub fn distribution_grid<'a>(
    scored: impl IntoIterator<Item = (&'a Candidate, f32)>,
    floor: f32,
) -> Vec<DistributionStream> {
    let mut streams: BTreeMap<ItemId, Vec<f32>> = BTreeMap::new();
    for (one, score) in scored {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "minutes of a broadcast"
        )]
        let cell = (one.start_s / CELL) as usize;
        let cells = streams.entry(one.item).or_default();
        if cells.len() <= cell {
            cells.resize(cell + 1, floor);
        }
        cells[cell] = cells[cell].max(score);
    }
    let mut streams: Vec<_> = (streams.into_iter())
        .map(|(item, cells)| {
            let peak = cells.iter().copied().fold(floor, f32::max);
            (item, peak, cells)
        })
        .filter(|(_, peak, _)| *peak > floor)
        .collect();
    streams.sort_by(|a, b| b.1.total_cmp(&a.1));
    streams.truncate(STREAMS);
    let range = streams.first().map_or(1.0, |(_, peak, _)| peak - floor);
    (streams.into_iter())
        .map(|(item, peak, cells)| DistributionStream {
            item,
            peak,
            cells: (cells.into_iter().enumerate())
                .map(|(at, score)| DistributionCell {
                    start_s: at as f64 * CELL,
                    intensity: (score - floor) / range,
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::archive::{Channel, Item};
    use crate::memory::vectors::{ItemVectors, RowVector, VectorStore};

    /// A random direction, the same for the same seed. Two of them are about 0.7 alike at most.
    pub(crate) fn embedding(seed: u64) -> Vec<f32> {
        (0..67_u64)
            .map(|at| {
                let hash = crate::fnv1a(&[seed.to_le_bytes(), at.to_le_bytes()].concat());
                ((hash >> 40) as f32 / (1_u64 << 24) as f32) - 0.5
            })
            .collect()
    }

    fn candidate(item: ItemId, chunk_idx: u32) -> Candidate {
        Candidate {
            item,
            chunk_idx,
            start_s: f64::from(chunk_idx) * 40.0,
            end_s: f64::from(chunk_idx) * 40.0 + 45.0,
            first_line: chunk_idx * 10,
            last_line: chunk_idx * 10 + 9,
            lexical: 0.0,
            lexical_line: None,
            near_song: false,
            embedded: true,
        }
    }

    fn ids<const N: usize>() -> [ItemId; N] {
        let mut ids = [(); N].map(|()| Item::new("Video", None).id());
        ids.sort_unstable();
        ids
    }

    fn found(candidates: &[Candidate], matches: &[Match]) -> Vec<(ItemId, u32, u32)> {
        (matches.iter())
            .map(|one| {
                let of = &candidates[one.candidate];
                (of.item, of.chunk_idx, one.line_idx)
            })
            .collect()
    }

    #[test]
    fn meaning_finds_the_chunk_and_its_line_among_hundreds() {
        let dir = tempfile::tempdir().unwrap();
        let store = VectorStore::new(dir.path());
        let channel = Channel::new("Creator", vec![]).id();
        let [first, second, bare] = ids();
        let of = |item, seed: u64| ItemVectors {
            item,
            chunks: (0..200)
                .map(|n| RowVector::new(n, &embedding(seed + u64::from(n))))
                .collect(),
            lines: (0..2000)
                .map(|n| RowVector::new(n, &embedding(seed + 1000 + u64::from(n))))
                .collect(),
        };
        let items = [of(first, 0), of(second, 10_000)];
        store.save(channel, "m", &items, &BTreeSet::new()).unwrap();
        let mut vectors = store.open(channel).unwrap().unwrap();
        let mut candidates: Vec<_> = ([first, second, bare].into_iter())
            .flat_map(|item| (0..200).map(move |chunk| candidate(item, chunk)))
            .collect();

        let chunk = embedding(10_042);
        let line = embedding(10_000 + 1000 + 425);
        let query: Vec<f32> = chunk.iter().zip(&line).map(|(a, b)| a * 2.0 + b).collect();
        let mut search = |candidates: &[Candidate], query: &[f32], limit| {
            let vectors = &mut vectors;
            rank(candidates, Some(Meaning { vectors, query }), limit).unwrap()
        };
        let (matches, streams) = search(&candidates, &query, 5);
        assert_eq!(found(&candidates, &matches[..1]), [(second, 42, 425)]);
        assert_eq!(matches.len(), 5);
        assert!(!found(&candidates, &matches).iter().any(|one| one.0 == bare));
        assert_eq!(streams[0].item, second);
        assert!((streams[0].cells[42 * 40 / 300].intensity - 1.0).abs() < 1e-6);

        // The words find a chunk that means the opposite, and one without vectors.
        let far: Vec<f32> = embedding(7).iter().map(|value| -value).collect();
        let worded = [(first, 7, 73), (bare, 1, 10)];
        let (matches, _) = search(&candidates, &far, 600);
        let before = found(&candidates, &matches);
        assert!(!worded.iter().any(|one| before.contains(one)));
        candidates[7].lexical = 1.0;
        candidates[7].lexical_line = Some(73);
        candidates[401].lexical = 1.0;
        let (matches, _) = search(&candidates, &far, 600);
        let after = found(&candidates, &matches);
        assert!(worded.iter().all(|one| after.contains(one)));

        // The vectors of an item that changed since are not its own.
        for one in &mut candidates {
            one.embedded = one.item != second;
        }
        let (matches, _) = search(&candidates, &query, 5);
        assert!(
            !found(&candidates, &matches)
                .iter()
                .any(|one| one.0 == second)
        );

        let short = Meaning {
            vectors: &mut vectors,
            query: &[1.0],
        };
        assert!(rank(&candidates, Some(short), 5).is_err());
    }

    #[test]
    fn a_broadcast_without_vectors_stays_cold_when_the_query_is_unlike_all_talk() {
        let dir = tempfile::tempdir().unwrap();
        let store = VectorStore::new(dir.path());
        let channel = Channel::new("Creator", vec![]).id();
        let [near, far, bare] = ids();
        let of = |item, vector: [f32; 2]| ItemVectors {
            item,
            chunks: vec![RowVector::new(0, &vector)],
            lines: vec![RowVector::new(0, &vector)],
        };
        let items = [of(near, [-0.2, 1.0]), of(far, [-1.0, 0.0])];
        store.save(channel, "m", &items, &BTreeSet::new()).unwrap();
        let mut vectors = store.open(channel).unwrap().unwrap();
        let mut candidates = [near, far, bare].map(|item| candidate(item, 0));
        let mut warm = |candidates: &[Candidate]| {
            let meaning = Meaning {
                vectors: &mut vectors,
                query: &[1.0, 0.0],
            };
            let (_, streams) = rank(candidates, Some(meaning), 5).unwrap();
            (streams.iter().map(|stream| stream.item)).collect::<Vec<_>>()
        };
        assert_eq!(warm(&candidates), [near]);
        candidates[2].lexical = 1.0;
        assert_eq!(warm(&candidates), [bare, near]);
    }

    #[test]
    fn words_alone_rank_and_talk_next_to_the_song_rises() {
        let [item] = ids();
        let mut candidates: Vec<_> = (0..4).map(|chunk| candidate(item, chunk)).collect();
        candidates[0].lexical = 0.5;
        candidates[1].lexical = 0.5;
        candidates[1].near_song = true;
        candidates[2].lexical = 0.9;
        candidates[3].near_song = true;
        let order = |candidates: &[Candidate], limit| {
            let (matches, _) = rank(candidates, None, limit).unwrap();
            (found(candidates, &matches).iter())
                .map(|one| one.1)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&candidates, 9), [2, 1, 0]);
        assert_eq!(order(&candidates, 2), [2, 1]);
        // Chunk 1 now repeats the last line of chunk 0, so only the better one stays.
        candidates[1].first_line = 9;
        assert_eq!(order(&candidates, 9), [2, 1]);
    }

    #[test]
    fn a_distribution_names_the_fifteen_best_streams_in_five_minute_cells() {
        let items: [ItemId; 20] = ids();
        let mut candidates = Vec::new();
        for (n, item) in (0_u8..).zip(items) {
            for chunk in 0..20 {
                candidates.push(Candidate {
                    // The peak of each is in its second cell, and the first item has none.
                    lexical: if chunk == 8 { f32::from(n) / 20.0 } else { 0.0 },
                    ..candidate(item, chunk)
                });
            }
        }
        let (_, streams) = rank(&candidates, None, 0).unwrap();
        let order: Vec<_> = streams.iter().map(|stream| stream.item).collect();
        let best: Vec<_> = items[5..].iter().rev().copied().collect();
        assert_eq!(order, best);
        assert!((streams[0].peak - 0.95).abs() < 1e-6);
        let cells = |stream: &DistributionStream| {
            (stream.cells.iter())
                .map(|cell| (cell.start_s, cell.intensity))
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(&streams[0]), [(0.0, 0.0), (300.0, 1.0), (600.0, 0.0)]);
        let least = streams.last().unwrap().cells[1].intensity;
        assert!((least - 5.0 / 19.0).abs() < 1e-6);
        let (_, streams) = rank(&candidates[..20], None, 0).unwrap();
        assert!(streams.is_empty());
    }
}
