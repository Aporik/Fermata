//! Finds the chat messages that the person on air read aloud, without a model.

use std::ops::Range;

use super::{ChatEntry, MemoryLine, MemoryMoment, MomentKind, ReadAloudMatch};
use crate::library::fold;

/// Fewer letters match by chance.
const FEWEST_LETTERS: usize = 6;
/// A message is read from this long before its time, since clocks differ a little.
const EARLY: f64 = 3.0;
const LATE: f64 = 90.0;
/// Lines that one message is read over at most.
const LINES: usize = 3;
/// Shorter runs match by chance.
const SHORTEST_RUN: usize = 2;
/// The share of a message that must be said.
const SAID: f64 = 0.75;
/// How much more of the message a later or longer window must hold.
const BETTER: f64 = 0.02;
/// The share of a line that must be the message.
const READING: f64 = 0.6;
/// The answer starts this long after the question at most.
const ANSWER: f64 = 20.0;
/// Questions closer than this are one.
const SAME_QUESTION: f64 = 15.0;

const ASKING: [&str; 25] = [
    "ですか",
    "ますか",
    "かな",
    "なの",
    "何",
    "なに",
    "どう",
    "どこ",
    "いつ",
    "誰",
    "だれ",
    "なんで",
    "どんな",
    "どれ",
    "ある",
    "나요",
    "가요",
    "까요",
    "건가요",
    "인가요",
    "어때요",
    "뭐예요",
    "할까요",
    "있나요",
    "없나요",
];

/// A talk line with its index among all lines.
struct Spoken<'a> {
    idx: usize,
    line: &'a MemoryLine,
    letters: Vec<char>,
}

/// The messages that `lines` read aloud, in the order they were read. A message counts when
/// [`SAID`] of its letters are said, in order, within [`LATE`] seconds of it. `lines` are in time
/// order.
pub fn match_chat(lines: &[MemoryLine], chat: &[ChatEntry]) -> Vec<ReadAloudMatch> {
    let talk: Vec<Spoken> = (lines.iter().enumerate())
        .filter(|(_, line)| !line.is_lyric)
        .map(|(idx, line)| Spoken {
            idx,
            line,
            letters: letters(&line.text),
        })
        .collect();
    let mut chat: Vec<&ChatEntry> = chat.iter().collect();
    chat.sort_by(|a, b| a.t_s.total_cmp(&b.t_s));
    let mut found: Vec<(ReadAloudMatch, Vec<char>)> = Vec::new();
    for message in chat {
        let said = letters(&message.text);
        if said.len() < FEWEST_LETTERS {
            continue;
        }
        let Some((first, last)) = reading(&talk, message.t_s, &said) else {
            continue;
        };
        let line_idx = index(first.idx);
        if (found.iter()).any(|(one, letters)| one.line_idx == line_idx && *letters == said) {
            continue;
        }
        let read = ReadAloudMatch {
            line_idx,
            end_line_idx: index(last.idx),
            spoken_t_s: first.line.start_s,
            chat_text: message.text.clone(),
            paid: message.paid,
            is_question: is_question(&message.text),
        };
        found.push((read, said));
    }
    found.sort_by_key(|(one, _)| one.line_idx);
    found.into_iter().map(|(one, _)| one).collect()
}

/// The questions among `matches`, each quoting the line that answers it, or the line that reads it
/// when no answer follows.
pub fn qa_moments(lines: &[MemoryLine], matches: &[ReadAloudMatch]) -> Vec<MemoryMoment> {
    let mut moments: Vec<MemoryMoment> = Vec::new();
    for asked in matches.iter().filter(|one| one.is_question) {
        let near = |other: &MemoryMoment| (other.t_s - asked.spoken_t_s).abs() <= SAME_QUESTION;
        if moments.iter().any(near) {
            continue;
        }
        let read = &lines[asked.line_idx as usize];
        let end = asked.end_line_idx as usize;
        let quoted = (lines.iter().enumerate().skip(end + 1))
            .find(|(_, line)| !line.is_lyric)
            .filter(|(_, line)| line.start_s - lines[end].end_s <= ANSWER)
            .filter(|(at, _)| !matches.iter().any(|one| one.reads(*at)))
            .map_or(read, |(_, line)| line);
        moments.push(MemoryMoment {
            kind: MomentKind::Qa,
            t_s: asked.spoken_t_s,
            label: asked.chat_text.clone(),
            quote: quoted.text.clone(),
            quote_ko: quoted.text_ko.clone(),
            song_key: read.after_song.clone(),
        });
    }
    moments
}

