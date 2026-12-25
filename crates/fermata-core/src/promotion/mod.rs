//! Compares a later version of a live broadcast with its representative by sound.
//!
//! [`Comparator::compare`] decodes both sides to low-rate mono audio through ffmpeg, aligns the
//! candidate to the broadcast clock that the representative's maps give, and reports what the
//! candidate lacks. Anchors from the whole representative propose offsets, and only offsets that
//! several anchors agree on are considered. A path through them keeps its offset until the sound
//! proves a change, so a song that repeats matches where it plays, and only a real change of
//! order is a reorder. Every sounding second is then checked where the path placed it. The
//! verdict leans to [`Verdict::Uncertain`] whenever the evidence is thin. It discards nothing.
//! Promotion decides what to keep from the result.

mod align;
mod anchors;
mod audio;
mod decide;
mod defects;
mod excerpt;
mod gate;
mod join;
mod progress;
mod reference;
mod replay;
mod run;
mod sound;
mod switch;
mod versions;
pub mod watch;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use crate::archive::DefectKind;
use crate::archive::Span;
use crate::import::Cancel;
use crate::process::bundled;
use audio::{DecodeError, FPS, Track};
pub use gate::{Gate, Held, busy, ready};
pub use join::{Awaiting, awaits, drop_saves, gets_media};
pub(crate) use join::{begin_after_capture, join};
pub use progress::{
    Check, Failures, Height, Lack, MAX_SAVE_FAILURES, Method, Outcome, Pending, Plan, Progress,
    Seen, SettleReason, Settled, Stage,
};
use reference::Reference;
pub(crate) use run::settle_deleted;
pub use run::{
    Activity, Error, Observed, Promoter, SaveError, Saver, begin, follows_capture, observe, resume,
    settle_now,
};
pub use watch::{Probe, Watch};

/// A candidate may be this many seconds shorter than the recorded audio, with overlap between
/// parts counted once. A longer candidate is never penalized.
pub const SHORTER_TOLERANCE: f64 = 5.0;
/// The shortest comparison time limit. Otherwise it is [`TIME_SHARE`] of the broadcast.
pub const MIN_TIME_LIMIT: Duration = Duration::from_secs(60);
pub const TIME_SHARE: f64 = 0.02;
/// The least share of compared sound that must match before defects are believed.
pub const MIN_MATCH_RATE: f64 = 0.8;
/// Maps may reach this many seconds past what the decoded files and the candidate can hold.
const MAP_SLACK: f64 = 3600.0;

/// Decodes and compares versions with the bundled ffmpeg, and cuts excerpts with it and ffprobe.
#[derive(Clone, Debug)]
pub struct Comparator {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

/// One file of the representative and where its time falls on the broadcast clock.
#[derive(Clone, Copy, Debug)]
pub struct Part<'a> {
    pub path: &'a Path,
    pub map: &'a [Span],
}

/// What a comparison found. Ranges are broadcast seconds.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Comparison {
    pub verdict: Verdict,
    /// How the verdict was reached.
    pub method: Method,
    /// Why the verdict is not [`Verdict::Equivalent`], besides the defects.
    pub reasons: Vec<Reason>,
    /// What the candidate lacks or holds out of order, sorted by start.
    pub defects: Vec<Defect>,
    /// The candidate's map to broadcast time. Empty when it could not be aligned.
    pub map: Vec<Span>,
    pub coverage: Coverage,
    /// Seconds of the candidate's audible sound that the comparison neither matched nor names,
    /// so that only the candidate may hold it. A candidate with this much is never discarded.
    pub unmatched: f64,
    /// The share of compared five-second blocks whose sound matched, when any were compared.
    pub match_rate: Option<f64>,
    /// Seconds the representative recorded, with overlap between parts counted once.
    pub recorded: f64,
    /// Seconds of the candidate file.
    pub candidate_length: f64,
    /// Time spent decoding, and in total.
    pub decoding: Duration,
    pub elapsed: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// The candidate holds every audible second of the representative, in order.
    Equivalent,
    /// The candidate lacks the defect ranges or holds them out of order, and matches elsewhere.
    Defects,
    /// The comparison cannot tell. Keep both whole.
    Uncertain,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Reason {
    /// The candidate is shorter than the recorded audio by more than [`SHORTER_TOLERANCE`].
    Shorter {
        by: f64,
    },
    /// Too little of the compared sound matched.
    LowMatch {
        rate: f64,
    },
    /// The representative has no audible sound to compare.
    NoSound,
    /// No offset found agreement between enough anchors.
    NoAlignment,
    /// The candidate holds this many seconds of audible sound in one stretch that the alignment
    /// could not place, where it would fall among the representative's parts.
    Unaligned {
        seconds: f64,
    },
    /// The representative's maps reach far past what its files and the candidate hold.
    Unplaced,
    Decode {
        path: PathBuf,
        message: String,
    },
    /// The comparison ran past its limit and stopped.
    TimeLimit {
        limit: f64,
    },
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Defect {
    pub kind: DefectKind,
    pub start: f64,
    pub end: f64,
}

impl Defect {
    pub fn range(self) -> Range {
        Range {
            start: self.start,
            end: self.end,
        }
    }
}

/// Broadcast ranges that each side holds, sorted and disjoint.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Coverage {
    /// Where the representative's parts are, except where they are inaudible and the candidate
    /// sounds.
    pub representative: Vec<Range>,
    /// Where the candidate's map places it, except where it is silent and the representative is
    /// not. Its mismatched sound counts, since only it holds that sound.
    pub candidate: Vec<Range>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub start: f64,
    pub end: f64,
}

