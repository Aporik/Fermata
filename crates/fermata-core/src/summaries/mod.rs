//! Two passes against one Archive snapshot. Pass 1 writes a heading and a cited Korean
//! paragraph for each talk segment, and pass 2 the overview and topics from the paragraphs. A
//! runtime fallback calls [`generate`] again with the same snapshot. Only the successful
//! attempt gets a device and a creation time.

mod broadcast;
mod overview;
mod prompt;
mod talk;
#[cfg(test)]
mod tests;

use std::ops::AddAssign;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::archive::summary::{self, Content, Decoding, Snapshot};
use crate::language::{Error, Model};
use broadcast::Context;

/// Start the local runtime with this context for both passes.
pub const CONTEXT_TOKENS: u32 = 8192;
/// Every prompt and schema, and the rules that repair a valid reply.
pub const PROMPT_VERSION: u32 = 5;
/// How the local models run. A service behind an API has limits of its own.
pub const DECODING: summary::Decoding = summary::Decoding {
    temperature: Some(0.0),
    top_k: Some(1),
    top_p: Some(1.0),
    seed: Some(42),
    context_tokens: CONTEXT_TOKENS,
    segment_tokens: 1000,
    overview_tokens: 1000,
};

/// One segment, or one in this many, can stay original text before the summary fails.
const OMITTED_SHARE: usize = 10;

pub use broadcast::Broadcast;
pub use talk::MAX_SENTENCES;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Complete {
    /// The input with each passage that one prompt could not hold split between rows. Each of
    /// its passages is one segment, and the omitted ones stay original text, so save the record
    /// against this snapshot.
    pub snapshot: Snapshot,
    pub content: Content,
}

/// Why proposals were rejected, counted across every attempt. Counts only, so diagnostics can
/// keep them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejections {
    /// A reply that was not JSON. Counts the reply once.
    pub unparsed: usize,
    /// Every proposal in an array longer than the request allowed.
    pub excess: usize,
    /// A reply or proposal without the requested fields and types.
    pub shape: usize,
    /// A blank keyword, sentence, overview sentence or topic label.
    pub blank: usize,
    /// Such text with kana, or a sentence without a Korean letter, as when the model copies the
    /// Japanese.
    pub korean: usize,
    /// `first` after `last`.
    pub reversed: usize,
    /// A line number outside the segment.
    pub bounds: usize,
    /// A range of more than 60 seconds.
    pub overlong: usize,
    /// A topic linking no segment or a foreign one.
    pub topic: usize,
}

impl Rejections {
    pub fn total(&self) -> usize {
        let Self {
            unparsed,
            excess,
            shape,
            blank,
            korean,
            reversed,
            bounds,
            overlong,
            topic,
        } = *self;
        unparsed + excess + shape + blank + korean + reversed + bounds + overlong + topic
    }

    fn count(&mut self, reason: Reason) {
        *match reason {
            Reason::Shape => &mut self.shape,
            Reason::Blank => &mut self.blank,
            Reason::Korean => &mut self.korean,
            Reason::Reversed => &mut self.reversed,
            Reason::Bounds => &mut self.bounds,
            Reason::Overlong { .. } => &mut self.overlong,
        } += 1;
    }
}

/// Why one proposal was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    Shape,
    Blank,
    Korean,
    Reversed,
    Bounds,
    /// More than 60 seconds from line `first`, where the range through line `through` fits.
    Overlong {
        first: usize,
        through: usize,
    },
}

impl AddAssign for Rejections {
    fn add_assign(&mut self, other: Self) {
        self.unparsed += other.unparsed;
        self.excess += other.excess;
        self.shape += other.shape;
        self.blank += other.blank;
        self.korean += other.korean;
        self.reversed += other.reversed;
        self.bounds += other.bounds;
        self.overlong += other.overlong;
        self.topic += other.topic;
    }
}

/// Only validated counts cross the progress boundary. Each completed segment or overview
/// request is a place for the acquisition worker to take priority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Pass 1 writes this many segments.
    Planned(usize),
    /// An invalid reply, counted before its retry or the failure.
    Rejected(Rejections),
    Segment {
        sentences: usize,
        /// Later sentences dropped for repeating an earlier one's wording and rows.
        duplicates: usize,
        /// Kept sentences sharing a row and most wording with an earlier one.
        near_duplicates: usize,
        /// Sentences dropped for saying nothing about the broadcast.
        filler: usize,
    },
    /// No sentence about this segment passed, so it stays original text.
    Omitted,
    /// Pass 2 starts.
    Overview,
    /// One overview request passed.
    Batch,
}

