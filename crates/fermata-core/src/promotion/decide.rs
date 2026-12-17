//! Decides what a comparison's verdict does to the versions: which one stays the
//! representative, and what the other keeps as excerpts. Pure, so the rules test without media.

use super::defects::{MIN_DEFECT, subtract, union};
use super::progress::{Lack, Plan};
use super::{Comparison, DefectKind, Range, Verdict, seconds};
use crate::MediaKind;
use crate::archive::{Span, Version};

/// Which version a check with defects keeps as the representative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Prefer {
    /// The candidate: a VOD at least as high as the representative, or sound alone.
    Later,
    /// The representative: the VOD's picture is lower.
    Earlier,
    /// The side that covers more of the broadcast: a post-live replay, which shares the
    /// recording's encoding.
    Wider,
}

/// What to do with a comparison's verdict.
///
/// Uncertain: both stay whole. Otherwise `prefer` picks the side to keep, and the other is cut
/// to excerpts of what the kept side lacks, or goes to the trash as covered when it lacks
/// nothing. A candidate that holds everything is kept unless it is a lower VOD.
pub(super) fn decide(
    comparison: &Comparison,
    candidate: &Version,
    representative: &Version,
    parts: &[&Version],
    prefer: Prefer,
) -> Plan {
    let keep = |why: &str| Plan::Keep {
        candidate: candidate.id,
        map: comparison.map.clone(),
        why: Some(why.into()),
    };
    let coverage = &comparison.coverage;
    let later = match comparison.verdict {
        Verdict::Uncertain => {
            return Plan::Keep {
                candidate: candidate.id,
                map: comparison.map.clone(),
                why: None,
            };
        }
        Verdict::Equivalent => prefer != Prefer::Earlier,
        Verdict::Defects => match prefer {
            Prefer::Later => true,
            Prefer::Earlier => false,
            Prefer::Wider => seconds(&coverage.candidate) > seconds(&coverage.representative),
        },
    };
    let (keep_id, reduce, lacks) = if later {
        if parts.iter().any(|version| !version.origin.is_live()) {
            return keep("a compared version is not from a live capture");
        }
        let others = parts.iter().map(|version| version.id).collect();
        let lacks = candidate_lacks(comparison, candidate.kind);
        (candidate.id, others, lacks)
    } else {
        if !candidate.origin.is_live() {
            return keep("the candidate is not from a live capture");
        }
        if comparison.unmatched >= MIN_DEFECT {
            return keep("the candidate holds sound the comparison did not place");
        }
        let lacks = representative_lacks(comparison, parts);
        (representative.id, vec![candidate.id], lacks)
    };
    if lacks.is_empty() {
        Plan::Cover {
            keep: keep_id,
            discard: reduce,
            candidate: candidate.id,
            map: comparison.map.clone(),
        }
    } else {
        Plan::Excerpt {
            keep: keep_id,
            reduce,
            candidate: candidate.id,
            map: comparison.map.clone(),
            lacks,
        }
    }
}

/// What the candidate lacks where the compared versions hold it, by kind. A reorder is not
/// lacking, since the candidate holds it elsewhere.
fn candidate_lacks(comparison: &Comparison, kind: MediaKind) -> Vec<Lack> {
    let found = (comparison.defects.iter())
        .filter(|defect| defect.kind != DefectKind::Reorder)
        .flat_map(|defect| {
            intersect(&[defect.range()], &comparison.coverage.representative)
                .into_iter()
                .map(|range| (defect.kind, range))
        });
    lacks(found, (kind == MediaKind::Video).then_some(&comparison.map))
}

/// What only the candidate holds, as the representative lacks it: where the compared versions
/// hold nothing, where they are inaudible and it sounds, and where they hold other sound. Each is
/// cut whole, since a recording's map does not show whether its picture ran on.
fn representative_lacks(comparison: &Comparison, parts: &[&Version]) -> Vec<Lack> {
    let coverage = &comparison.coverage;
    let held = union(parts.iter().flat_map(|version| broadcast(&version.map)));
    let beyond = subtract(&coverage.candidate, &coverage.representative);
    let (first, last) = (held.first().map(|r| r.start), held.last().map(|r| r.end));
    let outside = subtract(&beyond, &held).into_iter().map(|range| {
        let kind = if first.is_none_or(|first| range.end <= first) {
            DefectKind::MissingStart
        } else if last.is_none_or(|last| range.start >= last) {
            DefectKind::MissingEnd
        } else {
            DefectKind::Cut
        };
        (kind, range)
    });
    let quiet = intersect(&beyond, &held)
        .into_iter()
        .map(|range| (DefectKind::Silence, range));
    let other = union(
        (comparison.defects.iter())
            .filter(|defect| defect.kind == DefectKind::Mismatch)
            .map(|defect| defect.range()),
    );
    let other = intersect(&other, &coverage.candidate)
        .into_iter()
        .map(|range| (DefectKind::Mismatch, range));
    lacks(outside.chain(quiet).chain(other), None)
}

/// Lacks of the kept side. `picture` is its map when it holds a picture that may stand in: over
/// silence that the map runs across, only the sound is cut, and never where a whole excerpt holds
/// it.
fn lacks(found: impl Iterator<Item = (DefectKind, Range)>, picture: Option<&[Span]>) -> Vec<Lack> {
    let (sound, whole): (Vec<Lack>, Vec<Lack>) = found
        .map(|(defect, range)| Lack {
            defect,
            start: range.start,
            end: range.end,
            sound: defect == DefectKind::Silence
                && picture.is_some_and(|map| continuous(map, range)),
        })
        .partition(|lack| lack.sound);
    let covered = union(whole.iter().map(|lack| lack.range()));
    let sound = sound.into_iter().flat_map(|lack| {
        subtract(&[lack.range()], &covered)
            .into_iter()
            .map(move |range| Lack {
                start: range.start,
                end: range.end,
                ..lack
            })
    });
    let mut lacks: Vec<Lack> = whole.into_iter().chain(sound).collect();
    lacks.sort_by(|a, b| a.start.total_cmp(&b.start));
    lacks
}

/// Drift the alignment allows between neighboring spans of one stretch, in seconds.
const DRIFT: f64 = 1.0;

/// Whether `map` holds the broadcast `range` in one measured stretch of its own time, give or
/// take drift, so its picture runs on across it.
fn continuous(map: &[Span], range: Range) -> bool {
    // The broadcast and own time where the stretch reached so far.
    let mut reached: Option<(f64, f64)> = None;
    for span in map {
        let end = (span.broadcast + span.length, span.at + span.length);
        match reached {
            None => {
                if !span.estimated && span.broadcast <= range.start + DRIFT && end.0 > range.start {
                    reached = Some(end);
                }
            }
            Some((broadcast, _)) if broadcast >= range.end - DRIFT => break,
            Some((broadcast, at)) => {
                if span.estimated
                    || (span.at - at).abs() > DRIFT
                    || (span.broadcast - broadcast).abs() > DRIFT
                {
                    return false;
                }
                reached = Some(end);
            }
        }
    }
    reached.is_some_and(|(broadcast, _)| broadcast >= range.end - DRIFT)
}

/// The broadcast ranges a map holds.
fn broadcast(map: &[Span]) -> impl Iterator<Item = Range> + '_ {
    map.iter().map(|span| Range {
        start: span.broadcast,
        end: span.broadcast + span.length,
    })
}

fn intersect(ranges: &[Range], with: &[Range]) -> Vec<Range> {
    subtract(ranges, &subtract(ranges, with))
}
