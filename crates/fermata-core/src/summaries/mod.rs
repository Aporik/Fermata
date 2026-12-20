//! Generate against one Archive snapshot. A runtime fallback calls [`generate`] again with
//! the same snapshot. Only the successful attempt gets a device and a creation time.

mod prompt;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::ops::AddAssign;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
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
pub const PROMPT_VERSION: u32 = 2;
/// Claims that share a cited row and at least this much wording state one fact.
const SAME_WORDING: f64 = 0.5;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Complete<'a> {
    snapshot: &'a Snapshot,
    claims: Vec<Claim>,
}

impl Complete<'_> {
    pub fn claims(&self) -> &[Claim] {
        &self.claims
    }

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

/// Why proposed claims were dropped or retried, counted across both extraction attempts.
/// Counts only, so diagnostics can keep them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejections {
    /// A reply that was not JSON or not an array. Counts the reply once.
    pub unparsed: usize,
    /// Every proposal in an array longer than the attempt allowed.
    pub excess: usize,
    /// A proposal that was not `{text, first, last}` with integer bounds.
    pub shape: usize,
    pub blank: usize,
    /// `first` after `last`.
    pub reversed: usize,
    /// `first` of 0 or `last` past the chunk.
    pub bounds: usize,
    /// More than [`summary::MAX_ROWS`] rows.
    pub overlong: usize,
}

impl Rejections {
    fn count(&mut self, reason: Reason) {
        *match reason {
            Reason::Shape => &mut self.shape,
            Reason::Blank => &mut self.blank,
            Reason::Reversed => &mut self.reversed,
            Reason::Bounds => &mut self.bounds,
            Reason::Overlong => &mut self.overlong,
        } += 1;
    }

    pub fn total(&self) -> usize {
        let Self {
            unparsed,
            excess,
            shape,
            blank,
            reversed,
            bounds,
            overlong,
        } = *self;
        unparsed + excess + shape + blank + reversed + bounds + overlong
    }
}

impl AddAssign for Rejections {
    fn add_assign(&mut self, other: Self) {
        self.unparsed += other.unparsed;
        self.excess += other.excess;
        self.shape += other.shape;
        self.blank += other.blank;
        self.reversed += other.reversed;
        self.bounds += other.bounds;
        self.overlong += other.overlong;
    }
}

/// Only validated counts cross the progress boundary. Each completed chunk or merge
/// batch is a place for the acquisition worker to take priority.
#[derive(Clone, Copy, Debug)]
pub enum Progress {
    Chunk {
        accepted: usize,
        rejections: Rejections,
    },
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
            let (claims, rejections) = extract(model, passage, start, end)?;
            progress(Progress::Chunk {
                accepted: claims.len(),
                rejections,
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

enum Reason {
    Shape,
    Blank,
    Reversed,
    Bounds,
    Overlong,
}

fn validate(
    value: &Value,
    passage: &Passage,
    start: usize,
    end: usize,
) -> std::result::Result<Claim, Reason> {
    // Serde also accepts a positional array for a struct. Require named fields.
    let proposed = value
        .as_object()
        .and_then(|_| Proposed::deserialize(value).ok());
    let Proposed { text, first, last } = proposed.ok_or(Reason::Shape)?;
    if text.trim().is_empty() {
        return Err(Reason::Blank);
    }
    if first == 0 || last > end - start {
        return Err(Reason::Bounds);
    }
    if first > last {
        return Err(Reason::Reversed);
    }
    if last - first >= summary::MAX_ROWS {
        return Err(Reason::Overlong);
    }
    let evidence = passage
        .evidence(start + (first - 1)..start + last)
        .ok_or(Reason::Bounds)?;
    Ok(Claim { text, evidence })
}

fn extract(
    model: &mut impl Model,
    passage: &Passage,
    start: usize,
    end: usize,
) -> Result<(Vec<Claim>, Rejections)> {
    let mut invalid = Rejections::default();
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
            Ok(Value::Array(values)) => {
                invalid.excess += values.len();
                continue;
            }
            Ok(_) | Err(Error::Rejected) => {
                invalid.unparsed += 1;
                continue;
            }
            Err(error) => return Err(error),
        };
        rejected.clear();
        for value in values {
            match validate(&value, passage, start, end) {
                Ok(claim) => claims.push(claim),
                Err(reason) => {
                    invalid.count(reason);
                    rejected.push(value);
                }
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
            selected.push(id - 1);
        }
        start += count;
        progress(Progress::Batch);
    }
    Ok(deduplicate(candidates, selected))
}

/// Sorts selected candidates by time, then by extraction order. A claim is dropped when an
/// earlier kept claim cites exactly its rows, or shares a row and says nearly the same thing,
/// including across chunk overlaps and merge batches. A phrase repeated on other rows is a
/// separate event and stays.
fn deduplicate(candidates: &[Claim], mut selected: Vec<usize>) -> Vec<Claim> {
    selected.sort_by(|&a, &b| {
        let (a_start, b_start) = (candidates[a].evidence.start, candidates[b].evidence.start);
        a_start.total_cmp(&b_start).then(a.cmp(&b))
    });
    let mut kept: Vec<&Claim> = Vec::new();
    for claim in selected.into_iter().map(|id| &candidates[id]) {
        let (rows, text) = (&claim.evidence.rows, &claim.text);
        let repeated = kept.iter().any(|earlier| {
            let cited = &earlier.evidence.rows;
            cited == rows
                || (cited
                    .iter()
                    .any(|row| rows.iter().any(|mine| mine.id == row.id))
                    && similarity(&earlier.text, text) >= SAME_WORDING)
        });
        if !repeated {
            kept.push(claim);
        }
    }
    kept.into_iter().cloned().collect()
}

/// Dice coefficient of adjacent letter and digit pairs, ignoring case, spaces and
/// punctuation. Korean claims differ in particles and endings, so whole words compare badly.
fn similarity(a: &str, b: &str) -> f64 {
    fn pairs(text: &str) -> HashMap<(char, char), usize> {
        let letters: Vec<char> = (text.chars())
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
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
