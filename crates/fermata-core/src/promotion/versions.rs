//! Which of a live item's versions a promotion compares next, and with what.

use super::Verdict;
use super::progress::{Outcome, Progress, Stage};
use crate::archive::{Item, Version, VersionId};

/// The next later version to compare: the post-live replay before the VOD.
pub(super) fn uncompared<'a>(
    record: &'a Item,
    progress: &Progress,
) -> Option<(&'a Version, Stage)> {
    let representative = record.representative().map(|version| version.id);
    let mut found: Vec<_> = (record.versions().iter())
        .filter(|version| Some(version.id) != representative && !progress.checked(version.id))
        .filter_map(|version| Some((version, Stage::of(version.origin)?)))
        .collect();
    found.sort_by_key(|(_, stage)| *stage);
    found.into_iter().next()
}

/// The versions a candidate is compared with: every mapped version but the candidate, later
/// versions not compared yet, and those a check kept whole, representative first. A
/// version kept whole is never compared again, so no later check discards it, and
/// `Promoter::check` keeps both whole rather than discard a version the person restored.
pub(super) fn parts<'a>(
    record: &'a Item,
    candidate: VersionId,
    progress: &Progress,
) -> Vec<&'a Version> {
    let representative = record.representative().map(|version| version.id);
    let kept_whole = |id: VersionId| {
        (progress.checks.iter())
            .filter(|check| check.candidate == id)
            .any(|check| {
                check.verdict == Verdict::Uncertain
                    || matches!(check.outcome, Some(Outcome::KeptBoth { .. }))
            })
    };
    let mut parts: Vec<&Version> = (record.versions().iter())
        .filter(|version| version.id != candidate && !version.map.is_empty())
        .filter(|version| {
            Some(version.id) == representative
                || Stage::of(version.origin).is_none()
                || (progress.checked(version.id) && !kept_whole(version.id))
        })
        .collect();
    parts.sort_by_key(|version| Some(version.id) != representative);
    parts
}

/// Whether two compared versions overlap in broadcast time where either map is estimated. One
/// may then hide the other's sound, so no comparison proves what either holds.
pub(super) fn estimated_overlap(parts: &[&Version]) -> bool {
    parts.iter().enumerate().any(|(index, version)| {
        parts[index + 1..].iter().any(|other| {
            version.map.iter().any(|span| {
                other.map.iter().any(|theirs| {
                    (span.estimated || theirs.estimated)
                        && span.broadcast < theirs.broadcast + theirs.length
                        && theirs.broadcast < span.broadcast + span.length
                })
            })
        })
    })
}
