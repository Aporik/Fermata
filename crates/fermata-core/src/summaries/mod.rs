//! Generate against one Archive snapshot. A runtime fallback calls [`generate`] again with
//! the same snapshot. Only the successful attempt gets a device and a creation time.

mod prompt;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

use crate::archive::summary::{self, Claim, Passage, Runtime, Snapshot, Summary};
use crate::language::{Error, Model, Request};

/// Start the language runtime with this context for both passes.
pub const CONTEXT_TOKENS: u32 = 8192;
const CLAIM_TOKENS: u32 = 512;
const MERGE_TOKENS: u32 = 512;
const CHUNK: usize = 120;
const OVERLAP: usize = 3;
const MAX_CLAIMS: usize = 4;
const BATCH: usize = 48;
pub const PROMPT_VERSION: u32 = 1;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Complete<'a> {
    snapshot: &'a Snapshot,
    claims: Vec<Claim>,
}

impl Complete<'_> {
    /// Pass this to [`crate::archive::Archive::save_summary`] with current sound measurements.
    /// That write rechecks the input, named source and all citations against the item.
    pub fn record(self, model: summary::Model, runtime: Runtime, created: Timestamp) -> Summary {
        Summary::new(
            self.snapshot,
            model,
            PROMPT_VERSION,
            DECODING,
            runtime,
            created,
            self.claims,
        )
    }
}

const DECODING: summary::Decoding = summary::Decoding {
    temperature: 0.0,
    top_k: 1,
    top_p: 1.0,
    seed: 42,
    context_tokens: CONTEXT_TOKENS,
    claim_tokens: CLAIM_TOKENS,
    merge_tokens: MERGE_TOKENS,
};

fn ask(model: &mut impl Model, prompt: &str, schema: &Value, output_tokens: u32) -> Result<Value> {
    model.generate(&Request {
        prompt,
        json_schema: schema,
        temperature: DECODING.temperature as f32,
        top_k: DECODING.top_k,
        top_p: DECODING.top_p as f32,
        seed: DECODING.seed,
        output_tokens,
    })
}

/// Try the usual size first. On overflow, search for a shorter prefix, always counting
/// the fully formatted prompt. The first new row must fit even if overlap has to shrink.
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

/// Only validated counts cross the progress boundary. Each completed chunk or merge
/// batch is a place for the acquisition worker to take priority.
#[derive(Clone, Copy, Debug)]
pub enum Progress {
    Chunk { accepted: usize, rejected: usize },
    Merging,
    Batch,
}

/// Run both passes on the passages returned by [`crate::archive::Archive::summary_snapshot`].
pub fn generate<'a>(snapshot: &'a Snapshot, model: &mut impl Model) -> Result<Complete<'a>> {
    generate_with_progress(snapshot, model, |_| {})
}

