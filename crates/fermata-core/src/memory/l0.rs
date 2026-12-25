//! The moments and words of a broadcast that fixed rules find, without a model.

use std::collections::BTreeMap;

use super::{MemoryLine, MemoryMoment, MomentKind, SongSpan, StreamDigestInput, TermCount};
use crate::library::fold;

/// Words of an announcement and how sure they make it.
const ANNOUNCING: [(&str, u32); 10] = [
    ("告知", 3),
    ("お知らせ", 3),
    ("解禁", 3),
    ("発表", 2),
    ("決定", 2),
    ("開催", 2),
    ("発売", 2),
    ("リリース", 2),
    ("予約", 1),
    ("チケット", 1),
];
/// Announcements closer than this are one.
const SAME_ANNOUNCEMENT: f64 = 600.0;
const WINDOW: f64 = 25.0;
/// Chat applauds for this long after a song.
const APPLAUSE: f64 = 25.0;
/// Peaks closer than this are one.
const SAME_REACTION: f64 = 60.0;
/// Fewer messages in a window are no peak, however quiet the rest is.
const FEWEST_MESSAGES: u32 = 3;
/// Moments kept of each third of a broadcast.
const ANNOUNCEMENTS: usize = 4;
const REACTIONS: usize = 3;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamDigest {
    /// In time order.
    pub moments: Vec<MemoryMoment>,
    /// The most frequent first.
    pub terms: Vec<TermCount>,
}

/// A moment with how much it deserves a place in the digest.
#[derive(Clone, Debug)]
struct Ranked {
    moment: MemoryMoment,
    strength: u32,
}

pub fn digest(input: &StreamDigestInput) -> StreamDigest {
    let ends = (input.lines.iter().map(|line| line.end_s))
        .chain(input.songs.iter().map(|song| song.end_s));
    let length = ends.fold(0.0, f64::max);
    let mut moments = input.known.to_vec();
    moments.extend(balanced(announcements(input.lines), length, ANNOUNCEMENTS));
    moments.extend(balanced(reactions(input), length, REACTIONS));
    moments.sort_by(|a, b| (a.t_s.total_cmp(&b.t_s)).then_with(|| a.kind.cmp(&b.kind)));
    StreamDigest {
        moments,
        terms: extract_terms(input.lines),
    }
}

fn talk(lines: &[MemoryLine]) -> impl DoubleEndedIterator<Item = &MemoryLine> {
    lines.iter().filter(|line| !line.is_lyric)
}

fn quoting(kind: MomentKind, line: &MemoryLine, label: String) -> MemoryMoment {
    MemoryMoment {
        kind,
        t_s: line.start_s,
        label,
        quote: line.text.clone(),
        quote_ko: line.text_ko.clone(),
        song_key: line.after_song.clone(),
    }
}

fn announcements(lines: &[MemoryLine]) -> Vec<Ranked> {
    let patterns = ANNOUNCING.map(|(word, strength)| (word, fold(word), strength));
    let found = talk(lines).filter_map(|line| {
        let text = fold(&line.text);
        let said = || {
            (patterns.iter())
                .filter(|(_, folded, _)| text.contains(folded))
                .map(|(word, _, strength)| (*word, *strength))
        };
        // `max_by_key` takes the last of equals, and the first pattern should win.
        let (label, _) = said().rev().max_by_key(|(_, strength)| *strength)?;
        // A date makes the line the one worth reading.
        let dated = text.contains(|c: char| c.is_numeric());
        Some(Ranked {
            moment: quoting(MomentKind::Announcement, line, label.to_owned()),
            strength: said().map(|(_, strength)| strength).sum::<u32>() + u32::from(dated),
        })
    });
    strongest(found.collect(), SAME_ANNOUNCEMENT)
}

