//! How the host's name reads in Korean. Captions often write it in kanji, which the
//! translator takes for a common noun. A reading counts only when the channel's name holds it.

use serde::{Deserialize, Serialize};

use super::source::{is_kana, is_kanji, plain};
use super::{Error, Key, Model, Translator, Writer, check, prompt};
use crate::captions::original::CaptionCue;

/// The host introduces themselves in the first seconds of talk.
const INTRODUCTION: f64 = 300.0;
/// The translator reads at most this many introduced kanji words.
const MOST_WORDS: usize = 3;
/// A shorter Latin word of the channel's name equals too many readings.
const SHORTEST_LATIN: usize = 3;

/// How an introduction ends.
const COPULAS: [&str; 6] = [
    "と申します",
    "といいます",
    "でございます",
    "でした",
    "です",
    "だよ",
];

/// Words of channel names that are no one's name.
const ORDINARY: [&str; 20] = [
    "ちゃん",
    "ちゃんねる",
    "チャンネル",
    "ライブ",
    "ラジオ",
    "ゲーム",
    "ゲームズ",
    "ゲーミング",
    "ミュージック",
    "スタジオ",
    "カフェ",
    "アニメ",
    "部屋",
    "配信",
    "音楽",
    "実況",
    "公式",
    "日記",
    "日常",
    "料理",
];

/// The host's name as the captions write it, and in Hangul.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Name {
    pub written: String,
    pub hangul: String,
}

/// The search for the host's name in one item. It needs no request unless [`Self::pending`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    names: Vec<Name>,
    /// What the channel's name can read as, in Hangul.
    readings: Vec<String>,
    /// How many of the names needed no reading.
    known: usize,
    /// Kanji words to read: the channel's surname, then introduced words, in order.
    words: Vec<String>,
    /// The word and the seed of the next request.
    word: usize,
    seed: u32,
}

impl Host {
    /// `cues` are the item's caption cues in order.
    pub fn new(channel: &str, cues: &[CaptionCue]) -> Self {
        let channel = plain(channel);
        let words: Vec<&str> = (channel.split(|c: char| !c.is_alphanumeric()))
            .filter(|word| !word.is_empty())
            .collect();
        let mut held: Vec<&str> = (words.iter())
            .flat_map(|word| std::iter::once(*word).chain(runs(word)))
            .filter(|word| !ORDINARY.contains(word))
            .collect();
        held.dedup();
        let mut readings: Vec<String> = (held.iter())
            .filter(|word| !word.is_ascii() || word.len() >= SHORTEST_LATIN)
            .filter_map(|word| hangul(word))
            .filter(|reading| short(reading).chars().count() > 1)
            .collect();
        // A full name is two neighbours in either order.
        let full: Vec<String> = (words.windows(2))
            .filter(|pair| {
                pair.iter()
                    .all(|word| held.contains(word) && word.len() > 1)
            })
            .filter_map(|pair| Some([hangul(pair[0])?, hangul(pair[1])?]))
            .flat_map(|[a, b]| [format!("{a}{b}"), format!("{b}{a}")])
            .collect();
        // A host may never say the name. Beside a full name that can be read, the first kanji of
        // the channel's name are the same name, while a lone Latin word can be English.
        let surnames = (held.iter())
            .find(|word| word.chars().all(|c| script(c) == Script::Kanji) && can_name(word))
            .filter(|_| !full.is_empty())
            .map_or_else(Vec::new, |run| surnames(run));
        readings.extend(full);
        let mut host = Self {
            names: Vec::new(),
            readings,
            known: 0,
            words: Vec::new(),
            word: 0,
            seed: 0,
        };
        for word in introduced(cues) {
            if word.contains(is_kanji) {
                if !surnames.contains(&&*word) {
                    host.words.push(word);
                }
                continue;
            }
            let Some(reading) = hangul(&word) else {
                continue;
            };
            let held = held.iter().any(|held| held.eq_ignore_ascii_case(&word));
            if held || host.reads_as(&reading).is_some() {
                host.names.push(Name {
                    written: word,
                    hangul: reading,
                });
            }
        }
        if host.readings.is_empty() {
            host.words.clear();
        }
        host.words.truncate(MOST_WORDS);
        (host.words).splice(..0, surnames.into_iter().map(str::to_owned));
        host.known = host.names.len();
        host
    }

    /// Whether [`Self::read`] still has something to ask.
    pub fn pending(&self) -> bool {
        self.word < self.words.len()
    }

    /// Names the result of the whole search, at any point of it.
    pub fn key(&self, model: &Model) -> Key {
        Key::of(
            model,
            &(
                "host",
                &self.names[..self.known],
                &self.readings,
                &self.words,
            ),
        )
    }