impl Range {
    pub fn length(self) -> f64 {
        self.end - self.start
    }
}

/// Seconds in disjoint ranges.
pub fn seconds(ranges: &[Range]) -> f64 {
    ranges.iter().map(|range| range.length()).sum()
}

impl Comparator {
    /// Finds the bundled `ffmpeg` and `ffprobe` in `folder`. Never looks in `PATH`.
    pub fn in_folder(folder: &Path) -> Option<Self> {
        Some(Self {
            ffmpeg: bundled(folder, "ffmpeg")?,
            ffprobe: bundled(folder, "ffprobe")?,
        })
    }

    pub(crate) fn new(ffmpeg: PathBuf, ffprobe: PathBuf) -> Self {
        Self { ffmpeg, ffprobe }
    }

    /// Compares `candidate` with the representative's parts. Stops at the time limit or when
    /// `cancel` is set, with [`Verdict::Uncertain`].
    pub fn compare(
        &self,
        representative: &[Part],
        candidate: &Path,
        cancel: &Cancel,
    ) -> Comparison {
        self.compare_within(representative, candidate, cancel, false, None)
    }

    /// Compares the post-live replay with the recording's parts. Proves it by broadcast time
    /// when it can, as [`Method::Broadcast`], and otherwise compares it as [`Self::compare`] does.
    pub fn prove_replay(
        &self,
        representative: &[Part],
        candidate: &Path,
        cancel: &Cancel,
    ) -> Comparison {
        self.compare_within(representative, candidate, cancel, true, None)
    }

    fn compare_within(
        &self,
        representative: &[Part],
        candidate: &Path,
        cancel: &Cancel,
        replay: bool,
        limit: Option<Duration>,
    ) -> Comparison {
        let budget = Budget::new(limit, representative.len(), cancel);
        let decoded = self.decode_all(representative, candidate, &budget);
        let decoding = budget.start.elapsed();
        let mut comparison = Comparison {
            verdict: Verdict::Uncertain,
            method: Method::Alignment,
            reasons: Vec::new(),
            defects: Vec::new(),
            map: Vec::new(),
            coverage: Coverage::default(),
            unmatched: 0.0,
            match_rate: None,
            recorded: 0.0,
            candidate_length: 0.0,
            decoding,
            elapsed: decoding,
        };
        match decoded {
            Ok((parts, track)) => {
                let maps: Vec<_> = representative.iter().map(|part| part.map).collect();
                let limit = track.length() + parts.iter().map(Track::length).sum::<f64>();
                comparison.candidate_length = track.length();
                match Reference::new(&parts, &maps, limit + MAP_SLACK) {
                    None => comparison.reasons.push(Reason::Unplaced),
                    Some(reference) => {
                        drop(parts);
                        comparison.recorded = reference.recorded();
                        comparison.coverage.representative = reference.ranges();
                        if replay && replay::proves(&reference, &track) {
                            comparison.method = Method::Broadcast;
                            comparison.verdict = Verdict::Equivalent;
                            comparison.map = replay::map(&track);
                            comparison.coverage.candidate = vec![Range {
                                start: 0.0,
                                end: track.length(),
                            }];
                        } else {
                            judge(&reference, &track, &budget, &mut comparison);
                        }
                    }
                }
            }
            Err(reason) => comparison.reasons.push(reason),
        }
        comparison.elapsed = budget.start.elapsed();
        comparison
    }

    /// Decodes every part and the candidate at once.
    fn decode_all(
        &self,
        representative: &[Part],
        candidate: &Path,
        budget: &Budget,
    ) -> Result<(Vec<Track>, Track), Reason> {
        let decode = |path: &Path, progress: &dyn Fn(f64)| {
            audio::decode(&self.ffmpeg, path, budget, progress).map_err(|error| {
                // Stops the other decodes, which have nothing left to compare with.
                budget.stopped.store(true, Ordering::Relaxed);
                (path.to_owned(), error)
            })
        };
        let (parts, candidate) = thread::scope(|scope| {
            let parts: Vec<_> = (representative.iter().zip(&budget.parts))
                .map(|(part, decoded)| {
                    scope.spawn(move || decode(part.path, &|seconds| store(decoded, seconds)))
                })
                .collect();
            let candidate = decode(candidate, &|seconds| store(&budget.candidate, seconds));
            let parts: Vec<_> = parts
                .into_iter()
                .map(|part| part.join().expect("a decode does not panic"))
                .collect();
            (parts, candidate)
        });
        let mut tracks = Vec::with_capacity(parts.len());
        let mut failure = None;
        for result in parts.into_iter().chain([candidate]) {
            match result {
                Ok(track) => tracks.push(track),
                Err((path, DecodeError::Failed(message))) => {
                    failure.get_or_insert(Reason::Decode { path, message });
                }
                Err((_, DecodeError::Stopped)) => {}
            }
        }
        if budget.cancel.is_cancelled() {
            return Err(Reason::Cancelled);
        }
        if let Some(reason) = failure {
            return Err(reason);
        }
        if tracks.len() <= representative.len() {
            return Err(budget.reason());
        }
        let candidate = tracks.pop().expect("the candidate decoded");
        Ok((tracks, candidate))
    }
}

