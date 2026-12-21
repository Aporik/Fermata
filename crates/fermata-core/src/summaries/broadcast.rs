//! What both prompts say about the broadcast. Everything here changes only what the model
//! reads. Evidence keeps the original rows, and none of it decides whether a summary is stale.

use std::collections::{BTreeMap, BTreeSet};

use super::Result;
use super::prompt;
use crate::archive::summary::{Decoding, Snapshot};
use crate::language::{Error, Model, Request};
use serde_json::Value;

/// The title keeps at most this many characters.
const TITLE: usize = 100;
/// The host introduces themselves in the first seconds of talk.
const INTRO: f64 = 300.0;
/// The model reads at most this many introduced words aloud.
const WORDS: usize = 8;
const READING_TOKENS: u32 = 300;
/// Parts of channel names that are ordinary words elsewhere, so never the host's name.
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
/// Words the model mistranslates, with ones it knows.
const TERMS: [(&str, &str); 3] = [
    ("歌ってみた", "カバー動画"),
    ("歌枠", "カラオケ配信"),
    ("スパチャ", "スーパーチャット"),
];

/// The names the Archive records. Untrusted, like the rows.
#[derive(Clone, Copy, Debug)]
pub struct Broadcast<'a> {
    pub title: &'a str,
    pub channel: &'a str,
}

/// The broadcast as the prompts describe it.
#[derive(Debug)]
pub(super) struct Context {
    /// `None` when blank.
    pub title: Option<String>,
    pub minutes: u64,
    /// How the captions write the host's name, longest first.
    host: Vec<String>,
    pub decoding: Decoding,
}

fn request<'a>(
    decoding: &Decoding,
    prompt: &'a str,
    json_schema: &'a Value,
    output_tokens: u32,
) -> Request<'a> {
    Request {
        prompt,
        json_schema,
        temperature: decoding.temperature.map(|value| value as f32),
        top_k: decoding.top_k,
        top_p: decoding.top_p.map(|value| value as f32),
        seed: decoding.seed,
        output_tokens,
    }
}

impl Context {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a broadcast lasts minutes"
    )]
    pub fn new(
        model: &mut impl Model,
        snapshot: &Snapshot,
        broadcast: Broadcast<'_>,
        decoding: &Decoding,
    ) -> Result<Self> {
        let ends = (snapshot.passages.iter())
            .filter_map(|passage| Some(passage.bounds()?.1))
            .chain(snapshot.songs.iter().map(|song| song.end));
        let mut context = Self {
            title: None,
            minutes: (ends.fold(0.0, f64::max) / 60.0).round().max(1.0) as u64,
            host: host(model, snapshot, broadcast.channel, decoding)?,
            decoding: decoding.clone(),
        };
        let title: String = (broadcast.title.split_whitespace().collect::<Vec<_>>())
            .join(" ")
            .chars()
            .take(TITLE)
            .collect();
        context.title = (!title.is_empty()).then(|| context.read(&title));
        Ok(context)
    }

    pub fn request<'a>(&self, prompt: &'a str, schema: &'a Value, output: u32) -> Request<'a> {
        request(&self.decoding, prompt, schema, output)
    }

    /// Text as the prompt shows it. The host becomes "I", so the model neither guesses how the
    /// name reads nor takes it for someone else.
    pub fn read(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for name in &self.host {
            text = replace(&text, name);
        }
        for (term, known) in TERMS {
            text = text.replace(term, known);
        }
        text
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Kanji,
    Hiragana,
    Katakana,
    Latin,
    Other,
}

fn script(c: char) -> Script {
    match c {
        '㐀'..='䶿' | '一'..='鿿' | '々' | '〆' => Script::Kanji,
        'ぁ'..='ゖ' => Script::Hiragana,
        'ァ'..='ヺ' | 'ー' | 'ｦ'..='ﾟ' => Script::Katakana,
        c if c.is_alphanumeric() => Script::Latin,
        _ => Script::Other,
    }
}

/// Replaces a name except inside a longer word of its script. Hiragana words have no such edge,
/// so short names in it never get here.
fn replace(text: &str, name: &str) -> String {
    let inside = |outer: Option<char>, edge: Option<char>| {
        outer.zip(edge).is_some_and(|(outer, edge)| {
            let edge = script(edge);
            script(outer) == edge && edge != Script::Hiragana && edge != Script::Other
        })
    };
    let mut replaced = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(name) {
        let (before, found) = rest.split_at(at);
        let after = &found[name.len()..];
        replaced.push_str(before);
        let kept = inside(replaced.chars().last(), name.chars().next())
            || inside(after.chars().next(), name.chars().last());
        replaced.push_str(if kept { name } else { "私" });
        rest = after;
    }
    replaced + rest
}

