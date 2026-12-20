//! Pass 2: the overview and topics from the segments' headings and paragraphs alone. When
//! one prompt cannot hold them all, consecutive batches each get an overview, which later
//! requests combine.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::Value;

use super::{
    DECODING, Note, Progress, Rejected, Rejections, Result, ask, fit, fits, named, prompt, text,
};
use crate::archive::summary::{Segment, Topic};
use crate::language::{Error, Model};

pub(super) const MAX_TOPICS: usize = 8;
const OVERVIEW: std::ops::RangeInclusive<usize> = 2..=4;

/// An overview of consecutive segments, linking only their IDs.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    pub overview: Vec<String>,
    pub topics: Vec<Topic>,
}

pub(super) fn write(
    model: &mut impl Model,
    segments: &[Segment],
    progress: &mut impl FnMut(Progress),
) -> Result<(Vec<String>, Vec<Topic>)> {
    let parts: Vec<_> = (segments.iter())
        .map(|segment| {
            let paragraph: Vec<_> = segment.sentences.iter().map(|s| s.text.as_str()).collect();
            (segment.id, segment.heading.as_str(), paragraph.join(" "))
        })
        .collect();
    let mut drafts = Vec::new();
    let mut rest = parts.as_slice();
    while !rest.is_empty() {
        let count = fit(rest.len(), |n| {
            let prompts = [false, true].map(|retry| prompt::overview(&rest[..n], retry));
            fits(model, &prompts, DECODING.overview_tokens)
        })?;
        if count == 0 {
            return Err(Error::InvalidInput);
        }
        let (batch, later) = rest.split_at(count);
        let ids = batch.iter().map(|(id, ..)| *id).collect();
        let prompt = |notes: Option<&[Note]>| prompt::overview(batch, notes.is_some());
        drafts.push(request(model, prompt, &ids, progress)?);
        rest = later;
    }
    while drafts.len() > 1 {
        drafts = reduce(model, &drafts, progress)?;
    }
    let Draft { overview, topics } = drafts.pop().ok_or(Error::InvalidInput)?;
    Ok((overview, topics))
}

/// Combines consecutive drafts in as few requests as fit. A draft that fits with no
/// neighbour passes through unchanged. Fails unless the count shrinks.
fn reduce(
    model: &mut impl Model,
    drafts: &[Draft],
    progress: &mut impl FnMut(Progress),
) -> Result<Vec<Draft>> {
    let mut combined = Vec::new();
    let mut rest = drafts;
    while let [first, later @ ..] = rest {
        let count = if later.is_empty() {
            1
        } else {
            fit(rest.len(), |n| {
                let prompts = [false, true].map(|retry| prompt::combine(&rest[..n], retry));
                fits(model, &prompts, DECODING.overview_tokens)
            })?
        };
        if count <= 1 {
            combined.push(first.clone());
            rest = later;
            continue;
        }
        let (batch, later) = rest.split_at(count);
        let ids = (batch.iter())
            .flat_map(|draft| &draft.topics)
            .flat_map(|topic| topic.segments.iter().copied())
            .collect();
        let prompt = |notes: Option<&[Note]>| prompt::combine(batch, notes.is_some());
        combined.push(request(model, prompt, &ids, progress)?);
        rest = later;
    }
    if combined.len() >= drafts.len() {
        return Err(Error::InvalidInput);
    }
    Ok(combined)
}

fn request(
    model: &mut impl Model,
    prompt: impl Fn(Option<&[Note]>) -> String,
    ids: &BTreeSet<usize>,
    progress: &mut impl FnMut(Progress),
) -> Result<Draft> {
    let schema = prompt::overview_schema(ids);
    let draft = ask(
        model,
        prompt,
        &schema,
        DECODING.overview_tokens,
        progress,
        |value| validate(value, ids),
    )?;
    progress(Progress::Batch);
    Ok(draft)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    overview: Vec<Value>,
    topics: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposed {
    label: String,
    segments: Vec<usize>,
}

/// The whole reply passes or none of it does. Fermata puts each topic's links in timeline
/// order, which is their ID order.
fn validate(value: &Value, ids: &BTreeSet<usize>) -> std::result::Result<Draft, Rejected> {
    let mut rejected = Rejections::default();
    let Some(Reply { overview, topics }) = named(value) else {
        rejected.shape = 1;
        return Err(rejected.into());
    };
    if overview.len() > *OVERVIEW.end() || topics.len() > MAX_TOPICS {
        rejected.excess = overview.len() + topics.len();
        return Err(rejected.into());
    }
    if overview.len() < *OVERVIEW.start() || topics.is_empty() {
        rejected.shape += 1;
    }
    let mut sentences = Vec::new();
    for sentence in &overview {
        match sentence.as_str().map(text) {
            Some(Ok(sentence)) => sentences.push(sentence),
            Some(Err(reason)) => rejected.count(reason),
            None => rejected.shape += 1,
        }
    }
    let mut labels = BTreeSet::new();
    let mut valid = Vec::new();
    for topic in &topics {
        let Some(Proposed { label, segments }) = named(topic) else {
            rejected.shape += 1;
            continue;
        };
        let label = match text(&label) {
            Ok(label) => label,
            Err(reason) => {
                rejected.count(reason);
                continue;
            }
        };
        let mut linked = BTreeSet::new();
        let links = segments
            .iter()
            .all(|id| ids.contains(id) && linked.insert(*id));
        if !links || linked.is_empty() || !labels.insert(label.clone()) {
            rejected.topic += 1;
            continue;
        }
        valid.push(Topic {
            label,
            segments: linked.into_iter().collect(),
        });
    }
    if rejected.total() > 0 {
        return Err(rejected.into());
    }
    Ok(Draft {
        overview: sentences,
        topics: valid,
    })
}