    /// Sends the next request. An error leaves the search where it was.
    pub fn read(&mut self, writer: &mut impl Writer, translator: Translator) -> Result<(), Error> {
        let Some(word) = self.words.get(self.word) else {
            return Ok(());
        };
        let answer = writer.write(&prompt::reading(translator, word, self.seed))?;
        let listed = translator == Translator::Api;
        let found = (check::said(&answer.text).lines())
            .flat_map(|line| candidates(line, listed))
            .find_map(|reading| self.reads_as(&reading).cloned());
        self.seed += 1;
        if found.is_some() || self.seed >= prompt::readings(translator) {
            let written = word.clone();
            (self.names).extend(found.map(|hangul| Name { written, hangul }));
            self.word += 1;
            self.seed = 0;
        }
        Ok(())
    }

    /// The names found so far.
    pub fn names(&self) -> &[Name] {
        &self.names
    }

    /// The channel's own spelling of a reading. Long vowels are written in many ways.
    fn reads_as(&self, reading: &str) -> Option<&String> {
        let reading = short(reading);
        self.readings.iter().find(|held| short(held) == reading)
    }
}

/// Readings that a line of an answer can name, in Hangul: the whole line, its capitalized words
/// and each two of them in a row. A `listed` reading need not be capitalized.
fn candidates(line: &str, listed: bool) -> Vec<String> {
    let names: Vec<Option<String>> = (line.split(|c: char| !c.is_alphabetic()))
        .filter(|word| !word.is_empty())
        .map(|word| latin(word).filter(|_| listed || word.starts_with(char::is_uppercase)))
        .collect();
    let full = (names.windows(2)).filter_map(|pair| Some(pair[0].clone()? + pair[1].as_ref()?));
    latin(line)
        .into_iter()
        .chain(full)
        .chain(names.iter().flatten().cloned())
        .collect()
}

/// Words introduced as "I am X" where the talk opens. X is a whole clause of one word, or of a
/// surname and a given name in two scripts, which count apart.
fn introduced(cues: &[CaptionCue]) -> Vec<String> {
    let start = cues.first().map_or(0.0, |cue| cue.start);
    let mut words: Vec<String> = Vec::new();
    for cue in cues
        .iter()
        .take_while(|cue| cue.start < start + INTRODUCTION)
    {
        let text = plain(&cue.text);
        for clause in text.split(|c: char| !c.is_alphanumeric()) {
            let Some(clause) = (COPULAS.iter()).find_map(|copula| clause.strip_suffix(copula))
            else {
                continue;
            };
            let parts = runs(clause);
            if parts.len() > 2 {
                continue;
            }
            for part in parts.into_iter().filter(|part| can_name(part)) {
                if !words.iter().any(|word| word == part) {
                    words.push(part.to_owned());
                }
            }
        }
    }
    words
}

/// How others can write a host whose name in kanji is `run`: by the surname, mostly two kanji, or
/// by all of a short name.
fn surnames(run: &str) -> Vec<&str> {
    match (run.char_indices().nth(2), run.char_indices().nth(3)) {
        (None, _) => vec![run],
        (Some((two, _)), None) => vec![&run[..two], run],
        (Some((two, _)), Some(_)) => vec![&run[..two]],
    }
}

/// Whether a word can stand for the host wherever it is written. Two hiragana occur inside too
/// many other words.
fn can_name(word: &str) -> bool {
    let shortest = if word.chars().all(|c| script(c) == Script::Hiragana) {
        3
    } else {
        2
    };
    (shortest..=12).contains(&word.chars().count()) && !ORDINARY.contains(&word)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Kanji,
    Hiragana,
    Katakana,
    Other,
}

fn script(c: char) -> Script {
    match c {
        '々' => Script::Kanji,
        'ァ'..='ヺ' | 'ー' => Script::Katakana,
        _ if is_kana(c) => Script::Hiragana,
        _ if is_kanji(c) => Script::Kanji,
        _ => Script::Other,
    }
}

/// The stretches of one script.
fn runs(word: &str) -> Vec<&str> {
    let mut runs = Vec::new();
    let mut rest = word;
    while let Some(first) = rest.chars().next() {
        let end = rest.find(|c| script(c) != script(first));
        let (run, after) = rest.split_at(end.unwrap_or(rest.len()));
        runs.push(run);
        rest = after;
    }
    runs
}

/// A name in kana or in Latin letters as Korean viewers write it. `None` for any other word.
fn hangul(word: &str) -> Option<String> {
    if word.chars().all(|c| is_kana(c) || c == 'ー') {
        kana(word)
    } else {
        latin(word)
    }
}

