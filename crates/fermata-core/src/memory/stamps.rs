//! Topics and songs that chapters and comments give a time, without a model.

use serde::{Deserialize, Serialize};

use super::{MemoryLine, MemoryMoment, MomentKind, SongSpan};
use crate::archive::music::{SourceKind, Stamp};
use crate::library::fold;
use crate::music::{Entry, interpretations, parse, text_key};

/// A stamp this close to a song's start names the song.
const AT_SONG: f64 = 15.0;
/// Stamps closer than this are one.
const SAME_STAMP: f64 = 20.0;
/// The line that a stamp quotes starts within this long of it.
const NEAR_LINE: f64 = 30.0;
/// A source with fewer entries is no list.
const FEWEST_ENTRIES: usize = 2;
const SHORTEST_LABEL: usize = 3;
/// The longest a song counts as sung when nothing tells where it ends.
const LONGEST_SONG: f64 = 240.0;

/// Labels that say nothing about what happens at their time.
const BOILERPLATE: [&str; 23] = [
    "配信開始",
    "streamstart",
    "start",
    "枠start",
    "op",
    "ed",
    "opening",
    "ending",
    "イントロ",
    "アウトロ",
    "待機",
    "声入り",
    "mc",
    "挨拶",
    "雑談開始",
    "終了",
    "おわり",
    "おつかれ",
    "방송시작",
    "시작",
    "종료",
    "오프닝",
    "엔딩",
];

/// Chapters or one comment, with times on the clock of the online video.
#[derive(Clone, Copy, Debug)]
pub struct StampSource<'a> {
    pub text: &'a str,
    /// Links to a time within `text`.
    pub stamps: &'a [Stamp],
    pub kind: SourceKind,
    pub pinned: bool,
    pub uploader: bool,
}

/// A song of an item whose setlist the Archive does not hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteSong {
    pub key: String,
    pub title: String,
    pub artist: Option<String>,
    pub start_s: f64,
    pub end_s: f64,
}

/// Where a song that starts at `start_s` ends: with the singing that was heard up to `sung_s`, else
/// after [`LONGEST_SONG`], and before what starts at `next_s`.
pub fn song_end(start_s: f64, sung_s: Option<f64>, next_s: f64) -> f64 {
    sung_s.unwrap_or(start_s + LONGEST_SONG).min(next_s)
}