/// Chat bursts over talk, each quoting the line that led to it.
fn reactions(input: &StreamDigestInput) -> Vec<Ranked> {
    let mut messages: BTreeMap<u64, u32> = BTreeMap::new();
    for chat in input.chat.iter().filter(|chat| chat.t_s >= 0.0) {
        *messages.entry(window(chat.t_s)).or_default() += chat.messages;
    }
    // Every window that talk reaches counts, with or without chat.
    let mut spoken: BTreeMap<u64, u32> = BTreeMap::new();
    for line in talk(input.lines) {
        for at in window(line.start_s)..=window(line.end_s.max(line.start_s)) {
            if !sung_or_applauded(at, input.songs) {
                spoken.insert(at, messages.get(&at).copied().unwrap_or(0));
            }
        }
    }
    let mut counts: Vec<u32> = spoken.values().copied().collect();
    counts.sort_unstable();
    let Some(&usual) = counts.get((counts.len() * 9).div_ceil(10).saturating_sub(1)) else {
        return Vec::new();
    };
    let peaks = (spoken.into_iter())
        .filter(|(_, count)| *count > usual && *count >= FEWEST_MESSAGES)
        .filter_map(|(at, count)| {
            let end = (at + 1) as f64 * WINDOW;
            // Chat trails what it reacts to, so the line that opens the window is the cause.
            let start = at as f64 * WINDOW;
            let line = talk(input.lines)
                .rfind(|line| line.start_s <= start)
                .filter(|line| start - line.end_s <= WINDOW)
                .or_else(|| talk(input.lines).find(|line| (start..end).contains(&line.start_s)))?;
            Some(Ranked {
                moment: quoting(MomentKind::ReactionPeak, line, count.to_string()),
                strength: count,
            })
        });
    strongest(peaks.collect(), SAME_REACTION)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "seconds of a broadcast, and a time before its start belongs to the first window"
)]
fn window(seconds: f64) -> u64 {
    (seconds / WINDOW) as u64
}

fn sung_or_applauded(window: u64, songs: &[SongSpan]) -> bool {
    let start = window as f64 * WINDOW;
    (songs.iter()).any(|song| start < song.end_s + APPLAUSE && start + WINDOW > song.start_s)
}

/// Keeps a moment only when no stronger one is within `apart` seconds, the first of equals.
fn strongest(mut found: Vec<Ranked>, apart: f64) -> Vec<Ranked> {
    found.sort_by(|a, b| {
        (b.strength.cmp(&a.strength)).then_with(|| a.moment.t_s.total_cmp(&b.moment.t_s))
    });
    let mut kept: Vec<Ranked> = Vec::new();
    for one in found {
        let near = |other: &Ranked| (other.moment.t_s - one.moment.t_s).abs() <= apart;
        if !kept.iter().any(near) {
            kept.push(one);
        }
    }
    kept
}

