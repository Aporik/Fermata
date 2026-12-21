//! Pass 1: one heading and one cited Korean paragraph per talk segment.

use std::collections::HashMap;
use std::ops::Range;

use serde::Deserialize;
use serde_json::Value;

use super::broadcast::Context;
use super::{
    DECODING, Note, Progress, Reason, Rejected, Rejections, Result, ask, fit, fits, idle, label,
    mentions, named, prompt, vague,
};
use crate::archive::summary::{Passage, Segment, Sentence};
use crate::language::{Error, Model};

/// At most this many sentences per segment.
pub const MAX_SENTENCES: usize = 10;
/// At most this many keywords make a heading.
pub(super) const MAX_KEYWORDS: usize = 2;
/// A segment gets one sentence for each started group of this many letters.
const LETTERS_PER_SENTENCE: usize = 75;
/// A line keeps taking rows below this many letters, across pauses of at most this many seconds.
const LINE_LETTERS: usize = 30;
const LINE_PAUSE: f64 = 1.5;
/// Sentences sharing a cited row and at least this much wording are counted for review.
const SAME_WORDING: f64 = 0.5;

/// Consecutive rows the prompt shows under one number. Captions break inside a phrase, so a
/// line reads better than its rows.
pub(super) struct Line {
    rows: Range<usize>,
    pub text: String,
}

/// A passage as one prompt shows it.
pub(super) struct Part<'a> {
    passage: &'a Passage,
    pub lines: Vec<Line>,
}

impl<'a> Part<'a> {
    pub fn new(context: &Context, passage: &'a Passage) -> Self {
        let mut lines: Vec<Line> = Vec::new();
        let mut end = f64::NEG_INFINITY;
        for (i, row) in passage.rows.iter().enumerate() {
            let joined = lines.last_mut().filter(|line| {
                letters(&line.text).len() < LINE_LETTERS
                    && row.start - end <= LINE_PAUSE
                    && passage.cites(line.rows.start..i + 1)
            });
            if let Some(line) = joined {
                if line.text.ends_with(char::is_alphanumeric) {
                    line.text.push(' ');
                }
                line.text.push_str(&row.text);
                line.rows.end = i + 1;
                end = end.max(row.end);
            } else {
                lines.push(Line {
                    rows: i..i + 1,
                    text: row.text.clone(),
                });
                end = row.end;
            }
        }
        for line in &mut lines {
            line.text = context.read(&line.text);
        }
        Self { passage, lines }
    }

    /// The minute of the broadcast the part starts at.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a broadcast lasts minutes"
    )]
    pub fn minute(&self) -> u64 {
        let start = self.passage.bounds().map_or(0.0, |(start, _)| start);
        (start / 60.0).round().max(0.0) as u64
    }

    /// How many sentences the part can have, by how much it says.
    pub fn quota(&self) -> usize {
        let letters: usize = (self.passage.rows.iter())
            .map(|row| letters(&row.text).len())
            .sum();
        letters
            .div_ceil(LETTERS_PER_SENTENCE)
            .clamp(1, MAX_SENTENCES)
    }

    /// The rows of the one-based lines from `first` to `last`.
    fn rows(&self, first: usize, last: usize) -> Range<usize> {
        self.lines[first - 1].rows.start..self.lines[last - 1].rows.end
    }

    /// The last line that line `first` can cite through within 60 seconds. A line longer than
    /// 60 seconds never enters a part, so it is at least `first`.
    pub fn through(&self, first: usize) -> usize {
        (first..=self.lines.len())
            .take_while(|&last| self.passage.cites(self.rows(first, last)))
            .last()
            .unwrap_or(first)
    }
}

/// Splits a passage where one prompt, with its retry and the whole output, cannot hold the
/// rest. Fails when even one row cannot fit.
pub(super) fn plan(
    model: &mut impl Model,
    context: &Context,
    passages: &[Passage],
) -> Result<Vec<Passage>> {
    let mut parts = Vec::new();
    for passage in passages {
        let part = |rows: &[_]| Passage {
            version: passage.version,
            rows: rows.to_vec(),
        };
        let mut rows = passage.rows.as_slice();
        while !rows.is_empty() {
            let count = fit(rows.len(), |n| {
                let passage = part(&rows[..n]);
                let part = Part::new(context, &passage);
                let prompts = [
                    prompt::talk(context, &part, None),
                    prompt::talk_worst(context, &part),
                ];
                fits(model, &prompts, DECODING.segment_tokens)
            })?;
            if count == 0 {
                return Err(Error::InvalidInput);
            }
            let (fitting, rest) = rows.split_at(count);
            parts.push(part(fitting));
            rows = rest;
        }
    }
    Ok(parts)
}

pub(super) fn write(
    model: &mut impl Model,
    context: &Context,
    passage: &Passage,
    id: usize,
    progress: &mut impl FnMut(Progress),
) -> Result<Segment> {
    let (start, end) = passage.bounds().ok_or(Error::InvalidInput)?;
    let part = Part::new(context, passage);
    let schema = prompt::talk_schema(&part);
    let (keywords, proposed) = ask(
        model,
        |notes| prompt::talk(context, &part, notes),
        &schema,
        DECODING.segment_tokens,
        progress,
        |value| validate(value, &part),
    )?;
    let (mut sentences, duplicates) = deduplicate(proposed);
    let filler = discard(&mut sentences, 1, |sentence| idle(&sentence.text));
    sentences.sort_by(|a, b| a.evidence.start.total_cmp(&b.evidence.start));
    progress(Progress::Segment {
        sentences: sentences.len(),
        duplicates,
        near_duplicates: near_duplicates(&sentences),
        filler,
    });
    Ok(Segment {
        id,
        start,
        end,
        heading: heading(&keywords, &sentences),
        sentences,
    })
}