/// How the captions write the host's name: a word introduced as "I am X" that the channel's name
/// holds, or reads the same as part of it. The model only reads the words aloud.
fn host(
    model: &mut impl Model,
    snapshot: &Snapshot,
    channel: &str,
    decoding: &Decoding,
) -> Result<Vec<String>> {
    let tokens: Vec<_> = (channel.split(|c: char| !c.is_alphanumeric()))
        .filter(|token| !token.is_empty())
        .collect();
    let (mut names, words): (Vec<_>, Vec<_>) = introduced(snapshot)
        .into_iter()
        .partition(|word| tokens.iter().any(|token| holds(token, word)));
    let latin: Vec<_> = (tokens.iter())
        .map(|token| sound(token))
        .filter(|token| token.len() >= 3)
        .collect();
    if names.is_empty() && !words.is_empty() && !latin.is_empty() {
        let readings = readings(model, &words[..words.len().min(WORDS)], decoding)?;
        names = (words.into_iter())
            .filter(|word| readings.get(word).is_some_and(|read| same(read, &latin)))
            .collect();
    }
    let mut written: Vec<_> = (names.iter())
        .flat_map(|name| runs(name).into_iter().filter(|run| named(run)))
        .chain(names.iter().map(String::as_str))
        .map(str::to_owned)
        .collect();
    written.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then(a.cmp(b)));
    written.dedup();
    Ok(written)
}

/// Whether a word can be a name to replace. Short hiragana occurs inside other words.
fn named(word: &str) -> bool {
    if ORDINARY.contains(&word) {
        return false;
    }
    let hiragana = word.chars().all(|c| script(c) == Script::Hiragana);
    (if hiragana { 3 } else { 2 }..=12).contains(&word.chars().count())
}

/// Words introduced as "I am X" where the talk opens, each a whole clause.
fn introduced(snapshot: &Snapshot) -> Vec<String> {
    const COPULAS: [&str; 6] = [
        "と申します",
        "といいます",
        "でございます",
        "でした",
        "です",
        "だよ",
    ];
    let rows = || snapshot.passages.iter().flat_map(|passage| &passage.rows);
    let start = rows().next().map_or(0.0, |row| row.start);
    let mut words = Vec::new();
    for clause in rows()
        .take_while(|row| row.start < start + INTRO)
        .flat_map(|row| row.text.split(|c: char| !c.is_alphanumeric()))
    {
        let word = COPULAS
            .iter()
            .find_map(|copula| clause.strip_suffix(copula));
        if let Some(word) = word.filter(|word| named(word))
            && !words.iter().any(|known| known == word)
        {
            words.push(word.to_owned());
        }
    }
    words
}

/// The stretches of one script.
fn runs(word: &str) -> Vec<&str> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut previous = None;
    for (at, c) in word.char_indices() {
        if previous.is_some_and(|p| p != script(c)) {
            runs.push(&word[start..at]);
            start = at;
        }
        previous = Some(script(c));
    }
    runs.push(&word[start..]);
    runs
}

/// Whether a word of the channel's name is `word`, or is a surname in another script before it.
fn holds(token: &str, word: &str) -> bool {
    token.to_lowercase() == word.to_lowercase()
        || matches!(runs(token)[..], [_, given] if given == word)
}

/// The words' romaji. An unusable reply only leaves the host unknown.
fn readings(
    model: &mut impl Model,
    words: &[String],
    decoding: &Decoding,
) -> Result<BTreeMap<String, String>> {
    let words: BTreeSet<_> = words.iter().collect();
    let (prompt, schema) = (prompt::readings(&words), prompt::readings_schema(&words));
    match model.generate(&request(decoding, &prompt, &schema, READING_TOKENS)) {
        Ok(reply) => Ok(serde_json::from_value(reply).unwrap_or_default()),
        Err(Error::Rejected | Error::OutputLimit) => Ok(BTreeMap::new()),
        Err(error) => Err(error),
    }
}

/// Latin letters spelled one way across romanizations, empty for other scripts.
fn sound(text: &str) -> String {
    if !text.chars().all(|c| c.is_ascii_alphanumeric()) {
        return String::new();
    }
    [
        ("shi", "si"),
        ("sh", "sy"),
        ("chi", "ti"),
        ("ch", "ty"),
        ("tsu", "tu"),
        ("fu", "hu"),
        ("ji", "zi"),
        ("j", "zy"),
        ("l", "r"),
        ("v", "b"),
        ("c", "k"),
        ("ou", "o"),
        ("uu", "u"),
    ]
    .iter()
    .fold(text.to_lowercase(), |text, (from, to)| {
        text.replace(from, to)
    })
}

/// Whether a reading is a word of the channel's name, or two neighbours in either order. A long
/// word can differ by one letter, as the model misreads rare names.
fn same(reading: &str, tokens: &[String]) -> bool {
    let reading = sound(reading);
    let one = tokens.iter().any(|token| {
        reading == *token
            || (token.len() >= 5 && reading.len() >= 5 && distance(&reading, token) < 2)
    });
    one || tokens.windows(2).any(|pair| {
        reading == format!("{}{}", pair[0], pair[1]) || reading == format!("{}{}", pair[1], pair[0])
    })
}

/// Levenshtein distance.
fn distance(a: &str, b: &str) -> usize {
    let mut row: Vec<_> = (0..=b.len()).collect();
    for (i, a) in a.bytes().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, b) in b.bytes().enumerate() {
            let replaced = diagonal + usize::from(a != b);
            diagonal = row[j + 1];
            row[j + 1] = replaced.min(row[j] + 1).min(row[j + 1] + 1);
        }
    }
    row[b.len()]
}
