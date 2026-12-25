//! Splits an item's rows into talk and lyrics, and the talk into overlapping chunks.

use super::{MemoryChunk, MemoryLine, RawLine, SongSpan};

/// Talk up to this long after a song ends is about it.
const AFTER_SONG: f64 = 90.0;
/// Talk up to this long before a song starts leads to it.
const BEFORE_SONG: f64 = 60.0;
/// A chunk ends at the best pause between these lengths. Only a single longer line exceeds them.
const SHORTEST: f64 = 30.0;
const LONGEST: f64 = 45.0;
/// The next chunk repeats at most this much of the one before.
const OVERLAP: f64 = 8.0;
/// A longer silence separates chunks.
const SILENCE: f64 = 15.0;
/// How much of a pause the end of a sentence is worth, in seconds.
const SENTENCE: f64 = 1.0;

/// An item's lines in time order, with the chunks of its talk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Talk {
    pub lines: Vec<MemoryLine>,
    pub chunks: Vec<MemoryChunk>,
}

impl Talk {
    /// Blank rows are left out.
    pub fn new(mut rows: Vec<RawLine>, songs: &[SongSpan]) -> Self {
        rows.retain(|row| !row.text.trim().is_empty());
        rows.sort_by(|a, b| {
            (a.start_s.total_cmp(&b.start_s)).then_with(|| a.end_s.total_cmp(&b.end_s))
        });
        let mut lines: Vec<_> = rows.into_iter().map(|row| line(row, songs)).collect();
        let mut chunks = Vec::new();
        let mut start = 0;
        while start < lines.len() {
            if lines[start].is_lyric {
                start += 1;
                continue;
            }
            let mut end = start + 1;
            while end < lines.len()
                && !lines[end].is_lyric
                && !separated(&lines[end - 1], &lines[end], songs)
            {
                end += 1;
            }
            split(&lines, start..end, &mut chunks);
            start = end;
        }
        for (idx, chunk) in (0..).zip(&chunks) {
            for line in &mut lines[chunk.first_line as usize..=chunk.last_line as usize] {
                line.chunk_idx.get_or_insert(idx);
            }
        }
        Self { lines, chunks }
    }
}

fn line(row: RawLine, songs: &[SongSpan]) -> MemoryLine {
    let is_lyric = (songs.iter()).any(|song| row.start_s < song.end_s && row.end_s > song.start_s);
    let near =
        |found: Option<&SongSpan>| (found.filter(|_| !is_lyric)).map(|song| song.song_key.clone());
    let ended = songs
        .iter()
        .filter(|song| (0.0..=AFTER_SONG).contains(&(row.start_s - song.end_s)))
        .max_by(|a, b| a.end_s.total_cmp(&b.end_s));
    let next = songs
        .iter()
        .filter(|song| (0.0..=BEFORE_SONG).contains(&(song.start_s - row.start_s)))
        .min_by(|a, b| a.start_s.total_cmp(&b.start_s));
    MemoryLine {
        start_s: row.start_s,
        end_s: row.end_s,
        is_lyric,
        chunk_idx: None,
        after_song: near(ended),
        before_song: near(next),
        text: row.text.trim().to_owned(),
        text_ko: row.text_ko,
    }
}

/// Whether silence or a song without rows lies between two lines.
fn separated(a: &MemoryLine, b: &MemoryLine, songs: &[SongSpan]) -> bool {
    b.start_s - a.end_s > SILENCE
        || (songs.iter()).any(|song| song.start_s >= a.start_s && song.start_s < b.start_s)
}

