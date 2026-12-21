//! Pass 2: the overview and topics from the segments' paragraphs alone. When one prompt cannot
//! hold them all, consecutive batches each get an overview and topics. Later requests combine the
//! overviews, and Fermata the topics.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::Value;

use super::broadcast::Context;
use super::{
    Progress, Rejected, Rejections, Result, ask, discard, fit, fits, idle, letters, mentions,
    named, prompt, sentence, vague,
};
use crate::archive::summary::{Segment, Topic};
use crate::language::{Error, Model};

const MAX_TOPICS: usize = 6;
pub(super) const OVERVIEW: std::ops::RangeInclusive<usize> = 2..=4;

/// How many topics an overview of this many segments can have.
pub(super) fn most_topics(segments: usize) -> usize {
    segments.min(MAX_TOPICS)
}

pub(super) fn write(
    model: &mut impl Model,
    context: &Context,
    segments: &[Segment],
    progress: &mut impl FnMut(Progress),
) -> Result<(Vec<String>, Vec<Topic>)> {
    let parts: Vec<_> = (segments.iter())
        .map(|segment| {
            let paragraph: Vec<_> = segment.sentences.iter().map(|s| s.text.as_str()).collect();
            (segment.id, paragraph.join(" "))
        })
        .collect();
    let mut overviews = Vec::new();
    let mut topics = Vec::new();
    let mut rest = parts.as_slice();
    while !rest.is_empty() {
        let count = fit(rest.len(), |n| {
            let prompts = [false, true].map(|retry| prompt::overview(context, &rest[..n], retry));
            fits(model, context, &prompts, context.decoding.overview_tokens)
        })?;
        if count == 0 {
            return Err(Error::InvalidInput);
        }
        let (batch, later) = rest.split_at(count);
        let ids = batch.iter().map(|(id, _)| *id).collect();
        let reply = ask(
            model,
            context,
            |notes| prompt::overview(context, batch, notes.is_some()),
            &prompt::overview_schema(&ids),
            context.decoding.overview_tokens,
            progress,
            |value| validate(value, &ids),
        )?;
        progress(Progress::Batch);
        overviews.push(telling(reply.0));
        topics.push(supported(reply.1, segments));
        rest = later;
    }
    while overviews.len() > 1 {
        overviews = reduce(model, context, &overviews, progress)?;
    }
    let overview = overviews.pop().ok_or(Error::InvalidInput)?;
    let topics = match &mut topics[..] {
        [only] => std::mem::take(only),
        batches => interleave(batches),
    };
    Ok((overview, topics))
}

/// Combines consecutive overviews in as few requests as fit. One that fits with no neighbour
/// passes through unchanged. Fails unless the count shrinks.
fn reduce(
    model: &mut impl Model,
    context: &Context,
    overviews: &[Vec<String>],
    progress: &mut impl FnMut(Progress),
) -> Result<Vec<Vec<String>>> {
    let mut combined = Vec::new();
    let mut rest = overviews;
    while let [first, later @ ..] = rest {
        let count = if later.is_empty() {
            1
        } else {
            fit(rest.len(), |n| {
                let prompts =
                    [false, true].map(|retry| prompt::combine(context, &rest[..n], retry));
                fits(model, context, &prompts, context.decoding.overview_tokens)
            })?
        };
        if count <= 1 {
            combined.push(first.clone());
            rest = later;
            continue;
        }
        let (batch, later) = rest.split_at(count);
        let overview = ask(
            model,
            context,
            |notes| prompt::combine(context, batch, notes.is_some()),
            &prompt::combine_schema(),
            context.decoding.overview_tokens,
            progress,
            validate_combined,
        )?;
        progress(Progress::Batch);
        combined.push(telling(overview));
        rest = later;
    }
    if combined.len() >= overviews.len() {
        return Err(Error::InvalidInput);
    }
    Ok(combined)
}

/// Topics of every batch, taking each batch's next in turn so each part of the broadcast keeps
/// some.
fn interleave(batches: &[Vec<Topic>]) -> Vec<Topic> {
    let most = batches.iter().map(Vec::len).max().unwrap_or(0);
    let turns = (0..most).flat_map(|turn| batches.iter().filter_map(move |batch| batch.get(turn)));
    let mut topics = join(turns.cloned());
    topics.truncate(MAX_TOPICS);
    topics.sort_by(|a, b| a.segments.cmp(&b.segments));
    topics
}