/// Run both passes on the passages returned by [`crate::archive::Archive::summary_snapshot`].
/// `broadcast` changes only the prompts, not what makes a summary stale. Save `decoding` with
/// the record.
pub fn generate(
    snapshot: &Snapshot,
    broadcast: Broadcast<'_>,
    decoding: &Decoding,
    model: &mut impl Model,
    mut progress: impl FnMut(Progress),
) -> Result<Complete> {
    if snapshot.passages.is_empty() {
        return Err(Error::InvalidInput);
    }
    let context = Context::new(model, snapshot, broadcast, decoding)?;
    let passages = talk::plan(model, &context, &snapshot.passages)?;
    progress(Progress::Planned(passages.len()));
    let most_omitted = (passages.len() / OMITTED_SHARE).max(1);
    let mut segments = Vec::with_capacity(passages.len());
    let (mut told, mut omitted) = (Vec::with_capacity(passages.len()), Vec::new());
    for passage in passages {
        match talk::write(model, &context, &passage, segments.len() + 1, &mut progress) {
            Ok(segment) => {
                segments.push(segment);
                told.push(passage);
            }
            Err(Error::Rejected) if omitted.len() < most_omitted => {
                progress(Progress::Omitted);
                omitted.push(passage);
            }
            Err(error) => return Err(error),
        }
    }
    if segments.is_empty() {
        return Err(Error::Rejected);
    }
    progress(Progress::Overview);
    let (overview, topics) = overview::write(model, &context, &segments, &mut progress)?;
    Ok(Complete {
        snapshot: Snapshot {
            passages: told,
            omitted,
            ..snapshot.clone()
        },
        content: Content {
            overview,
            topics,
            segments,
        },
    })
}

/// A prompt with a one-line answer and the widest schema a run sends, to learn what a service
/// accepts. Holds nothing of any broadcast.
pub fn probe() -> (String, Value) {
    let answer =
        r#"{"sentences":[{"first":1,"last":1,"text":"연결을 확인했습니다."}],"keywords":["연결"]}"#;
    (
        format!("Reply with exactly this JSON and nothing else:\n{answer}"),
        prompt::widest_schema(),
    )
}

