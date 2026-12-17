//! One live item's versions on a bar of broadcast time, colored by where each stretch comes from.
//!
//! At each broadcast second the bar shows the representative where it is confidently placed.
//! Where the representative lacks the content, it shows another version that holds that second
//! at a confident place. An excerpt holds only what the representative lacked, so it wins. What no version holds at a confident place follows the broadcast's end.

use fermata_core::archive::{Origin, Span, Trashed, Version, VersionId};
use fermata_core::promotion::{Check, DefectKind, Outcome, Pending, Plan, Verdict};
use serde::Serialize;
use specta::Type;

/// Where a stretch of the bar comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SourceDto {
    /// YouTube's processed archive, or a file saved or imported whole.
    Vod,
    /// Captured while the broadcast ran, or the replay YouTube served right after it.
    Recording,
}

/// Broadcast seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
pub struct SegmentDto {
    source: SourceDto,
    start: f64,
    end: f64,
}

/// Seconds a version holds at no confident place on the broadcast clock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
pub struct UnplacedDto {
    source: SourceDto,
    length: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct BarDto {
    /// The broadcast's length, as far as its versions are placed.
    end: f64,
    /// Sorted from 0 to `end`, with gaps where no version is placed.
    placed: Vec<SegmentDto>,
    /// Shown after `end`, in the order of the versions.
    unplaced: Vec<UnplacedDto>,
}

/// An item's versions as the Archive lists them.
pub struct Versions<'a> {
    pub listed: &'a [Version],
    pub representative: Option<VersionId>,
    pub trash: &'a [Trashed],
}

struct Track {
    id: VersionId,
    source: SourceDto,
    excerpt: bool,
    /// Broadcast ranges where the version sits confidently.
    placed: Vec<(f64, f64)>,
}

/// The bar of an item, or `None` when every stretch would come from one source.
/// `pending` is a check whose plan is being applied, so the Archive may already show its result.
/// `length` reads a version's file length, asked only for a version placed nowhere.
pub fn bar(
    versions: &Versions<'_>,
    checks: &[Check],
    pending: Option<&Pending>,
    length: impl Fn(&Version) -> Option<f64>,
) -> Option<BarDto> {
    let checks: Vec<&Check> = checks.iter().chain(pending.map(|p| &p.check)).collect();
    let cutting = pending.and_then(|pending| match &pending.plan {
        Plan::Excerpt { reduce, .. } => reduce.first().copied(),
        Plan::Cover { .. } | Plan::Keep { .. } => None,
    });
    let tracks: Vec<_> = (versions.listed.iter())
        .map(|version| Track {
            id: version.id,
            source: source(version, versions, &checks, cutting),
            excerpt: version.origin == Origin::Excerpt,
            placed: placed(version, &checks),
        })
        .collect();
    let end = (tracks.iter())
        .flat_map(|track| &track.placed)
        .map(|&(_, end)| end)
        .fold(0.0, f64::max);
    let representative = (tracks.iter()).find(|track| Some(track.id) == versions.representative);
    let lacks = lacks(versions.representative, &checks);
    let mut cuts: Vec<f64> = (tracks.iter())
        .flat_map(|track| &track.placed)
        .chain(&lacks)
        .flat_map(|&(start, end)| [start, end])
        .chain([0.0, end])
        .map(|at| at.clamp(0.0, end))
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let mut placed: Vec<SegmentDto> = Vec::new();
    for pair in cuts.windows(2) {
        let [start, end] = [pair[0], pair[1]];
        let middle = f64::midpoint(start, end);
        let holds = |track: &&Track| contains(&track.placed, middle);
        let others = || (tracks.iter()).filter(|track| Some(track.id) != versions.representative);
        let own = representative.filter(holds);
        let shown = others()
            .filter(|track| track.excerpt)
            .find(holds)
            .or_else(|| own.filter(|_| !contains(&lacks, middle)))
            .or_else(|| others().find(holds))
            .or(own);
        let Some(track) = shown else { continue };
        match placed.last_mut() {
            Some(last) if last.source == track.source && last.end == start => last.end = end,
            _ => placed.push(SegmentDto {
                source: track.source,
                start,
                end,
            }),
        }
    }
    let mut unplaced: Vec<UnplacedDto> = Vec::new();
    for (version, track) in versions.listed.iter().zip(&tracks) {
        let seconds = if track.placed.is_empty() {
            length(version).unwrap_or_else(|| version.map.iter().map(|span| span.length).sum())
        } else {
            (version.map.iter())
                .filter(|span| !is_measured(span))
                .map(|span| span.length)
                .sum()
        };
        if seconds <= 0.0 {
            continue;
        }
        match unplaced.last_mut() {
            Some(last) if last.source == track.source => last.length += seconds,
            _ => unplaced.push(UnplacedDto {
                source: track.source,
                length: seconds,
            }),
        }
    }
    let mut sources = (placed.iter().map(|segment| segment.source))
        .chain(unplaced.iter().map(|unplaced| unplaced.source));
    let first = sources.next()?;
    sources.any(|source| source != first).then_some(BarDto {
        end,
        placed,
        unplaced,
    })
}