/// The strongest moments, at most `most` of each third of `length`, so that a long broadcast is
/// not represented by its opening alone.
fn balanced(ranked: Vec<Ranked>, length: f64, most: usize) -> impl Iterator<Item = MemoryMoment> {
    let mut taken = [0; 3];
    ranked.into_iter().filter_map(move |one| {
        let third = match one.moment.t_s {
            t_s if t_s < length / 3.0 => 0,
            t_s if t_s < length * 2.0 / 3.0 => 1,
            _ => 2,
        };
        taken[third] += 1;
        (taken[third] <= most).then_some(one.moment)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Katakana,
    Kanji,
    Hangul,
}

impl Script {
    fn of(c: char) -> Option<Self> {
        match c {
            'ァ'..='ヺ' | 'ー' => Some(Self::Katakana),
            '㐀'..='䶿' | '一'..='鿿' | '々' => Some(Self::Kanji),
            '가'..='힣' => Some(Self::Hangul),
            _ => None,
        }
    }

    const fn shortest(self) -> usize {
        match self {
            Self::Katakana => 3,
            Self::Kanji | Self::Hangul => 2,
        }
    }
}

/// Words that say nothing about a broadcast.
const ORDINARY: &[&str] = &[
    "コメント",
    "チャンネル",
    "メンバー",
    "スタート",
    "オッケー",
    "今日",
    "明日",
    "昨日",
    "今回",
    "前回",
    "次回",
    "最近",
    "最初",
    "最後",
    "今度",
    "今年",
    "去年",
    "来年",
    "今月",
    "来月",
    "先週",
    "今週",
    "来週",
    "毎日",
    "自分",
    "本当",
    "時間",
    "一緒",
    "大丈夫",
    "全部",
    "全然",
    "一番",
    "一回",
    "一人",
    "二人",
    "皆様",
    "皆さん",
    "感じ",
    "普通",
    "絶対",
    "結構",
    "多分",
    "意味",
    "言葉",
    "場合",
    "必要",
    "気持",
    "友達",
    "人間",
    "配信",
    "動画",
    "先生",
    "그리고",
    "그래서",
    "그런데",
    "그러면",
    "하지만",
    "근데",
    "진짜",
    "정말",
    "오늘",
    "내일",
    "어제",
    "지금",
    "이제",
    "여러분",
    "우리",
    "저는",
    "나는",
    "제가",
    "내가",
    "이거",
    "그거",
    "저거",
    "이게",
    "그게",
    "이런",
    "그런",
    "저런",
    "있는",
    "없는",
    "하는",
    "있어",
    "없어",
    "해서",
    "하고",
    "너무",
    "그냥",
    "약간",
    "다시",
    "같이",
    "같은",
    "아니",
    "네네",
    "이렇게",
    "그렇게",
    "어떻게",
    "때문에",
    "방송",
];
/// Kanji that alone make up counts and dates.
const COUNTING: &str = "〇一二三四五六七八九十百千万億年月日時分秒回人個本枚曲円歳";
/// Common Korean particles, each before the shorter ones that end it.
const PARTICLES: [&str; 10] = [
    "에서는",
    "에서",
    "에게",
    "으로",
    "까지",
    "부터",
    "을",
    "를",
    "은",
    "는",
];

/// Katakana words of 3 letters, and kanji and Korean words of 2, or longer, that the talk holds.
pub fn extract_terms(lines: &[MemoryLine]) -> Vec<TermCount> {
    let mut found: BTreeMap<String, TermCount> = BTreeMap::new();
    for line in talk(lines) {
        for term in words(&line.text) {
            (found.entry(term))
                .and_modify(|term| term.count += 1)
                .or_insert_with_key(|term| TermCount {
                    term: term.clone(),
                    count: 1,
                    first_s: line.start_s,
                });
        }
    }
    let mut terms: Vec<_> = found.into_values().collect();
    terms.sort_by(|a, b| (b.count.cmp(&a.count)).then_with(|| a.first_s.total_cmp(&b.first_s)));
    terms
}

fn words(text: &str) -> Vec<String> {
    let text: Vec<char> = crate::library::lower(text).chars().collect();
    (text.chunk_by(|a, b| Script::of(*a) == Script::of(*b)))
        .filter_map(|run| {
            let script = Script::of(run[0])?;
            let run: String = run.iter().collect();
            let word = match script {
                Script::Hangul => without_particle(&run),
                Script::Katakana | Script::Kanji => &run,
            };
            let ordinary = ORDINARY.contains(&run.as_str())
                || ORDINARY.contains(&word)
                || word.chars().all(|c| COUNTING.contains(c) || c == 'ー');
            (word.chars().count() >= script.shortest() && !ordinary).then(|| word.to_owned())
        })
        .collect()
}

/// `word` without its particle, unless too little is left.
fn without_particle(word: &str) -> &str {
    (PARTICLES.iter())
        .find_map(|particle| word.strip_suffix(particle))
        .filter(|stem| stem.chars().count() >= Script::Hangul.shortest())
        .unwrap_or(word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::chunk::Talk;
    use crate::memory::{ChatCount, RawLine};

    fn talk_of(rows: &[(f64, &str)], songs: &[SongSpan]) -> Vec<MemoryLine> {
        let rows = (rows.iter()).map(|(start_s, text)| RawLine {
            start_s: *start_s,
            end_s: start_s + 4.0,
            text: (*text).into(),
            text_ko: None,
        });
        Talk::new(rows.collect(), songs).lines
    }

    fn song(start_s: f64, end_s: f64) -> SongSpan {
        SongSpan {
            song_key: "song".into(),
            start_s,
            end_s,
        }
    }

    fn moments(lines: &[MemoryLine], songs: &[SongSpan], chat: &[ChatCount]) -> Vec<MemoryMoment> {
        let input = StreamDigestInput {
            lines,
            songs,
            chat,
            known: &[],
        };
        digest(&input).moments
    }

    fn quotes(moments: &[MemoryMoment]) -> Vec<&str> {
        moments.iter().map(|one| one.quote.as_str()).collect()
    }

    #[test]
    fn an_announcement_repeated_within_ten_minutes_is_kept_once_at_its_strongest() {
        let songs = [song(900.0, 1000.0)];
        let lines = talk_of(
            &[
                (10.0, "チケットの話をします"),
                (60.0, "ここで告知です、3月にライブ開催決定"),
                (300.0, "予約もよろしく"),
                (610.0, "発売はまだ"),
                (950.0, "告知の歌"),
                (1300.0, "ＣＤのﾘﾘｰｽです"),
                (1500.0, "ただの雑談"),
            ],
            &songs,
        );
        let found = moments(&lines, &songs, &[]);
        assert_eq!(
            quotes(&found),
            ["ここで告知です、3月にライブ開催決定", "ＣＤのﾘﾘｰｽです"]
        );
        assert_eq!(found[0].label, "告知");
        assert_eq!(found[1].label, "リリース");
    }

    /// One line and one message every 25 seconds, and `bursts` of 50 messages.
    fn reacted(bursts: &[f64], songs: &[SongSpan]) -> Vec<f64> {
        let times: Vec<f64> = (0..80).map(|n| f64::from(n) * 25.0).collect();
        let rows: Vec<_> = times.iter().map(|at| (*at, "話")).collect();
        let quiet = times.iter().map(|t_s| ChatCount {
            t_s: *t_s,
            messages: 1,
        });
        let burst = bursts.iter().map(|t_s| ChatCount {
            t_s: *t_s,
            messages: 50,
        });
        let chat: Vec<_> = quiet.chain(burst).collect();
        moments(&talk_of(&rows, songs), songs, &chat)
            .iter()
            .map(|one| one.t_s)
            .collect()
    }

    #[test]
    fn applause_after_a_song_is_no_reaction_peak() {
        let songs = [song(400.0, 600.0)];
        assert_eq!(reacted(&[610.0, 1210.0], &songs), [1200.0]);
        assert_eq!(reacted(&[610.0, 1210.0], &[]), [600.0, 1200.0]);
        // Talk that chat still reacts to later is no applause.
        assert_eq!(reacted(&[630.0], &songs), [625.0]);
        assert!(reacted(&[], &songs).is_empty());
    }

    #[test]
    fn each_third_of_a_broadcast_keeps_its_own_peaks() {
        // Most bursts are in the first third of 2,000 seconds.
        let bursts = [0.0, 100.0, 200.0, 300.0, 400.0, 500.0, 1900.0];
        assert_eq!(reacted(&bursts, &[]), [0.0, 100.0, 200.0, 1900.0]);
    }

    #[test]
    fn known_moments_join_in_time_order() {
        let known = [MemoryMoment {
            kind: MomentKind::SummaryTopic,
            t_s: 5.0,
            label: "여행".into(),
            quote: "旅の話".into(),
            quote_ko: None,
            song_key: None,
        }];
        let lines = talk_of(&[(0.0, "お知らせです"), (30.0, "旅の話")], &[]);
        let input = StreamDigestInput {
            lines: &lines,
            songs: &[],
            chat: &[],
            known: &known,
        };
        let kinds: Vec<_> = digest(&input).moments.iter().map(|one| one.kind).collect();
        assert_eq!(kinds, [MomentKind::Announcement, MomentKind::SummaryTopic]);
    }

    #[test]
    fn terms_count_words_of_talk_without_ordinary_ones() {
        let songs = [song(100.0, 200.0)];
        let lines = talk_of(
            &[
                (0.0, "今日はラーメンを食べた。二十年ぶりのﾗｰﾒﾝ"),
                (10.0, "ネコと水族館、水族館は最高"),
                (20.0, "고양이를 봤어요. 진짜 고양이는 귀여워"),
                (150.0, "ラーメンの歌詞"),
            ],
            &songs,
        );
        let terms = extract_terms(&lines);
        let find = |word: &str| {
            (terms.iter().find(|term| term.term == word)).map(|term| (term.count, term.first_s))
        };
        assert_eq!(find("ラーメン"), Some((2, 0.0)));
        assert_eq!(find("水族館"), Some((2, 10.0)));
        assert_eq!(find("고양이"), Some((2, 20.0)));
        for absent in ["今日", "二十年", "ネコ", "진짜", "歌詞", "고양이를"] {
            assert_eq!(find(absent), None, "{absent}");
        }
    }
}