/// Whether each prompt leaves room for the whole output budget. Pass the first prompt and the
/// longest retry.
fn fits(
    model: &mut impl Model,
    context: &Context,
    prompts: &[String],
    output: u32,
) -> Result<bool> {
    for prompt in prompts {
        if model.tokens(prompt)? + output as usize > context.decoding.context_tokens as usize {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The largest count up to `max` that fits, 0 when even one does not.
fn fit(max: usize, mut fits: impl FnMut(usize) -> Result<bool>) -> Result<usize> {
    if fits(max)? {
        return Ok(max);
    }
    let (mut low, mut high) = (0, max);
    while low + 1 < high {
        let mid = low.midpoint(high);
        if fits(mid)? {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(low)
}

/// A rejected reply: what diagnostics count, what the retry names and what still passes.
struct Rejected<T> {
    counts: Rejections,
    notes: Vec<Note>,
    rest: Option<Box<T>>,
}

impl<T> From<Rejections> for Rejected<T> {
    fn from(counts: Rejections) -> Self {
        Self {
            counts,
            notes: Vec::new(),
            rest: None,
        }
    }
}

/// One rejected part of a pass 1 reply, which the retry names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Note {
    Keywords(Reason),
    /// The one-based sentence.
    Sentence(usize, Reason),
}

/// Asks once, and once more with the same data and numbering when the reply breaks a rule.
/// `prompt` gives the retry what was wrong. When the retry breaks one too, what passes of it
/// stands. Any other failure, including an output limit, ends the job.
fn ask<T>(
    model: &mut impl Model,
    context: &Context,
    prompt: impl Fn(Option<&[Note]>) -> String,
    schema: &Value,
    output_tokens: u32,
    progress: &mut impl FnMut(Progress),
    validate: impl Fn(&Value) -> std::result::Result<T, Rejected<T>>,
) -> Result<T> {
    let mut notes = None;
    let mut rest = None;
    for _ in 0..2 {
        let prompt = prompt(notes.as_deref());
        let reply = model.generate(&context.request(&prompt, schema, output_tokens));
        let rejected = match reply {
            Ok(value) => match validate(&value) {
                Ok(valid) => return Ok(valid),
                Err(rejected) => rejected,
            },
            Err(Error::Rejected) => Rejected::from(Rejections {
                unparsed: 1,
                ..Rejections::default()
            }),
            Err(error) => return Err(error),
        };
        progress(Progress::Rejected(rejected.counts));
        notes = Some(rejected.notes);
        rest = rejected.rest;
    }
    rest.map(|rest| *rest).ok_or(Error::Rejected)
}

/// Serde also accepts a positional array for a struct. Require named fields.
fn named<T: for<'de> Deserialize<'de>>(value: &Value) -> Option<T> {
    value.as_object().and_then(|_| T::deserialize(value).ok())
}

/// Nonblank text without kana or surrounding space. A name can be all Latin.
fn label(value: &str) -> std::result::Result<String, Reason> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(Reason::Blank)
    } else if trimmed.chars().any(|c| ('ぁ'..='ヿ').contains(&c)) {
        Err(Reason::Korean)
    } else {
        Ok(trimmed.to_owned())
    }
}

/// [`label`] with a Korean letter, and without the host as its subject, which goes unsaid.
fn sentence(value: &str) -> std::result::Result<String, Reason> {
    let text = label(value)?;
    let host = ["진행자는 ", "진행자가 "];
    let text =
        (host.iter().find_map(|host| text.strip_prefix(host))).map_or(&*text, str::trim_start);
    if text.chars().any(|c| ('가'..='힣').contains(&c)) {
        Ok(text.to_owned())
    } else {
        Err(Reason::Korean)
    }
}

/// Whether text holds a word of the label in any case, ignoring single letters beside longer
/// words.
fn mentions(text: &str, label: &str) -> bool {
    let (text, label) = (text.to_lowercase(), label.to_lowercase());
    let words: Vec<_> = (label.split(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect();
    let long = |word: &str| word.chars().nth(1).is_some();
    let any = !words.iter().any(|word| long(word));
    (words.iter()).any(|word| (any || long(word)) && text.contains(word))
}

/// Letters and digits in lowercase, without spaces or punctuation.
fn letters(text: &str) -> Vec<char> {
    (text.chars())
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Drops items from the last that `unwanted` names while more than `least` remain. Returns how
/// many went.
fn discard<T>(items: &mut Vec<T>, least: usize, unwanted: impl Fn(&T) -> bool) -> usize {
    let before = items.len();
    for i in (0..before).rev() {
        if items.len() > least && unwanted(&items[i]) {
            items.remove(i);
        }
    }
    before - items.len()
}

/// Whether a keyword or topic fits any broadcast.
fn vague(label: &str) -> bool {
    const VAGUE: [&str; 12] = [
        "방송",
        "라이브",
        "노래",
        "시청자",
        "반응",
        "감사",
        "인사",
        "진행",
        "시작",
        "종료",
        "마무리",
        "이야기",
    ];
    label.split_whitespace().all(|word| VAGUE.contains(&word))
}

/// Whether a sentence breaks off or changes register, or is short and only says that someone
/// spoke, greeted or thanked.
fn idle(sentence: &str) -> bool {
    /// Verbs that end such a sentence after these words.
    const IDLE: [(&[&str], &[&str]); 5] = [
        (
            &["전했습니다", "표했습니다", "표현했습니다", "나타냈습니다"],
            &["인사를", "감사를", "감사함을", "고마움을", "마음을"],
        ),
        (
            &[
                "이야기했습니다",
                "언급했습니다",
                "말했습니다",
                "설명했습니다",
            ],
            &["에 대해", "에 대해서"],
        ),
        (&["나누었습니다", "나눴습니다"], &["이야기를", "대화를"]),
        (&["보였습니다"], &["반응을", "모습을"]),
        (
            &["있었습니다", "나왔습니다", "오갔습니다", "이어졌습니다"],
            &["언급이", "이야기가", "질문이", "대화가", "반응이", "내용이"],
        ),
    ];
    const SHORT: usize = 35;
    let sentence = sentence.trim_end_matches(['.', ' ']);
    if !sentence.ends_with("니다") {
        return true;
    }
    if letters(sentence).len() > SHORT {
        return false;
    }
    let (before, verb) = sentence.rsplit_once(' ').unwrap_or(("", sentence));
    let spoke = (IDLE.iter())
        .any(|(verbs, words)| verbs.contains(&verb) && words.iter().any(|w| before.ends_with(w)));
    spoke || verb == "인사했습니다"
}