/// Whether a map measured where this span falls rather than estimating it.
fn is_measured(span: &Span) -> bool {
    !span.estimated
}

/// Where `version` sits confidently: its measured spans, unless the latest comparison that
/// placed it could not tell. Only a comparison places a VOD. Other versions keep the clock they
/// were captured on, or a slice of one.
fn placed(version: &Version, checks: &[&Check]) -> Vec<(f64, f64)> {
    let confident = match checks
        .iter()
        .rev()
        .find(|check| check.candidate == version.id)
    {
        Some(check) => check.verdict != Verdict::Uncertain,
        None => version.origin != Origin::Vod,
    };
    if !confident {
        return Vec::new();
    }
    (version.map.iter())
        .filter(|span| is_measured(span))
        .map(|span| (span.broadcast, span.broadcast + span.length))
        .collect()
}

/// Broadcast ranges where the latest comparison of the representative found its content cut,
/// muted, or replaced.
fn lacks(representative: Option<VersionId>, checks: &[&Check]) -> Vec<(f64, f64)> {
    (checks.iter().rev())
        .find(|check| Some(check.candidate) == representative)
        .filter(|check| check.verdict == Verdict::Defects)
        .map(|check| {
            (check.defects.iter())
                .filter(|defect| defect.kind != DefectKind::Reorder)
                .map(|defect| (defect.start, defect.end))
                .collect()
        })
        .unwrap_or_default()
}

fn contains(ranges: &[(f64, f64)], at: f64) -> bool {
    ranges.iter().any(|&(start, end)| start <= at && at < end)
}

fn source(
    version: &Version,
    versions: &Versions<'_>,
    checks: &[&Check],
    cutting: Option<VersionId>,
) -> SourceDto {
    match version.origin {
        Origin::Excerpt => excerpt_source(version.id, versions, checks, cutting),
        origin => source_of(origin),
    }
}

fn source_of(origin: Origin) -> SourceDto {
    match origin {
        Origin::Recording | Origin::PostLive => SourceDto::Recording,
        Origin::Vod | Origin::Excerpt | Origin::Download | Origin::Import => SourceDto::Vod,
    }
}