/// The topics of the best source, in time order. Songs, and labels such as the start of the
/// broadcast, are none. `place` puts a source's seconds on the clock of `lines` and `songs`, or
/// drops those that have no place there.
pub fn extract_fan_stamps(
    sources: &[StampSource<'_>],
    lines: &[MemoryLine],
    songs: &[SongSpan],
    place: impl Fn(f64) -> Option<f64>,
) -> Vec<MemoryMoment> {
    let topics = best(sources, |source| {
        let mut topics: Vec<(f64, String)> = (timed(source))
            .filter_map(|(start_s, entry, marked)| Some((place(start_s)?, entry, marked)))
            .filter(|(start_s, _, _)| {
                !(songs.iter()).any(|song| (song.start_s - start_s).abs() <= AT_SONG)
            })
            // An untitled line of a singing broadcast is a song that the setlist missed.
            .filter(|(_, entry, marked)| entry.talk.is_some() || !(*marked || !songs.is_empty()))
            .filter(|(_, entry, _)| tells(&entry.body))
            .map(|(start_s, entry, _)| (start_s, entry.body))
            .collect();
        topics.sort_by(|a, b| a.0.total_cmp(&b.0));
        topics.dedup_by(|next, kept| next.0 - kept.0 <= SAME_STAMP);
        topics
    });
    (topics.into_iter())
        .map(|(t_s, label)| {
            let away = |line: &MemoryLine| (line.start_s - t_s).abs();
            let line = (lines.iter())
                .filter(|line| !line.is_lyric && away(line) <= NEAR_LINE)
                .min_by(|a, b| away(a).total_cmp(&away(b)));
            MemoryMoment {
                kind: MomentKind::FanStamp,
                t_s,
                quote: line.map_or_else(|| label.clone(), |line| line.text.clone()),
                quote_ko: line.and_then(|line| line.text_ko.clone()),
                song_key: line.and_then(|line| line.after_song.clone()),
                label,
            }
        })
        .collect()
}

/// The songs of the best source, in time order. A comment's line counts when it is written like a
/// song. Once one chapter is, every chapter that is no talk counts.
pub fn extract_remote_songs(
    sources: &[StampSource<'_>],
    duration_s: Option<f64>,
) -> Vec<RemoteSong> {
    let mut songs = best(sources, |source| {
        let untold: Vec<_> = (timed(source))
            .filter(|(_, entry, _)| entry.talk.is_none())
            .collect();
        let sings =
            source.kind == SourceKind::Chapters && untold.iter().any(|(_, _, marked)| *marked);
        (untold.into_iter())
            .filter(|(_, _, marked)| *marked || sings)
            .filter_map(|(start_s, entry, _)| song(start_s, &entry.body))
            .collect()
    });
    songs.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    let starts: Vec<f64> = songs.iter().map(|song| song.start_s).collect();
    let length = duration_s.unwrap_or(f64::INFINITY);
    for song in &mut songs {
        let next = starts.iter().copied().find(|at| *at > song.start_s);
        song.end_s = song_end(song.start_s, None, next.unwrap_or(length).min(length));
    }
    songs.retain(|song| song.start_s < length);
    songs
}

/// What `read` finds in the source to trust most: chapters, then a comment that is pinned or the
/// uploader's own, then the longest.
fn best<T>(sources: &[StampSource], read: impl Fn(&StampSource) -> Vec<T>) -> Vec<T> {
    (sources.iter().rev())
        .map(|source| (source, read(source)))
        .filter(|(_, found)| found.len() >= FEWEST_ENTRIES)
        .max_by_key(|(source, found)| {
            let chapters = source.kind == SourceKind::Chapters;
            (chapters, source.pinned || source.uploader, found.len())
        })
        .map(|(_, found)| found)
        .unwrap_or_default()
}

/// The entries of a source with a time, and whether each is written like a song.
fn timed<'a>(source: &StampSource<'a>) -> impl Iterator<Item = (f64, Entry, bool)> + use<'a> {
    let lines: Vec<&str> = source.text.split('\n').collect();
    let entries = parse(source.text, source.stamps, source.kind);
    entries.into_iter().filter_map(move |entry| {
        let start = entry.start?;
        // Parsing removes emoji from the body.
        let noted = [Some(entry.line), entry.body_line]
            .into_iter()
            .flatten()
            .any(|line| lines[line - 1].contains(['♪', '🎤', '🎵', '🎶']));
        let separated = entry.body.contains(['/', '／', '|', '｜'])
            || entry.body.contains(" - ")
            || entry.body.to_ascii_lowercase().contains(" by ");
        Some((f64::from(start), entry, noted || separated))
    })
}

/// Whether a label tells what happens at its time.
fn tells(label: &str) -> bool {
    let plain = |part: &str| {
        let mut part = fold(part);
        part.retain(|c| !c.is_whitespace());
        let part = part.trim_matches(|c: char| !c.is_alphabetic());
        part.is_empty() || BOILERPLATE.iter().any(|word| fold(word) == part)
    };
    label.chars().count() >= SHORTEST_LABEL && !label.split(['/', '／']).all(plain)
}