/// Each kana syllable, its Hangul and its romanizations.
#[rustfmt::skip]
const SYLLABLES: &[(&str, char, &[&str])] = &[
    ("きゃ", '캬', &["kya"]), ("きゅ", '큐', &["kyu"]), ("きょ", '쿄', &["kyo"]),
    ("しゃ", '샤', &["sha", "sya"]), ("しゅ", '슈', &["shu", "syu"]), ("しょ", '쇼', &["sho", "syo"]),
    ("ちゃ", '차', &["cha", "tya"]), ("ちゅ", '추', &["chu", "tyu"]), ("ちょ", '초', &["cho", "tyo"]),
    ("にゃ", '냐', &["nya"]), ("にゅ", '뉴', &["nyu"]), ("にょ", '뇨', &["nyo"]),
    ("ひゃ", '햐', &["hya"]), ("ひゅ", '휴', &["hyu"]), ("ひょ", '효', &["hyo"]),
    ("みゃ", '먀', &["mya"]), ("みゅ", '뮤', &["myu"]), ("みょ", '묘', &["myo"]),
    ("りゃ", '랴', &["rya"]), ("りゅ", '류', &["ryu"]), ("りょ", '료', &["ryo"]),
    ("ぎゃ", '갸', &["gya"]), ("ぎゅ", '규', &["gyu"]), ("ぎょ", '교', &["gyo"]),
    ("じゃ", '자', &["ja", "jya", "zya"]), ("じゅ", '주', &["ju", "jyu", "zyu"]),
    ("じょ", '조', &["jo", "jyo", "zyo"]),
    ("びゃ", '뱌', &["bya"]), ("びゅ", '뷰', &["byu"]), ("びょ", '뵤', &["byo"]),
    ("ぴゃ", '퍄', &["pya"]), ("ぴゅ", '퓨', &["pyu"]), ("ぴょ", '표', &["pyo"]),
    ("しぇ", '셰', &["she"]), ("じぇ", '제', &["je"]), ("ちぇ", '체', &["che"]),
    ("ふぁ", '파', &["fa"]), ("ふぃ", '피', &["fi"]), ("ふぇ", '페', &["fe"]), ("ふぉ", '포', &["fo"]),
    ("てぃ", '티', &[]), ("でぃ", '디', &[]), ("うぃ", '위', &["wi"]), ("うぇ", '웨', &["we"]),
    ("ゔぁ", '바', &["va"]), ("ゔぃ", '비', &["vi"]), ("ゔぇ", '베', &["ve"]), ("ゔぉ", '보', &["vo"]),
    ("ゔ", '부', &["vu"]),
    ("あ", '아', &["a"]), ("い", '이', &["i"]), ("う", '우', &["u"]), ("え", '에', &["e"]), ("お", '오', &["o"]),
    ("か", '카', &["ka"]), ("き", '키', &["ki"]), ("く", '쿠', &["ku"]), ("け", '케', &["ke"]), ("こ", '코', &["ko"]),
    ("さ", '사', &["sa"]), ("し", '시', &["shi", "si"]), ("す", '스', &["su"]), ("せ", '세', &["se"]), ("そ", '소', &["so"]),
    ("た", '타', &["ta"]), ("ち", '치', &["chi", "ti"]), ("つ", '츠', &["tsu", "tu"]), ("て", '테', &["te"]), ("と", '토', &["to"]),
    ("な", '나', &["na"]), ("に", '니', &["ni"]), ("ぬ", '누', &["nu"]), ("ね", '네', &["ne"]), ("の", '노', &["no"]),
    ("は", '하', &["ha"]), ("ひ", '히', &["hi"]), ("ふ", '후', &["fu", "hu"]), ("へ", '헤', &["he"]), ("ほ", '호', &["ho"]),
    ("ま", '마', &["ma"]), ("み", '미', &["mi"]), ("む", '무', &["mu"]), ("め", '메', &["me"]), ("も", '모', &["mo"]),
    ("や", '야', &["ya"]), ("ゆ", '유', &["yu"]), ("よ", '요', &["yo"]),
    ("ら", '라', &["ra", "la"]), ("り", '리', &["ri", "li"]), ("る", '루', &["ru", "lu"]), ("れ", '레', &["re", "le"]), ("ろ", '로', &["ro", "lo"]),
    ("わ", '와', &["wa"]), ("を", '오', &["wo"]),
    ("が", '가', &["ga"]), ("ぎ", '기', &["gi"]), ("ぐ", '구', &["gu"]), ("げ", '게', &["ge"]), ("ご", '고', &["go"]),
    ("ざ", '자', &["za"]), ("じ", '지', &["ji", "zi"]), ("ず", '즈', &["zu"]), ("ぜ", '제', &["ze"]), ("ぞ", '조', &["zo"]),
    ("だ", '다', &["da"]), ("ぢ", '지', &[]), ("づ", '즈', &["dzu"]), ("で", '데', &["de"]), ("ど", '도', &["do"]),
    ("ば", '바', &["ba"]), ("び", '비', &["bi"]), ("ぶ", '부', &["bu"]), ("べ", '베', &["be"]), ("ぼ", '보', &["bo"]),
    ("ぱ", '파', &["pa"]), ("ぴ", '피', &["pi"]), ("ぷ", '푸', &["pu"]), ("ぺ", '페', &["pe"]), ("ぽ", '포', &["po"]),
];