/// An excerpt keeps ranges of the version it was cut from, so it takes that version's source.
/// An excerpt no outcome names yet was cut from `cutting`, the version a plan being applied
/// reduces. Otherwise only the side that lost to the representative is cut, so it takes the
/// source the representative lacks.
fn excerpt_source(
    id: VersionId,
    versions: &Versions<'_>,
    checks: &[&Check],
    cutting: Option<VersionId>,
) -> SourceDto {
    let origin = |id: VersionId| {
        (versions.listed.iter())
            .chain(versions.trash.iter().map(|trashed| &trashed.version))
            .find(|version| version.id == id)
            .map(|version| version.origin)
    };
    let cut = checks.iter().find_map(|check| match &check.outcome {
        Some(Outcome::Excerpted {
            discarded,
            excerpts,
            ..
        }) if excerpts.contains(&id) => discarded.first().copied(),
        _ => None,
    });
    let cut = cut.or(cutting);
    match cut.and_then(origin) {
        Some(origin) => source_of(origin),
        None => match versions.representative.and_then(origin).map(source_of) {
            Some(SourceDto::Recording) => SourceDto::Vod,
            _ => SourceDto::Recording,
        },
    }
}

#[cfg(test)]
mod tests {
    use fermata_core::MediaKind;
    use fermata_core::promotion::{Defect, Method, Stage};

    use super::*;
    use SourceDto::{Recording, Vod};

    fn id(n: u32) -> VersionId {
        format!("00000000-0000-0000-0000-{n:012}").parse().unwrap()
    }

    fn version(n: u32, origin: Origin, map: &[(f64, f64)]) -> Version {
        Version {
            id: id(n),
            kind: MediaKind::Video,
            origin,
            defect: None,
            map: (map.iter())
                .scan(0.0, |at, &(start, end)| {
                    let span = Span {
                        at: *at,
                        broadcast: start,
                        length: end - start,
                        estimated: false,
                    };
                    *at += end - start;
                    Some(span)
                })
                .collect(),
        }
    }

    fn check(candidate: u32, against: u32, verdict: Verdict, defects: &[Defect]) -> Check {
        Check {
            candidate: id(candidate),
            against: id(against),
            stage: Stage::Vod,
            method: Method::Alignment,
            verdict,
            reasons: Vec::new(),
            defects: defects.to_vec(),
            match_rate: Some(0.9),
            decoding_ms: 0,
            elapsed_ms: 0,
            outcome: None,
            at: jiff::Timestamp::UNIX_EPOCH,
        }
    }

    fn segment(source: SourceDto, start: f64, end: f64) -> SegmentDto {
        SegmentDto { source, start, end }
    }

    fn bar_of(
        listed: &[Version],
        representative: u32,
        trash: &[Trashed],
        checks: &[Check],
    ) -> Option<BarDto> {
        let versions = Versions {
            listed,
            representative: Some(id(representative)),
            trash,
        };
        bar(&versions, checks, None, |version| {
            (version.id == id(9)).then_some(600.0)
        })
    }

    #[test]
    fn excerpts_of_a_recording_fill_a_vod_cut_and_mute() {
        let cut = Defect {
            kind: DefectKind::Cut,
            start: 1000.0,
            end: 1200.0,
        };
        let mute = Defect {
            kind: DefectKind::Silence,
            start: 2500.0,
            end: 2600.0,
        };
        let mut vod_check = check(2, 1, Verdict::Defects, &[cut, mute]);
        vod_check.outcome = Some(Outcome::Excerpted {
            kept: id(2),
            discarded: vec![id(1)],
            excerpts: vec![id(3), id(4)],
        });
        let listed = [
            version(2, Origin::Vod, &[(0.0, 1000.0), (1200.0, 3600.0)]),
            version(3, Origin::Excerpt, &[(998.0, 1202.0)]),
            version(4, Origin::Excerpt, &[(2498.0, 2602.0)]),
        ];
        let trash = [Trashed {
            version: version(1, Origin::Recording, &[(30.0, 3600.0)]),
            reason: fermata_core::archive::Reason::Excerpted,
            at: jiff::Timestamp::UNIX_EPOCH,
        }];
        let bar = bar_of(&listed, 2, &trash, &[vod_check]).unwrap();
        assert_eq!(bar.end, 3600.0);
        assert_eq!(
            bar.placed,
            [
                segment(Vod, 0.0, 998.0),
                segment(Recording, 998.0, 1202.0),
                segment(Vod, 1202.0, 2498.0),
                segment(Recording, 2498.0, 2602.0),
                segment(Vod, 2602.0, 3600.0),
            ]
        );
        assert!(bar.unplaced.is_empty());
    }