/// The keywords the paragraph mentions, without those that fit any broadcast. The first keyword
/// stands in when none remains.
fn heading(keywords: &[String], sentences: &[Sentence]) -> String {
    let mut told: Vec<&str> = (keywords.iter().map(String::as_str))
        .filter(|word| !vague(word) && sentences.iter().any(|s| mentions(&s.text, word)))
        .collect();
    told.dedup_by_key(|word| letters(word));
    if told.is_empty() {
        told.extend(keywords.first().map(String::as_str));
    }
    told.join(", ")
}

/// Drops items from the last that `unwanted` names while more than `least` remain. Returns how
/// many went.
pub(super) fn discard<T>(items: &mut Vec<T>, least: usize, unwanted: impl Fn(&T) -> bool) -> usize {
    let before = items.len();
    for i in (0..before).rev() {
        if items.len() > least && unwanted(&items[i]) {
            items.remove(i);
        }
    }
    before - items.len()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    sentences: Vec<Value>,
    keywords: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposed {
    text: String,
    first: usize,
    last: usize,
}

/// The whole reply passes or none of it does.
fn validate(
    value: &Value,
    part: &Part,
) -> std::result::Result<(Vec<String>, Vec<Sentence>), Rejected> {
    let mut counts = Rejections::default();
    let Some(Reply {
        sentences,
        keywords,
    }) = named(value)
    else {
        counts.shape = 1;
        return Err(counts.into());
    };
    if sentences.len() > part.quota() || keywords.len() > MAX_KEYWORDS {
        counts.excess = sentences.len() + keywords.len();
        return Err(counts.into());
    }
    if sentences.is_empty() || keywords.is_empty() {
        counts.shape = 1;
    }
    let mut notes = Vec::new();
    let mut reject = |note: Note| {
        let (Note::Keywords(reason) | Note::Sentence(_, reason)) = note;
        counts.count(reason);
        notes.push(note);
    };
    let keywords: std::result::Result<Vec<_>, _> =
        keywords.iter().map(|word| label(word)).collect();
    let keywords = keywords.map_err(|reason| reject(Note::Keywords(reason)));
    let mut valid = Vec::new();
    for (i, value) in sentences.iter().enumerate() {
        match sentence(value, part) {
            Ok(sentence) => valid.push(sentence),
            Err(reason) => reject(Note::Sentence(i + 1, reason)),
        }
    }
    match keywords {
        Ok(keywords) if counts.total() == 0 => Ok((keywords, valid)),
        _ => Err(Rejected { counts, notes }),
    }
}

/// Copies the cited rows from the snapshot. Only the line numbers come from the model.
fn sentence(value: &Value, part: &Part) -> std::result::Result<Sentence, Reason> {
    let Proposed { text, first, last } = named(value).ok_or(Reason::Shape)?;
    let text = super::sentence(&text)?;
    let lines = 1..=part.lines.len();
    if !lines.contains(&first) || !lines.contains(&last) {
        return Err(Reason::Bounds);
    }
    if first > last {
        return Err(Reason::Reversed);
    }
    let evidence =
        (part.passage.evidence(part.rows(first, last))).ok_or_else(|| Reason::Overlong {
            first,
            through: part.through(first),
        })?;
    Ok(Sentence { text, evidence })
}

/// Letters and digits in lowercase, without spaces or punctuation.
pub(super) fn letters(text: &str) -> Vec<char> {
    (text.chars())
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Keeps the first of sentences with the same wording and rows. The same words on other rows
/// can be a separate event.
fn deduplicate(proposed: Vec<Sentence>) -> (Vec<Sentence>, usize) {
    let mut kept: Vec<Sentence> = Vec::new();
    let mut dropped = 0;
    for sentence in proposed {
        let repeated = kept.iter().any(|earlier| {
            earlier.evidence.rows == sentence.evidence.rows
                && letters(&earlier.text) == letters(&sentence.text)
        });
        if repeated {
            dropped += 1;
        } else {
            kept.push(sentence);
        }
    }
    (kept, dropped)
}

/// Sentences that share a row and nearly the same wording with an earlier one.
fn near_duplicates(sentences: &[Sentence]) -> usize {
    (sentences.iter().enumerate())
        .filter(|(i, sentence)| {
            sentences[..*i].iter().any(|earlier| {
                let rows = &sentence.evidence.rows;
                (earlier.evidence.rows.iter()).any(|row| rows.iter().any(|mine| mine.id == row.id))
                    && similarity(&earlier.text, &sentence.text) >= SAME_WORDING
            })
        })
        .count()
}

/// Dice coefficient of adjacent letter and digit pairs, ignoring case, spaces and
/// punctuation. Korean sentences differ in particles and endings, so whole words compare badly.
pub(super) fn similarity(a: &str, b: &str) -> f64 {
    fn pairs(text: &str) -> HashMap<(char, char), usize> {
        let letters = letters(text);
        let mut counts = HashMap::new();
        if let [only] = letters[..] {
            counts.insert((only, only), 1);
        }
        for pair in letters.windows(2) {
            *counts.entry((pair[0], pair[1])).or_insert(0) += 1;
        }
        counts
    }
    let (a, b) = (pairs(a), pairs(b));
    let total: usize = a.values().chain(b.values()).sum();
    if total == 0 {
        return 1.0;
    }
    let shared: usize = (a.iter())
        .map(|(pair, &n)| n.min(b.get(pair).copied().unwrap_or(0)))
        .sum();
    (2 * shared) as f64 / total as f64
}