/// One topic per label, with the links of all.
fn join(topics: impl IntoIterator<Item = Topic>) -> Vec<Topic> {
    let mut joined: Vec<Topic> = Vec::new();
    for topic in topics {
        let same = |known: &&mut Topic| letters(&known.label) == letters(&topic.label);
        if let Some(known) = joined.iter_mut().find(same) {
            known.segments.extend(topic.segments);
            known.segments.sort_unstable();
            known.segments.dedup();
        } else {
            joined.push(topic);
        }
    }
    joined
}

/// Joins topics and keeps each link whose segment names the topic. Topics that no segment names
/// or that fit any broadcast go too, unless that leaves none.
fn supported(topics: Vec<Topic>, segments: &[Segment]) -> Vec<Topic> {
    let joined = join(topics);
    let named: Vec<_> = (joined.iter())
        .filter(|topic| !vague(&topic.label))
        .map(|topic| Topic {
            label: topic.label.clone(),
            segments: (topic.segments.iter().copied())
                .filter(|&id| {
                    (segments.iter().filter(|segment| segment.id == id))
                        .flat_map(|segment| &segment.sentences)
                        .any(|sentence| mentions(&sentence.text, &topic.label))
                })
                .collect(),
        })
        .filter(|topic| !topic.segments.is_empty())
        .collect();
    if named.is_empty() { joined } else { named }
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Combined {
    overview: Vec<Value>,
}

/// Drops sentences that say nothing while enough remain.
fn telling(mut overview: Vec<String>) -> Vec<String> {
    discard(&mut overview, *OVERVIEW.start(), |text| idle(text));
    overview
}

type Written = (Vec<String>, Vec<Topic>);

/// Counts each sentence that is not one, and once when there are too few.
fn sentences(proposed: &[Value], rejected: &mut Rejections) -> Vec<String> {
    if proposed.len() < *OVERVIEW.start() {
        rejected.shape += 1;
    }
    let mut sentences = Vec::new();
    for value in proposed {
        match value.as_str().map(sentence) {
            Some(Ok(sentence)) => sentences.push(sentence),
            Some(Err(reason)) => rejected.count(reason),
            None => rejected.shape += 1,
        }
    }
    sentences
}

fn validate_combined(value: &Value) -> std::result::Result<Vec<String>, Rejected<Vec<String>>> {
    let mut rejected = Rejections::default();
    let Some(Combined { overview }) = named(value) else {
        rejected.shape = 1;
        return Err(rejected.into());
    };
    if overview.len() > *OVERVIEW.end() {
        rejected.excess = overview.len();
        return Err(rejected.into());
    }
    let sentences = sentences(&overview, &mut rejected);
    if rejected.total() > 0 {
        return Err(Rejected {
            rest: (sentences.len() >= *OVERVIEW.start()).then(|| Box::new(sentences)),
            ..rejected.into()
        });
    }
    Ok(sentences)
}

/// Repairs follow. Fermata puts each topic's links in timeline order, which is their ID order.
fn validate(
    value: &Value,
    ids: &BTreeSet<usize>,
) -> std::result::Result<Written, Rejected<Written>> {
    let mut rejected = Rejections::default();
    let Some(Reply { overview, topics }) = named(value) else {
        rejected.shape = 1;
        return Err(rejected.into());
    };
    if overview.len() > *OVERVIEW.end() || topics.len() > most_topics(ids.len()) {
        rejected.excess = overview.len() + topics.len();
        return Err(rejected.into());
    }
    if topics.is_empty() {
        rejected.shape += 1;
    }
    let overview = sentences(&overview, &mut rejected);
    let mut valid = Vec::new();
    for topic in &topics {
        let Some(Proposed { label, segments }) = named(topic) else {
            rejected.shape += 1;
            continue;
        };
        let label = match super::label(&label) {
            Ok(label) => label,
            Err(reason) => {
                rejected.count(reason);
                continue;
            }
        };
        let linked: BTreeSet<_> = segments.into_iter().collect();
        if linked.is_empty() || !linked.is_subset(ids) {
            rejected.topic += 1;
            continue;
        }
        valid.push(Topic {
            label,
            segments: linked.into_iter().collect(),
        });
    }
    if rejected.total() > 0 {
        let enough = overview.len() >= *OVERVIEW.start() && !valid.is_empty();
        return Err(Rejected {
            rest: enough.then(|| Box::new((overview, valid))),
            ..rejected.into()
        });
    }
    Ok((overview, valid))
}