    #[test]
    fn an_unplaced_recording_follows_the_end() {
        let listed = [
            version(2, Origin::Vod, &[(0.0, 3600.0)]),
            version(9, Origin::Recording, &[]),
        ];
        let checks = [check(2, 1, Verdict::Equivalent, &[])];
        let bar = bar_of(&listed, 2, &[], &checks).unwrap();
        assert_eq!(bar.placed, [segment(Vod, 0.0, 3600.0)]);
        assert_eq!(
            bar.unplaced,
            [UnplacedDto {
                source: Recording,
                length: 600.0,
            }]
        );
    }

    #[test]
    fn an_uncertain_vod_is_not_placed() {
        let listed = [
            version(1, Origin::Recording, &[(12.0, 2240.0)]),
            version(2, Origin::Vod, &[(0.0, 2241.0)]),
        ];
        let checks = [check(2, 1, Verdict::Uncertain, &[])];
        let bar = bar_of(&listed, 1, &[], &checks).unwrap();
        assert_eq!(bar.end, 2240.0);
        assert_eq!(bar.placed, [segment(Recording, 12.0, 2240.0)]);
        assert_eq!(
            bar.unplaced,
            [UnplacedDto {
                source: Vod,
                length: 2241.0,
            }]
        );
    }

    #[test]
    fn a_vod_no_comparison_placed_is_not_placed() {
        let listed = [
            version(1, Origin::Recording, &[(0.0, 100.0)]),
            version(2, Origin::Vod, &[(0.0, 100.0)]),
        ];
        let bar = bar_of(&listed, 1, &[], &[]).unwrap();
        assert_eq!(bar.placed, [segment(Recording, 0.0, 100.0)]);
        assert_eq!(bar.unplaced.len(), 1);
    }

    #[test]
    fn versions_of_one_source_show_no_bar() {
        let listed = [
            version(1, Origin::Recording, &[(0.0, 50.0), (60.0, 100.0)]),
            version(2, Origin::PostLive, &[(40.0, 100.0)]),
        ];
        let checks = [check(2, 1, Verdict::Equivalent, &[])];
        assert_eq!(bar_of(&listed, 2, &[], &checks), None);
    }

    #[test]
    fn a_vod_excerpt_fills_a_late_recording_start() {
        let mut vod_check = check(2, 1, Verdict::Defects, &[]);
        vod_check.outcome = Some(Outcome::Excerpted {
            kept: id(1),
            discarded: vec![id(2)],
            excerpts: vec![id(3)],
        });
        let listed = [
            version(1, Origin::Recording, &[(30.0, 600.0)]),
            version(3, Origin::Excerpt, &[(0.0, 32.0)]),
        ];
        let trash = [Trashed {
            version: version(2, Origin::Vod, &[(0.0, 600.0)]),
            reason: fermata_core::archive::Reason::Excerpted,
            at: jiff::Timestamp::UNIX_EPOCH,
        }];
        let bar = bar_of(&listed, 1, &trash, &[vod_check]).unwrap();
        assert_eq!(
            bar.placed,
            [segment(Vod, 0.0, 32.0), segment(Recording, 32.0, 600.0)]
        );
    }

