//! Pass 1: one heading and one cited Korean paragraph per talk segment.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use super::{
    DECODING, Note, Progress, Reason, Rejected, Rejections, Result, ask, fit, fits, named, prompt,
    text,
};
use crate::archive::summary::{Passage, Segment, Sentence};
use crate::language::{Error, Model};

/// At most this many sentences per segment.
pub const MAX_SENTENCES: usize = 12;
/// Sentences sharing a cited row and at least this much wording are counted for review.
const SAME_WORDING: f64 = 0.5;

/// Splits a passage where one prompt, with its retry and the whole output, cannot hold the
/// rest. Fails when even one row cannot fit.
pub(super) fn plan(model: &mut impl Model, passages: &[Passage]) -> Result<Vec<Passage>> {
    let mut parts = Vec::new();
    for passage in passages {
        let mut rows = passage.rows.as_slice();
        while !rows.is_empty() {
            let count = fit(rows.len(), |n| {
                let part = Passage {
                    version: passage.version,
                    rows: rows[..n].to_vec(),
                };
                let prompts = [prompt::talk(&part, None), prompt::talk_worst(&part)];
                fits(model, &prompts, DECODING.segment_tokens)
            })?;
            if count == 0 {
                return Err(Error::InvalidInput);
            }
            let (part, rest) = rows.split_at(count);
            parts.push(Passage {
                version: passage.version,
                rows: part.to_vec(),
            });
            rows = rest;
        }
    }
    Ok(parts)
}

pub(super) fn write(
    model: &mut impl Model,
    passage: &Passage,
    id: usize,
    progress: &mut impl FnMut(Progress),
) -> Result<Segment> {
    let (start, end) = passage.bounds().ok_or(Error::InvalidInput)?;
    let schema = prompt::talk_schema(passage);
    let (heading, proposed) = ask(
        model,
        |notes| prompt::talk(passage, notes),
        &schema,
        DECODING.segment_tokens,
        progress,
        |value| validate(value, passage),
    )?;
    let (sentences, duplicates) = deduplicate(proposed);
    progress(Progress::Segment {
        sentences: sentences.len(),
        duplicates,
        near_duplicates: near_duplicates(&sentences),
    });
    Ok(Segment {
        id,
        start,
        end,
        heading,
        sentences,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    heading: String,
    sentences: Vec<Value>,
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
    passage: &Passage,
) -> std::result::Result<(String, Vec<Sentence>), Rejected> {
    let mut counts = Rejections::default();
    let Some(Reply { heading, sentences }) = named(value) else {
        counts.shape = 1;
        return Err(counts.into());
    };
    if sentences.len() > MAX_SENTENCES {
        counts.excess = sentences.len();
        return Err(counts.into());
    }
    if sentences.is_empty() {
        counts.shape = 1;
    }
    let mut notes = Vec::new();
    let mut reject = |note: Note| {
        let (Note::Heading(reason) | Note::Sentence(_, reason)) = note;
        counts.count(reason);
        notes.push(note);
    };
    let heading = text(&heading).map_err(|reason| reject(Note::Heading(reason)));
    let mut valid = Vec::new();
    for (i, value) in sentences.iter().enumerate() {
        match sentence(value, passage) {
            Ok(sentence) => valid.push(sentence),
            Err(reason) => reject(Note::Sentence(i + 1, reason)),
        }
    }
    match heading {
        Ok(heading) if counts.total() == 0 => Ok((heading, valid)),
        _ => Err(Rejected { counts, notes }),
    }
}

/// Copies the cited rows from the snapshot. Only the row numbers come from the model.
fn sentence(value: &Value, passage: &Passage) -> std::result::Result<Sentence, Reason> {
    let Proposed { text, first, last } = named(value).ok_or(Reason::Shape)?;
    let text = super::text(&text)?;
    let rows = 1..=passage.rows.len();
    if !rows.contains(&first) || !rows.contains(&last) {
        return Err(Reason::Bounds);
    }
    if first > last {
        return Err(Reason::Reversed);
    }
    let evidence = (passage.evidence(first - 1..last)).ok_or_else(|| Reason::Overlong {
        first,
        through: through(passage, first),
    })?;
    Ok(Sentence { text, evidence })
}

/// The last row number that row `first` can cite through within 60 seconds. A row longer than
/// 60 seconds never enters a passage, so it is at least `first`.
pub(super) fn through(passage: &Passage, first: usize) -> usize {
    (first..=passage.rows.len())
        .take_while(|&last| passage.evidence(first - 1..last).is_some())
        .last()
        .unwrap_or(first)
}

/// Letters and digits in lowercase, without spaces or punctuation.
fn letters(text: &str) -> Vec<char> {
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