impl ReadAloudMatch {
    /// Whether the line at `idx` reads the message.
    pub(super) fn reads(&self, idx: usize) -> bool {
        (self.line_idx as usize..=self.end_line_idx as usize).contains(&idx)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a broadcast has far fewer than 2^32 lines"
)]
fn index(idx: usize) -> u32 {
    idx as u32
}

/// What two texts are compared by: letters and digits, without marks that speech lacks.
fn letters(text: &str) -> Vec<char> {
    let kept = |c: &char| matches!(c, '0'..='9' | 'a'..='z' | 'ぁ'..='ゖ' | '一'..='鿿' | '々' | '가'..='힣');
    fold(text).chars().filter(kept).collect()
}

fn is_question(text: &str) -> bool {
    let text = text.trim();
    text.contains(['?', '？']) || ASKING.iter().any(|end| text.ends_with(end))
}

/// The first and last line that read the letters `said` of a message at `t_s`.
fn reading<'a>(
    talk: &'a [Spoken<'a>],
    t_s: f64,
    said: &[char],
) -> Option<(&'a Spoken<'a>, &'a Spoken<'a>)> {
    let from = talk.partition_point(|one| one.line.start_s < t_s - EARLY);
    let to = talk.partition_point(|one| one.line.start_s <= t_s + LATE);
    let windows = windows(talk, from..to, said);
    // Most messages end here, before the costly comparison.
    if windows.iter().all(|(_, most)| *most < SAID) {
        return None;
    }
    let mut best = 0.0;
    let mut window: &[Spoken] = &[];
    for (lines, most) in windows {
        if most <= best + BETTER {
            continue;
        }
        let heard: Vec<char> = (lines.iter())
            .flat_map(|one| one.letters.iter().copied())
            .collect();
        let share = share(said, &heard);
        if share > best + BETTER {
            best = share;
            window = lines;
        }
    }
    if best < SAID {
        return None;
    }
    let mut reads = (window.iter())
        .filter(|one| !one.letters.is_empty() && share(&one.letters, said) >= READING);
    let first = reads.next()?;
    Some((first, reads.next_back().unwrap_or(first)))
}

/// The windows of up to [`LINES`] lines from each of `starts` that are about as long as `said`,
/// each with the largest [`share`] of `said` that its letters allow in any order.
fn windows<'a>(
    talk: &'a [Spoken<'a>],
    starts: Range<usize>,
    said: &[char],
) -> Vec<(&'a [Spoken<'a>], f64)> {
    let mut sorted = said.to_vec();
    sorted.sort_unstable();
    let counts: Vec<(char, usize)> = (sorted.chunk_by(|a, b| a == b))
        .map(|same| (same[0], same.len()))
        .collect();
    let mut windows = Vec::new();
    for at in starts {
        let mut left = counts.clone();
        let (mut length, mut held) = (0, 0);
        for (end, one) in talk.iter().enumerate().skip(at).take(LINES) {
            length += one.letters.len();
            for letter in &one.letters {
                if let Ok(place) = left.binary_search_by_key(letter, |(letter, _)| *letter)
                    && left[place].1 > 0
                {
                    left[place].1 -= 1;
                    held += 1;
                }
            }
            if length <= 4 * said.len() + 20 && length * 2 >= said.len() {
                windows.push((&talk[at..=end], held as f64 / said.len() as f64));
            }
        }
    }
    windows
}