/// Splits one run of talk lines.
fn split(lines: &[MemoryLine], run: std::ops::Range<usize>, chunks: &mut Vec<MemoryChunk>) {
    let length = |from: usize, to: usize| lines[to].end_s - lines[from].start_s;
    let mut first = run.start;
    loop {
        let mut last = first;
        while last + 1 < run.end && length(first, last + 1) <= LONGEST {
            last += 1;
        }
        if last + 1 < run.end {
            let pause = |at: usize| {
                let sentence = lines[at].text.ends_with(['。', '！', '？', '.', '!', '?']);
                let gap = lines[at + 1].start_s - lines[at].end_s;
                gap + if sentence { SENTENCE } else { 0.0 }
            };
            last = (first..=last)
                .filter(|&at| length(first, at) >= SHORTEST)
                .max_by(|&a, &b| pause(a).total_cmp(&pause(b)))
                .unwrap_or(last);
        }
        chunks.push(chunk(lines, first, last));
        if last + 1 == run.end {
            return;
        }
        let mut next = last + 1;
        while next > first + 1 && lines[last].end_s - lines[next - 1].start_s <= OVERLAP {
            next -= 1;
        }
        first = next;
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a broadcast has far fewer than 2^32 lines"
)]
fn chunk(lines: &[MemoryLine], first: usize, last: usize) -> MemoryChunk {
    let held = &lines[first..=last];
    let texts: Vec<&str> = held.iter().map(|line| line.text.as_str()).collect();
    MemoryChunk {
        start_s: lines[first].start_s,
        end_s: held.iter().map(|line| line.end_s).fold(0.0, f64::max),
        first_line: first as u32,
        last_line: last as u32,
        text: texts.join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(start_s: f64, end_s: f64, text: &str) -> RawLine {
        RawLine {
            start_s,
            end_s,
            text: text.into(),
            text_ko: None,
        }
    }

    fn song(song_key: &str, start_s: f64, end_s: f64) -> SongSpan {
        SongSpan {
            song_key: song_key.into(),
            start_s,
            end_s,
        }
    }

    #[test]
    fn long_talk_splits_into_overlapping_chunks_that_hold_every_line() {
        let rows = (0..60)
            .map(|n| f64::from(n) * 5.0)
            .map(|at| row(at, at + 4.5, "話"));
        let talk = Talk::new(rows.collect(), &[]);
        assert!(talk.lines.iter().all(|line| line.chunk_idx.is_some()));
        assert_eq!(talk.chunks[0].first_line, 0);
        assert_eq!(talk.chunks.last().unwrap().last_line, 59);
        for pair in talk.chunks.windows(2) {
            let length = pair[0].end_s - pair[0].start_s;
            assert!((30.0..=45.0).contains(&length), "{length}");
            let shared = pair[0].end_s - pair[1].start_s;
            assert!(shared > 0.0 && shared <= 8.0, "{shared}");
        }
    }

    #[test]
    fn a_chunk_ends_at_the_longest_pause_or_a_sentence_end() {
        let ends_after = |rows: Vec<RawLine>| Talk::new(rows, &[]).chunks[0].last_line;
        let steady = |n: u32| (f64::from(n) * 5.0, f64::from(n) * 5.0 + 5.0);
        let sentence = (0..20)
            .map(|n| {
                let (start, end) = steady(n);
                row(
                    start,
                    end,
                    if n == 6 {
                        "おしまい。"
                    } else {
                        "それで"
                    },
                )
            })
            .collect();
        assert_eq!(ends_after(sentence), 6);
        let pause = (0..20)
            .map(|n| {
                let (start, end) = steady(n);
                let late = if n > 7 { 3.0 } else { 0.0 };
                row(start + late, end + late, "それで")
            })
            .collect();
        assert_eq!(ends_after(pause), 7);
    }

    #[test]
    fn silence_and_a_song_without_rows_separate_chunks() {
        let rows = || vec![row(0.0, 5.0, "前"), row(10.0, 15.0, "後")];
        assert_eq!(Talk::new(rows(), &[]).chunks.len(), 1);
        let sung = [song("a", 6.0, 9.0)];
        assert_eq!(Talk::new(rows(), &sung).chunks.len(), 2);
        let silent = vec![row(0.0, 5.0, "前"), row(21.0, 25.0, "後")];
        assert_eq!(Talk::new(silent, &[]).chunks.len(), 2);
    }

    #[test]
    fn lyrics_stay_out_of_chunks_and_talk_names_the_songs_around_it() {
        let songs = [song("first", 100.0, 200.0), song("second", 300.0, 400.0)];
        let rows = vec![
            row(500.0, 505.0, "遠い話"),
            row(39.0, 42.0, "まだ先"),
            row(40.0, 44.0, "次の曲"),
            row(95.0, 101.0, "歌い出し"),
            row(150.0, 155.0, "歌詞"),
            row(200.0, 204.0, "ありがとう"),
            row(250.0, 254.0, "あいだ"),
            row(291.0, 294.0, "準備"),
            row(490.0, 494.0, "感想"),
            row(600.0, 601.0, "  "),
        ];
        let talk = Talk::new(rows, &songs);
        let near: Vec<_> = (talk.lines.iter())
            .map(|line| {
                let songs = (line.after_song.as_deref(), line.before_song.as_deref());
                (line.text.as_str(), line.is_lyric, songs)
            })
            .collect();
        assert_eq!(
            near,
            [
                ("まだ先", false, (None, None)),
                ("次の曲", false, (None, Some("first"))),
                ("歌い出し", true, (None, None)),
                ("歌詞", true, (None, None)),
                ("ありがとう", false, (Some("first"), None)),
                ("あいだ", false, (Some("first"), Some("second"))),
                ("準備", false, (None, Some("second"))),
                ("感想", false, (Some("second"), None)),
                ("遠い話", false, (None, None)),
            ]
        );
        assert!((talk.lines.iter()).all(|line| line.is_lyric == line.chunk_idx.is_none()));
        assert!(!talk.chunks.iter().any(|chunk| chunk.text.contains("歌")));
    }

    #[test]
    fn one_very_long_line_is_a_chunk_of_its_own() {
        let rows = vec![row(0.0, 80.0, "長い"), row(80.0, 85.0, "次")];
        let talk = Talk::new(rows, &[]);
        let spans: Vec<_> = (talk.chunks.iter())
            .map(|chunk| (chunk.first_line, chunk.last_line))
            .collect();
        assert_eq!(spans, [(0, 0), (1, 1)]);
    }
}