fn judge(reference: &Reference, track: &Track, budget: &Budget, comparison: &mut Comparison) {
    if !(0..reference.len()).any(|frame| reference.audible(frame)) {
        comparison.reasons.push(Reason::NoSound);
        return;
    }
    let Some(alignment) = align::align(reference, track, budget) else {
        comparison.reasons.push(budget.reason());
        return;
    };
    let rate = alignment.match_rate();
    let Some(rate) = rate.filter(|_| !alignment.segments.is_empty()) else {
        comparison.reasons.push(Reason::NoAlignment);
        return;
    };
    comparison.match_rate = Some(rate);
    comparison.map = alignment.map();
    let shorter = comparison.recorded - comparison.candidate_length;
    let too_short = shorter > SHORTER_TOLERANCE;
    let found = defects::find(reference, track, &alignment, &comparison.map, too_short);
    comparison.unmatched = defects::unmatched(reference, track, &alignment, &found.defects);
    comparison.defects = found.defects;
    comparison.coverage.candidate = found.candidate;
    comparison.coverage.representative =
        defects::subtract(&comparison.coverage.representative, &found.louder);
    if too_short {
        comparison.reasons.push(Reason::Shorter { by: shorter });
    }
    let unplaced = defects::unplaced(reference, track, &alignment);
    comparison.verdict = if rate < MIN_MATCH_RATE {
        comparison.reasons.push(Reason::LowMatch { rate });
        Verdict::Uncertain
    } else if unplaced >= defects::MIN_DEFECT {
        comparison
            .reasons
            .push(Reason::Unaligned { seconds: unplaced });
        Verdict::Uncertain
    } else if !comparison.defects.is_empty() {
        Verdict::Defects
    } else if too_short {
        // Shorter, but no range explains it.
        Verdict::Uncertain
    } else {
        Verdict::Equivalent
    };
}

/// When a comparison must stop.
///
/// The limit follows the sound decoded so far, never the maps, so a map that reaches far past
/// its files cannot stretch it. Decoding below 50 times real time exceeds it either way.
struct Budget<'a> {
    start: Instant,
    /// Replaces the share of the broadcast in tests.
    limit: Option<Duration>,
    /// Seconds of the candidate and of each part decoded so far, as `f64` bits.
    candidate: AtomicU64,
    parts: Vec<AtomicU64>,
    cancel: &'a Cancel,
    /// A decode failed, and the others stop.
    stopped: AtomicBool,
}

fn store(decoded: &AtomicU64, seconds: f64) {
    decoded.store(seconds.to_bits(), Ordering::Relaxed);
}

fn load(decoded: &AtomicU64) -> f64 {
    f64::from_bits(decoded.load(Ordering::Relaxed))
}

impl<'a> Budget<'a> {
    fn new(limit: Option<Duration>, parts: usize, cancel: &'a Cancel) -> Self {
        Self {
            start: Instant::now(),
            limit,
            candidate: AtomicU64::new(0),
            parts: (0..parts).map(|_| AtomicU64::new(0)).collect(),
            cancel,
            stopped: AtomicBool::new(false),
        }
    }

    /// [`TIME_SHARE`] of the longer of the candidate and the parts together, at least
    /// [`MIN_TIME_LIMIT`].
    fn limit(&self) -> Duration {
        self.limit.unwrap_or_else(|| {
            let recorded: f64 = self.parts.iter().map(load).sum();
            let share = Duration::from_secs_f64(TIME_SHARE * recorded.max(load(&self.candidate)));
            share.max(MIN_TIME_LIMIT)
        })
    }

    fn exhausted(&self) -> bool {
        self.cancel.is_cancelled()
            || self.stopped.load(Ordering::Relaxed)
            || self.start.elapsed() > self.limit()
    }

    /// Why an exhausted budget stopped the comparison.
    fn reason(&self) -> Reason {
        if self.cancel.is_cancelled() {
            Reason::Cancelled
        } else {
            Reason::TimeLimit {
                limit: self.limit().as_secs_f64(),
            }
        }
    }
}

/// Seconds of a frame index.
fn time(frame: usize) -> f64 {
    frame as f64 / FPS as f64
}

/// The nearest frame index to a time in seconds.
fn frames(seconds: f64) -> i64 {
    (seconds * FPS as f64).round() as i64
}

#[cfg(test)]
mod tests;