/// Ends where it starts, until the songs after it are known.
fn song(start_s: f64, body: &str) -> Option<RemoteSong> {
    let reading = interpretations(body.trim_matches(['♪', ' ']))
        .into_iter()
        .next()?;
    Some(RemoteSong {
        key: text_key(&reading.title, reading.artist.as_deref()),
        title: reading.title,
        artist: reading.artist,
        start_s,
        end_s: start_s,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(text: &str) -> StampSource<'_> {
        StampSource {
            text,
            stamps: &[],
            kind: SourceKind::Comment,
            pinned: false,
            uploader: false,
        }
    }

    fn chapters(text: &str) -> StampSource<'_> {
        StampSource {
            kind: SourceKind::Chapters,
            ..comment(text)
        }
    }

    fn line(start_s: f64, text: &str, after_song: Option<&str>) -> MemoryLine {
        MemoryLine {
            start_s,
            end_s: start_s + 5.0,
            is_lyric: false,
            after_song: after_song.map(str::to_owned),
            before_song: None,
            text: text.into(),
            text_ko: Some(format!("ko {text}")),
        }
    }

    fn sung(start_s: f64) -> SongSpan {
        SongSpan {
            song_key: "song".into(),
            start_s,
            end_s: start_s + 200.0,
        }
    }

    fn labels(sources: &[StampSource], songs: &[SongSpan]) -> Vec<(f64, String)> {
        (extract_fan_stamps(sources, &[], songs, Some).into_iter())
            .map(|one| (one.t_s, one.label))
            .collect()
    }

    fn own(rows: &[(f64, &str)]) -> Vec<(f64, String)> {
        (rows.iter())
            .map(|(at, label)| (*at, (*label).to_owned()))
            .collect()
    }

    #[test]
    fn chapters_come_before_comments_and_a_pinned_comment_before_a_longer_one() {
        let long = "1:00 猫を飼った話\n5:00 旅行の思い出\n9:00 新しいゲーム";
        let short = "2:00 引っ越しの話\n6:00 冷蔵庫が壊れた";
        let pinned = StampSource {
            pinned: true,
            ..comment(short)
        };
        let uploader = StampSource {
            uploader: true,
            ..comment(short)
        };
        let of = |sources: &[StampSource]| labels(sources, &[])[0].0;
        assert_eq!(of(&[comment(short), comment(long)]), 60.0);
        assert_eq!(of(&[comment(long), pinned]), 120.0);
        assert_eq!(of(&[uploader, comment(long)]), 120.0);
        let two = "3:00 部屋の模様替え\n7:00 苦手な食べ物";
        assert_eq!(of(&[comment(long), pinned, chapters(two)]), 180.0);
        // One entry is no list.
        let one = chapters("0:00 配信開始\n3:00 部屋の模様替え");
        assert_eq!(of(&[one, comment(long)]), 60.0);
        assert!(labels(&[one], &[]).is_empty());
    }

    #[test]
    fn songs_and_empty_labels_are_no_topics() {
        let text = "0:00 配信開始\n0:10 【OP】\n0:40 MC1\n1:00 猫を飼った話\n3:00 夜空 / 歌い手\n\
                    4:00 🎤 朝の歌\n5:00 Night by Singer\n6:00 雑談\n7:00 旅行の思い出\n\
                    8:00 엔딩!!\n9:00 stream start";
        let found = labels(&[comment(text)], &[]);
        assert_eq!(
            found,
            own(&[(60.0, "猫を飼った話"), (420.0, "旅行の思い出")])
        );
    }

    #[test]
    fn a_singing_broadcast_keeps_only_marked_talk_away_from_its_songs() {
        let text = "1:00 💬 猫を飼った話\n1:40 知らない歌\n3:20 💬 曲の話をする\n\
                    3:36 💬 旅行の思い出";
        let found = labels(&[comment(text)], &[sung(200.0)]);
        assert_eq!(
            found,
            own(&[(60.0, "💬 猫を飼った話"), (216.0, "💬 旅行の思い出")])
        );
    }

    #[test]
    fn stamps_within_20_seconds_are_one_and_unordered_lists_are_sorted() {
        let text = "5:00 旅行の思い出\n1:00 猫を飼った話\n1:20 猫の名前の話\n1:21 猫の写真の話";
        let found = labels(&[comment(text)], &[]);
        assert_eq!(
            found,
            own(&[
                (60.0, "猫を飼った話"),
                (81.0, "猫の写真の話"),
                (300.0, "旅行の思い出")
            ])
        );
    }

    #[test]
    fn a_topic_quotes_the_nearest_talk_or_itself() {
        let mut lyric = line(60.0, "歌詞", None);
        lyric.is_lyric = true;
        let lines = [
            line(35.0, "その前", None),
            lyric,
            line(70.0, "猫がね", Some("song")),
            line(331.0, "遠い", None),
        ];
        let text = "1:00 猫を飼った話\n5:00 旅行の思い出";
        let found = extract_fan_stamps(&[comment(text)], &lines, &[], Some);
        assert_eq!(
            found,
            [
                MemoryMoment {
                    kind: MomentKind::FanStamp,
                    t_s: 60.0,
                    label: "猫を飼った話".into(),
                    quote: "猫がね".into(),
                    quote_ko: Some("ko 猫がね".into()),
                    song_key: Some("song".into()),
                },
                MemoryMoment {
                    kind: MomentKind::FanStamp,
                    t_s: 300.0,
                    label: "旅行の思い出".into(),
                    quote: "旅行の思い出".into(),
                    quote_ko: None,
                    song_key: None,
                },
            ]
        );
    }

    #[test]
    fn stamps_are_placed_before_they_meet_lines_and_songs() {
        let text = "0:30 切れた話\n1:00 💬 猫を飼った話\n2:00 💬 曲の話\n5:00 💬 旅行の思い出";
        let place = |at: f64| (at >= 60.0).then_some(at + 100.0);
        let lines = [line(165.0, "猫がね", None)];
        let found = extract_fan_stamps(&[comment(text)], &lines, &[sung(220.0)], place);
        let found: Vec<_> = (found.iter()).map(|one| (one.t_s, &*one.quote)).collect();
        assert_eq!(found, [(160.0, "猫がね"), (400.0, "💬 旅行の思い出")]);
    }

    fn songs(source: StampSource, duration_s: Option<f64>) -> Vec<(String, String, f64, f64)> {
        (extract_remote_songs(&[source], duration_s).into_iter())
            .map(|one| {
                let artist = one.artist.unwrap_or_default();
                (one.title, artist, one.start_s, one.end_s)
            })
            .collect()
    }

    #[test]
    fn songs_end_at_the_next_one_after_four_minutes_or_with_the_video() {
        let text = "0:00 配信開始\n1:00 夜空 / 歌い手\n3:00 Morning - Singer\n\
                    20:00 01. Night by Someone\n21:00 雑談\n40:00 ♪ 朝の歌";
        let of = |title: &str, artist: &str, start_s, end_s| {
            (title.to_owned(), artist.to_owned(), start_s, end_s)
        };
        assert_eq!(
            songs(comment(text), Some(2430.0)),
            [
                of("夜空", "歌い手", 60.0, 180.0),
                of("Morning", "Singer", 180.0, 420.0),
                of("Night", "Someone", 1200.0, 1440.0),
                of("朝の歌", "", 2400.0, 2430.0),
            ]
        );
        // Times past the end belong to another video.
        assert_eq!(songs(comment(text), Some(1200.0)).len(), 2);
        assert_eq!(songs(comment(text), None)[3].3, 2640.0);
        let found = extract_remote_songs(&[comment(text)], None);
        assert_eq!(found[1].key, "text:morning\u{1f}singer");
        // The key of a setlist's song.
        assert_eq!(found[3].key, text_key("朝の歌", None));
    }

    #[test]
    fn plain_titles_are_songs_only_in_chapters_with_a_song() {
        let text = "0:00 オープニング\n1:00 夜空 / 歌い手\n6:00 朝の歌\n12:00 エンディング";
        assert_eq!(songs(chapters(text), None).len(), 2);
        // Chapters of talk name topics.
        let talk = "0:00 オープニング\n1:00 猫を飼った話\n6:00 旅行の思い出";
        assert!(songs(chapters(talk), None).is_empty());
        assert!(songs(comment(text), None).is_empty());
        // One song is no setlist.
        assert!(songs(comment("1:00 夜空 / 歌い手\n6:00 猫の話"), None).is_empty());
    }
}