    #[test]
    fn a_vod_excerpt_shows_where_its_representative_recording_is_inaudible() {
        let mut vod_check = check(2, 1, Verdict::Defects, &[]);
        vod_check.outcome = Some(Outcome::Excerpted {
            kept: id(1),
            discarded: vec![id(2)],
            excerpts: vec![id(3)],
        });
        let listed = [
            version(1, Origin::Recording, &[(0.0, 600.0)]),
            version(3, Origin::Excerpt, &[(100.0, 120.0)]),
        ];
        let trash = [Trashed {
            version: version(2, Origin::Vod, &[(0.0, 600.0)]),
            reason: fermata_core::archive::Reason::Excerpted,
            at: jiff::Timestamp::UNIX_EPOCH,
        }];
        let bar = bar_of(&listed, 1, &trash, &[vod_check]).unwrap();
        assert_eq!(
            bar.placed,
            [
                segment(Recording, 0.0, 100.0),
                segment(Vod, 100.0, 120.0),
                segment(Recording, 120.0, 600.0),
            ]
        );
    }

    #[test]
    fn a_plan_being_applied_counts_as_the_latest_check() {
        // The VOD took its map and replaced the recording, but the check is not saved yet.
        let listed = [
            version(2, Origin::Vod, &[(0.0, 3600.0)]),
            version(3, Origin::Excerpt, &[(1000.0, 1100.0)]),
        ];
        let trash = [Trashed {
            version: version(1, Origin::Recording, &[(0.0, 3600.0)]),
            reason: fermata_core::archive::Reason::Excerpted,
            at: jiff::Timestamp::UNIX_EPOCH,
        }];
        let pending = Pending {
            check: check(2, 1, Verdict::Defects, &[]),
            plan: Plan::Excerpt {
                keep: id(2),
                reduce: vec![id(1)],
                candidate: id(2),
                map: Vec::new(),
                lacks: Vec::new(),
            },
        };
        let versions = Versions {
            listed: &listed,
            representative: Some(id(2)),
            trash: &trash,
        };
        let bar = bar(&versions, &[], Some(&pending), |_| None).unwrap();
        assert_eq!(
            bar.placed,
            [
                segment(Vod, 0.0, 1000.0),
                segment(Recording, 1000.0, 1100.0),
                segment(Vod, 1100.0, 3600.0),
            ]
        );
        assert!(bar.unplaced.is_empty());
    }

    #[test]
    fn estimated_spans_follow_the_end() {
        let cut = Defect {
            kind: DefectKind::Cut,
            start: 1000.0,
            end: 1200.0,
        };
        let mut vod_check = check(2, 1, Verdict::Defects, &[cut]);
        vod_check.outcome = Some(Outcome::Excerpted {
            kept: id(2),
            discarded: vec![id(1)],
            excerpts: vec![id(3)],
        });
        // The VOD matched sound only up to 2000. Past it, its map estimates the clock.
        let mut vod = version(
            2,
            Origin::Vod,
            &[(0.0, 1000.0), (1200.0, 2000.0), (2000.0, 3600.0)],
        );
        vod.map[2].estimated = true;
        let mut excerpt = version(3, Origin::Excerpt, &[(998.0, 1202.0), (1202.0, 1250.0)]);
        excerpt.map[1].estimated = true;
        let trash = [Trashed {
            version: version(1, Origin::Recording, &[(0.0, 1500.0)]),
            reason: fermata_core::archive::Reason::Excerpted,
            at: jiff::Timestamp::UNIX_EPOCH,
        }];
        let bar = bar_of(&[vod, excerpt], 2, &trash, &[vod_check]).unwrap();
        assert_eq!(bar.end, 2000.0);
        assert_eq!(
            bar.placed,
            [
                segment(Vod, 0.0, 998.0),
                segment(Recording, 998.0, 1202.0),
                segment(Vod, 1202.0, 2000.0),
            ]
        );
        assert_eq!(
            bar.unplaced,
            [
                UnplacedDto {
                    source: Vod,
                    length: 1600.0,
                },
                UnplacedDto {
                    source: Recording,
                    length: 48.0,
                },
            ]
        );
    }

    #[test]
    fn a_single_version_shows_no_bar() {
        let listed = [version(1, Origin::Recording, &[(0.0, 100.0)])];
        assert_eq!(bar_of(&listed, 1, &[], &[]), None);
    }
}