/// The final consonants of `ん` and `っ`, by their place among Hangul's.
const N: u32 = 4;
const S: u32 = 19;

/// Adds a final consonant to the last syllable, if it is open.
fn close(hangul: &mut String, consonant: u32) -> Option<()> {
    let open = u32::from(hangul.pop()?);
    let closed = (open - u32::from('가')).is_multiple_of(28);
    hangul.push(closed.then(|| char::from_u32(open + consonant))??);
    Some(())
}

fn kana(word: &str) -> Option<String> {
    // Katakana lie 0x60 after their hiragana.
    let word: String = (word.chars())
        .map(|c| match c {
            'ァ'..='ヴ' => char::from_u32(u32::from(c) - 0x60).unwrap_or(c),
            _ => c,
        })
        .collect();
    let mut hangul = String::new();
    let mut rest = &*word;
    while let Some(first) = rest.chars().next() {
        let mut after = &rest[first.len_utf8()..];
        match first {
            'ん' => close(&mut hangul, N)?,
            'っ' => close(&mut hangul, S)?,
            'ー' => {}
            _ => {
                let (kana, syllable, _) =
                    (SYLLABLES.iter()).find(|(kana, ..)| rest.starts_with(kana))?;
                hangul.push(*syllable);
                after = &rest[kana.len()..];
            }
        }
        rest = after;
    }
    (!hangul.is_empty()).then_some(hangul)
}

/// Romaji of any common system, with the words of a full name run together.
fn latin(word: &str) -> Option<String> {
    let word: String = (word.trim().to_lowercase().chars())
        .filter(|c| !matches!(c, ' ' | '-' | '\''))
        .map(|c| match c {
            'ā' => 'a',
            'ī' => 'i',
            'ū' => 'u',
            'ē' => 'e',
            'ō' => 'o',
            _ => c,
        })
        .collect();
    let mut hangul = String::new();
    let mut rest = &*word;
    while let Some(first) = rest.chars().next() {
        let longest = (SYLLABLES.iter())
            .flat_map(|(_, syllable, romaji)| romaji.iter().map(move |romaji| (*romaji, *syllable)))
            .filter(|(romaji, _)| rest.starts_with(romaji))
            .max_by_key(|(romaji, _)| romaji.len());
        if let Some((romaji, syllable)) = longest {
            hangul.push(syllable);
            rest = &rest[romaji.len()..];
            continue;
        }
        let after = &rest[first.len_utf8()..];
        match first {
            'n' => close(&mut hangul, N)?,
            'm' if after.starts_with(['b', 'm', 'p']) => close(&mut hangul, N)?,
            't' if after.starts_with("ch") => close(&mut hangul, S)?,
            'b' | 'd' | 'g' | 'k' | 'p' | 's' | 't' | 'z' if after.starts_with(first) => {
                close(&mut hangul, S)?;
            }
            _ => return None,
        }
        rest = after;
    }
    (!hangul.is_empty()).then_some(hangul)
}

/// Without the second half of long vowels, `유우키` as `유키`.
fn short(hangul: &str) -> String {
    let mut short = String::new();
    let mut before = None;
    for c in hangul.chars() {
        let vowel = before.map(|before: char| (u32::from(before) - u32::from('가')) % 588 / 28);
        // ㅗ and ㅛ, then ㅜ and ㅠ.
        let long = match c {
            '오' => matches!(vowel, Some(8 | 12)),
            '우' => matches!(vowel, Some(8 | 12 | 13 | 17)),
            _ => false,
        };
        let open =
            before.is_some_and(|before| (u32::from(before) - u32::from('가')).is_multiple_of(28));
        if !(long && open) {
            short.push(c);
        }
        before = Some(c);
    }
    short
}