/// How much of `text` is in `other`, in the same order.
fn share(text: &[char], other: &[char]) -> f64 {
    shared(text, other) as f64 / text.len() as f64
}

/// The letters in runs that both texts hold in the same order: their longest common run, and those
/// on each side of it.
fn shared(a: &[char], b: &[char]) -> usize {
    let (mut length, mut end_a, mut end_b) = (0, 0, 0);
    // How long the run is that ends at each letter of `b` and at the current one of `a`.
    let mut runs = vec![0; b.len() + 1];
    for (i, x) in a.iter().enumerate() {
        let mut before = 0;
        for (j, y) in b.iter().enumerate() {
            let run = if x == y { before + 1 } else { 0 };
            before = std::mem::replace(&mut runs[j + 1], run);
            if run > length {
                (length, end_a, end_b) = (run, i + 1, j + 1);
            }
        }
    }
    if length < SHORTEST_RUN {
        return 0;
    }
    length + shared(&a[..end_a - length], &b[..end_b - length]) + shared(&a[end_a..], &b[end_b..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start_s: f64, text: &str) -> MemoryLine {
        MemoryLine {
            start_s,
            end_s: start_s + 4.0,
            is_lyric: false,
            after_song: None,
            before_song: None,
            text: text.into(),
            text_ko: Some(format!("ko {text}")),
        }
    }

    fn lyric(start_s: f64, text: &str) -> MemoryLine {
        MemoryLine {
            is_lyric: true,
            ..line(start_s, text)
        }
    }

    fn chat(t_s: f64, text: &str) -> ChatEntry {
        ChatEntry {
            t_s,
            text: text.into(),
            paid: false,
        }
    }

    /// The lines that read each message, with its text.
    fn read(lines: &[MemoryLine], chat: &[ChatEntry]) -> Vec<(u32, u32, String)> {
        (match_chat(lines, chat).into_iter())
            .map(|one| (one.line_idx, one.end_line_idx, one.chat_text))
            .collect()
    }

    fn found(line: u32, end: u32, text: &str) -> (u32, u32, String) {
        (line, end, text.into())
    }

    #[test]
    fn a_message_said_soon_after_it_is_read_aloud_whatever_its_script() {
        let lines = [
            line(0.0, "みなさんこんばんは"),
            line(10.0, "好きなラーメンは何ですか、だって"),
            line(20.0, "오늘 저녁 뭐 드셨나요 라고 하시네요"),
            line(30.0, "ＡＢＣ１２３だって"),
        ];
        let sent = [
            chat(5.0, "好きならーめんは何ですか？"),
            chat(6.0, "好きなﾗｰﾒﾝは何ですか"),
            chat(15.0, "오늘 저녁 뭐 드셨나요?!"),
            chat(25.0, "abc123"),
            chat(26.0, "全然ちがう話をしています"),
            // Too short to tell.
            chat(27.0, "こんばんは"),
        ];
        // The second message has the letters of the first.
        assert_eq!(
            read(&lines, &sent),
            [
                found(1, 1, "好きならーめんは何ですか？"),
                found(2, 2, "오늘 저녁 뭐 드셨나요?!"),
                found(3, 3, "abc123"),
            ]
        );
    }

    #[test]
    fn a_misheard_or_split_message_still_matches_and_too_different_a_one_does_not() {
        let lines = [
            line(0.0, "えっとね"),
            line(5.0, "北海道の水族館で"),
            line(10.0, "ペンギンを見ました"),
            line(15.0, "いいですね"),
        ];
        let whole = "北海道の水族館でペンギンを見ました";
        assert_eq!(read(&lines, &[chat(0.0, whole)]), [found(1, 2, whole)]);
        // One of 14 letters differs.
        let misheard = [line(5.0, "北海道の水族感でペンギン見た")];
        let sent = "北海道の水族館でペンギン見た";
        assert_eq!(read(&misheard, &[chat(0.0, sent)]), [found(0, 0, sent)]);
        let half = [line(5.0, "北海道の水族館で")];
        assert!(read(&half, &[chat(0.0, whole)]).is_empty());
    }

    /// [`reading`] without its shortcuts.
    fn compared<'a>(talk: &'a [Spoken<'a>], t_s: f64, said: &[char]) -> Option<(usize, usize)> {
        let near = |one: &&Spoken| (t_s - EARLY..=t_s + LATE).contains(&one.line.start_s);
        let first = talk.iter().position(|one| near(&one))?;
        let count = talk.iter().filter(near).count();
        let (mut best, mut window) = (0.0, &talk[..0]);
        for at in first..first + count {
            for end in at..(at + LINES).min(talk.len()) {
                let lines = &talk[at..=end];
                let heard: Vec<char> = lines.iter().flat_map(|one| one.letters.clone()).collect();
                let fits = heard.len() <= 4 * said.len() + 20 && heard.len() * 2 >= said.len();
                if fits && share(said, &heard) > best + BETTER {
                    (best, window) = (share(said, &heard), lines);
                }
            }
        }
        let reads: Vec<usize> = (window.iter())
            .filter(|one| !one.letters.is_empty() && share(&one.letters, said) >= READING)
            .map(|one| one.idx)
            .collect();
        (best >= SAID).then_some(())?;
        Some((*reads.first()?, *reads.last()?))
    }

    #[test]
    fn leaving_out_hopeless_windows_changes_no_match() {
        // Few letters, so that many messages come close to a match.
        let letters: Vec<char> = "あいうえおかきくけこ".chars().collect();
        let mut state = 7_u32;
        let mut next = |below: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as usize % below
        };
        let texts: Vec<Vec<char>> = (0..60)
            .map(|_| (0..next(14)).map(|_| letters[next(10)]).collect())
            .collect();
        let lines: Vec<MemoryLine> = (0_u8..)
            .zip(&texts)
            .map(|(at, text)| line(f64::from(at) * 8.0, &text.iter().collect::<String>()))
            .collect();
        let talk: Vec<Spoken> = (lines.iter().zip(texts.clone()).enumerate())
            .map(|(idx, (line, letters))| Spoken { idx, line, letters })
            .collect();
        let (mut found, mut missed) = (0, 0);
        for _ in 0..1_500 {
            let from = next(texts.len() - 2);
            let mut said = texts[from..from + 2].concat();
            for _ in 0..next(6) {
                if !said.is_empty() {
                    let at = next(said.len());
                    said[at] = letters[next(10)];
                }
            }
            if said.len() < FEWEST_LETTERS {
                continue;
            }
            let t_s = lines[from].start_s - next(40) as f64;
            let read = reading(&talk, t_s, &said).map(|(first, last)| (first.idx, last.idx));
            assert_eq!(read, compared(&talk, t_s, &said), "{said:?} at {t_s}");
            *(if read.is_some() {
                &mut found
            } else {
                &mut missed
            }) += 1;
        }
        assert!(found > 100 && missed > 100, "{found} {missed}");
    }

    #[test]
    fn lyrics_read_nothing_and_keep_their_indexes() {
        let text = "夜空に咲いた花火のように";
        let lines = [lyric(5.0, text), line(10.0, "ありがとう"), line(20.0, text)];
        assert_eq!(read(&lines, &[chat(0.0, text)]), [found(2, 2, text)]);
        assert!(read(&lines[..2], &[chat(0.0, text)]).is_empty());
    }

    #[test]
    fn a_message_is_read_from_3_seconds_before_it_to_90_after() {
        let text = "明日は何時に起きますか";
        let at = |start_s| read(&[line(start_s, text)], &[chat(100.0, text)]).len();
        assert_eq!([96.9, 97.0, 190.0, 190.1].map(at), [0, 1, 1, 0]);
    }

    #[test]
    fn chat_shifted_by_30_minutes_matches_nothing() {
        let topics = [
            "昨日の映画はどうでしたか",
            "ペンギンの赤ちゃんが生まれた",
            "신곡 녹음은 언제 끝나나요",
            "ギターの弦を張り替えました",
            "北海道のお土産は何がいい",
            "고양이 이름을 지어 주세요",
        ];
        let lines: Vec<_> = (0..60_u8)
            .map(|n| line(f64::from(n) * 60.0, topics[usize::from(n) % topics.len()]))
            .collect();
        // Shifted by a whole number of rounds, the same words would be said again.
        let sent = |shift: f64| -> Vec<_> {
            (0..topics.len())
                .map(|n| chat(n as f64 * 60.0 + shift, topics[n]))
                .collect()
        };
        assert_eq!(match_chat(&lines[..6], &sent(0.0)).len(), 6);
        let later: Vec<_> = lines[..6].to_vec();
        assert!(match_chat(&later, &sent(1800.0)).is_empty());
        // While other talk goes on at that time.
        assert!(match_chat(&lines[33..36], &sent(1800.0)[..3]).is_empty());
    }

    #[test]
    fn unsorted_chat_keeps_the_earliest_of_equal_messages() {
        let text = "今日のご飯はカレーです";
        let lines = [line(30.0, text)];
        let mut paid = chat(10.0, text);
        paid.paid = true;
        let found = match_chat(&lines, &[chat(20.0, text), paid]);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].spoken_t_s, found[0].paid), (30.0, true));
    }

    #[test]
    fn questions_end_like_one_or_hold_a_question_mark() {
        for text in [
            "元気？と聞いた",
            "really? yes",
            "お酒は飲みますか",
            "これは何 ",
            "明日あるかな",
            "언제 하나요",
            "같이 갈까요",
            "이거 뭐예요",
        ] {
            assert!(is_question(text), "{text}");
        }
        for text in ["楽しかったです", "最高でした！", "재밌어요", "노래 좋다"]
        {
            assert!(!is_question(text), "{text}");
        }
    }

    #[test]
    fn a_question_quotes_its_answer_unless_none_follows() {
        let ask = "好きな動物は何ですか";
        let other = "次の配信はいつですか";
        let quote = |lines: &[MemoryLine], sent: &[ChatEntry]| -> Vec<(String, String)> {
            (qa_moments(lines, &match_chat(lines, sent)).into_iter())
                .map(|one| (one.label, one.quote))
                .collect()
        };
        let own = |label: &str, quote: &str| (label.to_owned(), quote.to_owned());
        let asked = [chat(0.0, ask), chat(1.0, other)];
        let mut read = line(5.0, ask);
        read.after_song = Some("song".into());
        let answered = [read, lyric(9.0, "ラララ"), line(12.0, "ペンギンです")];
        assert_eq!(quote(&answered, &asked), [own(ask, "ペンギンです")]);
        let moment = &qa_moments(&answered, &match_chat(&answered, &asked))[0];
        assert_eq!((moment.kind, moment.t_s), (MomentKind::Qa, 5.0));
        assert_eq!(moment.quote_ko.as_deref(), Some("ko ペンギンです"));
        assert_eq!(moment.song_key.as_deref(), Some("song"));
        // The answer comes too late, or the next line reads another message.
        let late = [line(5.0, ask), line(29.1, "ペンギンです")];
        assert_eq!(quote(&late, &asked), [own(ask, ask)]);
        let next = [line(5.0, ask), line(21.0, other), line(26.0, "あした")];
        assert_eq!(quote(&next, &asked), [own(ask, ask), own(other, "あした")]);
        // Two within 15 seconds are one.
        let close = [line(5.0, ask), line(20.0, other)];
        assert_eq!(quote(&close, &asked), [own(ask, ask)]);
        let told = [line(5.0, "好きな動物はペンギンです")];
        assert!(quote(&told, &[chat(0.0, "好きな動物はペンギンです")]).is_empty());
    }
}