pub fn generate_with_progress<'a>(
    snapshot: &'a Snapshot,
    model: &mut impl Model,
    mut progress: impl FnMut(Progress),
) -> Result<Complete<'a>> {
    let mut candidates = Vec::new();
    for passage in &snapshot.passages {
        let mut next: usize = 0;
        while next < passage.rows.len() {
            let mut start = next.saturating_sub(OVERLAP);
            let end = loop {
                let rows = &passage.rows[start..];
                let count = fit(CHUNK.min(rows.len()), |n| {
                    for retry in [None, Some(&[][..])] {
                        let input = prompt::extract(&rows[..n], retry);
                        if model.tokens(&input)? > (CONTEXT_TOKENS - CLAIM_TOKENS) as usize {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                })?;
                if start + count > next {
                    break start + count;
                }
                if start == next {
                    return Err(Error::InvalidInput);
                }
                start += 1;
            };
            let (claims, rejected) = extract(model, passage, start, end)?;
            progress(Progress::Chunk {
                accepted: claims.len(),
                rejected,
            });
            candidates.extend(claims);
            next = end;
        }
    }
    progress(Progress::Merging);
    let claims = merge(model, &candidates, progress)?;
    if claims.is_empty() {
        return Err(Error::Rejected);
    }
    Ok(Complete { snapshot, claims })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposed {
    text: String,
    first: usize,
    last: usize,
}

fn validate(value: &Value, passage: &Passage, start: usize, end: usize) -> Option<Claim> {
    // Serde also accepts a positional array for a struct. Require named fields.
    value.as_object()?;
    let Proposed { text, first, last } = Proposed::deserialize(value).ok()?;
    if text.trim().is_empty() || first == 0 || first > last || last > end - start {
        return None;
    }
    let evidence = passage.evidence(start + (first - 1)..start + last)?;
    Some(Claim { text, evidence })
}

fn extract(
    model: &mut impl Model,
    passage: &Passage,
    start: usize,
    end: usize,
) -> Result<(Vec<Claim>, usize)> {
    let mut invalid = 0;
    let rows = &passage.rows[start..end];
    let mut claims = Vec::new();
    let mut rejected = Vec::new();
    for retry in [false, true] {
        let mut input = prompt::extract(rows, retry.then_some(&rejected));
        // Include failed proposals as data when they fit. The shorter retry was budgeted
        // with the original chunk, so no local row number ever changes.
        if !rejected.is_empty() && model.tokens(&input)? > (CONTEXT_TOKENS - CLAIM_TOKENS) as usize
        {
            input = prompt::extract(rows, Some(&[]));
        }
        let limit = if rejected.is_empty() {
            MAX_CLAIMS
        } else {
            rejected.len()
        };
        let schema = prompt::claims(rows.len(), limit);
        let values = match ask(model, &input, &schema, CLAIM_TOKENS) {
            Ok(Value::Array(values)) if values.len() <= limit => values,
            Ok(value) => {
                invalid += value.as_array().map_or(1, Vec::len);
                continue;
            }
            Err(Error::Rejected) => {
                invalid += 1;
                continue;
            }
            Err(error) => return Err(error),
        };
        rejected.clear();
        for value in values {
            if let Some(claim) = validate(&value, passage, start, end) {
                claims.push(claim);
            } else {
                invalid += 1;
                rejected.push(value);
            }
        }
        if rejected.is_empty() {
            break;
        }
    }
    Ok((claims, invalid))
}

fn merge(
    model: &mut impl Model,
    candidates: &[Claim],
    mut progress: impl FnMut(Progress),
) -> Result<Vec<Claim>> {
    let mut selected = Vec::new();
    let mut start = 0;
    while start < candidates.len() {
        let remaining = &candidates[start..];
        let count = fit(BATCH.min(remaining.len()), |n| {
            let input = prompt::select(start, &remaining[..n]);
            Ok(model.tokens(&input)? <= (CONTEXT_TOKENS - MERGE_TOKENS) as usize)
        })?;
        if count == 0 {
            return Err(Error::InvalidInput);
        }
        let input = prompt::select(start, &remaining[..count]);
        let schema = prompt::ids(start, count);
        let value = ask(model, &input, &schema, MERGE_TOKENS)?;
        let ids: Vec<usize> = serde_json::from_value(value).map_err(|_| Error::Rejected)?;
        let mut seen = BTreeSet::new();
        for id in ids {
            if id <= start || id > start + count || !seen.insert(id) {
                return Err(Error::Rejected);
            }
            selected.push(&candidates[id - 1]);
        }
        start += count;
        progress(Progress::Batch);
    }
    selected.sort_by(|a, b| a.evidence.start.total_cmp(&b.evidence.start));
    // Repeating a phrase later is a separate event. Collapse equal claims only where
    // their citations share a source row, including across merge batch boundaries.
    let mut cited = BTreeSet::new();
    let mut claims = Vec::new();
    for claim in selected {
        let keys = claim
            .evidence
            .rows
            .iter()
            .map(|row| (claim.text.trim(), row.id));
        if !keys.clone().any(|key| cited.contains(&key)) {
            cited.extend(keys);
            claims.push(claim.clone());
        }
    }
    Ok(claims)
}
