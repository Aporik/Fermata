//! One live item's versions on a bar of broadcast time, which the player plays version by version
//! and colors by where each stretch comes from.
//!
//! At each broadcast second the bar shows the representative where it is confidently placed.
//! Where the representative lacks the content, it shows another version that holds that second
//! at a confident place. An excerpt holds only what the representative lacked, so it wins. An
//! estimated span of the representative counts as confidently placed where it continues such a
//! span in both the file and the broadcast and overlaps no placed span. What no version holds at
//! a confident place follows the broadcast's end.

use fermata_core::MediaKind;
use fermata_core::archive::{Origin, Span, Trashed, Version, VersionId};
use fermata_core::promotion::{Check, DefectKind, Outcome, Pending, Plan, Verdict};
use serde::Serialize;
use specta::Type;

/// A map's seconds are rounded to milliseconds at most.
const SAME: f64 = 0.001;

/// Where a stretch of the bar comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SourceDto {
    /// YouTube's processed archive, or a file saved or imported whole.
    Vod,
    /// Captured while the broadcast ran, or the replay YouTube served right after it.
    Recording,
}

/// What the player plays over one stretch of the bar.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PieceDto {
    /// Seconds on the bar: broadcast seconds up to the broadcast's end, then what follows it.
    pub start: f64,
    pub end: f64,
    /// The version whose picture plays, and sound too unless `sound` names another.
    pub version: VersionId,
    /// Seconds into the version's file at `start`.
    pub at: f64,
    /// A `silence` excerpt whose sound plays over the picture.
    pub sound: Option<SoundDto>,
    pub source: SourceDto,
    /// Broadcast seconds at `start`. Past the broadcast's end, only as the version's map
    /// estimates it.
    pub broadcast: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SoundDto {
    pub version: VersionId,
    /// Seconds into the version's file at the piece's `start`.
    pub at: f64,
}

/// An item's whole bar as the player plays it.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProgramDto {
    #[serde(skip)]
    pub clock_end: f64,
    /// Seconds of the whole bar, past the broadcast's end included.
    pub length: f64,
    /// Sorted, with gaps where no version is placed.
    pub pieces: Vec<PieceDto>,
}

/// An item's versions as the Archive lists them.
pub struct Versions<'a> {
    pub listed: &'a [Version],
    pub representative: Option<VersionId>,
    pub trash: &'a [Trashed],
}

struct Track<'a> {
    version: &'a Version,
    source: SourceDto,
    excerpt: bool,
    /// Plays its sound over another version's picture, as a `silence` excerpt does.
    sound_only: bool,
    /// Where the version sits on the bar: its measured spans, and the representative's
    /// estimated ones that [`place_continued`] adds.
    spans: Vec<Span>,
}

impl Track<'_> {
    /// The span that holds broadcast second `at`.
    fn span_at(&self, at: f64) -> Option<&Span> {
        (self.spans.iter()).find(|span| span.broadcast <= at && at < span.broadcast + span.length)
    }

    fn holds(&self, at: f64) -> bool {
        self.span_at(at).is_some()
    }
}

/// Where one version shows between two cuts of the bar.
struct Stretch {
    start: f64,
    end: f64,
    /// The track the bar shows, and seconds into its file at `start`.
    shown: (usize, f64),
    /// The track whose picture plays, and seconds into its file at `start`. Another than
    /// `shown` under a sound-only excerpt.
    picture: (usize, f64),
}

/// The tracks of an item's versions, the broadcast's end, and which track each placed stretch
/// shows.
struct Layout<'a> {
    tracks: Vec<Track<'a>>,
    end: f64,
    stretches: Vec<Stretch>,
}

/// `pending` is a check whose plan is being applied, so the Archive may already show its result.
fn layout<'a>(versions: &Versions<'a>, checks: &[Check], pending: Option<&Pending>) -> Layout<'a> {
    let checks: Vec<&Check> = checks.iter().chain(pending.map(|p| &p.check)).collect();
    let cutting = pending.and_then(|pending| match &pending.plan {
        Plan::Excerpt { reduce, .. } => reduce.first().copied(),
        Plan::Cover { .. } | Plan::Keep { .. } => None,
    });
    let mut tracks: Vec<_> = (versions.listed.iter())
        .map(|version| Track {
            version,
            source: source(version, versions, &checks, cutting),
            excerpt: version.origin == Origin::Excerpt,
            sound_only: version.origin == Origin::Excerpt
                && (version.defect == Some(DefectKind::Silence)
                    || version.kind == MediaKind::Audio),
            spans: placed(version, versions.representative, &checks),
        })
        .collect();
    let representative =
        (0..tracks.len()).find(|&n| Some(tracks[n].version.id) == versions.representative);
    if let Some(representative) = representative {
        place_continued(&mut tracks, representative);
    }
    let ranges = |track: &Track<'_>| -> Vec<(f64, f64)> {
        (track.spans.iter())
            .map(|span| (span.broadcast, span.broadcast + span.length))
            .collect()
    };
    let end = (tracks.iter())
        .flat_map(ranges)
        .map(|(_, end)| end)
        .fold(0.0, f64::max);
    let lacks = lacks(versions.representative, &checks);
    let mut cuts: Vec<f64> = (tracks.iter())
        .flat_map(ranges)
        .chain(lacks.iter().copied())
        .flat_map(|(start, end)| [start, end])
        .chain([0.0, end])
        .map(|at| at.clamp(0.0, end))
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let mut stretches = Vec::new();
    for pair in cuts.windows(2) {
        let [start, end] = [pair[0], pair[1]];
        let middle = f64::midpoint(start, end);
        let holds = |&n: &usize| tracks[n].holds(middle);
        let others = || (0..tracks.len()).filter(|&n| Some(n) != representative);
        let own = representative.filter(holds);
        let shown = others()
            .filter(|&n| tracks[n].excerpt)
            .find(holds)
            .or_else(|| own.filter(|_| !contains(&lacks, middle)))
            .or_else(|| others().find(holds))
            .or(own);
        let Some(shown) = shown else { continue };
        // The representative's picture runs on under the excerpt's sound.
        let picture = if tracks[shown].sound_only {
            own.or_else(|| others().find(|n| holds(n) && !tracks[*n].excerpt))
                .unwrap_or(shown)
        } else {
            shown
        };
        // Every span's edges are cuts, so the span that holds the middle holds all of it.
        let file_at = |n: usize| {
            (tracks[n].span_at(middle)).map(|span| (n, span.at + start - span.broadcast))
        };
        let (Some(shown), Some(picture)) = (file_at(shown), file_at(picture)) else {
            continue;
        };
        stretches.push(Stretch {
            start,
            end,
            shown,
            picture,
        });
    }
    Layout {
        tracks,
        end,
        stretches,
    }
}

/// Places each estimated span of the representative that continues one of its placed spans in
/// both the file and the broadcast, unless it overlaps a placed span of any version.
fn place_continued(tracks: &mut [Track<'_>], representative: usize) {
    let mut taken: Vec<Span> = (tracks.iter())
        .flat_map(|track| track.spans.iter().copied())
        .collect();
    let Track { version, spans, .. } = &mut tracks[representative];
    let map = &version.map;
    // A map is in file order, so only neighbors can continue each other.
    let forward = (1..map.len()).map(|n| (n - 1, n));
    let backward = (1..map.len()).rev().map(|n| (n, n - 1));
    for (from, to) in forward.chain(backward) {
        let (first, second) = (&map[from.min(to)], &map[from.max(to)]);
        let continues = (first.at + first.length - second.at).abs() < SAME
            && (first.broadcast + first.length - second.broadcast).abs() < SAME;
        let span = map[to];
        let overlaps = |other: &Span| {
            let start = span.broadcast.max(other.broadcast);
            let end = (span.broadcast + span.length).min(other.broadcast + other.length);
            end - start >= SAME
        };
        if span.estimated && continues && spans.contains(&map[from]) && !taken.iter().any(overlaps)
        {
            spans.push(span);
            taken.push(span);
        }
    }
}

/// Seconds of a version that sit at no confident place, as `(seconds into the file, length)`,
/// in file order. `length` reads the file's length, asked only for a version placed nowhere.
fn unplaced_spans(track: &Track<'_>, length: &impl Fn(&Version) -> Option<f64>) -> Vec<(f64, f64)> {
    let version = track.version;
    if track.spans.is_empty() {
        let seconds =
            length(version).unwrap_or_else(|| version.map.iter().map(|span| span.length).sum());
        return if seconds > 0.0 {
            vec![(0.0, seconds)]
        } else {
            Vec::new()
        };
    }
    (version.map.iter())
        .filter(|span| !track.spans.contains(span))
        .map(|span| (span.at, span.length))
        .collect()
}

/// What the player plays along the bar, one bar of one source included.
pub fn program(
    versions: &Versions<'_>,
    checks: &[Check],
    pending: Option<&Pending>,
    length: impl Fn(&Version) -> Option<f64>,
) -> ProgramDto {
    let layout = layout(versions, checks, pending);
    let tracks = &layout.tracks;
    let mut pieces: Vec<PieceDto> = Vec::new();
    for stretch in &layout.stretches {
        let ((shown, shown_at), (picture, at)) = (stretch.shown, stretch.picture);
        let sound = (shown != picture).then(|| SoundDto {
            version: tracks[shown].version.id,
            at: shown_at,
        });
        push(
            &mut pieces,
            PieceDto {
                start: stretch.start,
                end: stretch.end,
                version: tracks[picture].version.id,
                at,
                sound,
                source: tracks[shown].source,
                broadcast: stretch.start,
            },
        );
    }
    let mut cursor = layout.end;
    for track in tracks {
        for (at, seconds) in unplaced_spans(track, &length) {
            push(
                &mut pieces,
                PieceDto {
                    start: cursor,
                    end: cursor + seconds,
                    version: track.version.id,
                    at,
                    sound: None,
                    source: track.source,
                    broadcast: broadcast_at(&track.version.map, at),
                },
            );
            cursor += seconds;
        }
    }
    ProgramDto {
        clock_end: layout.end,
        length: cursor,
        pieces,
    }
}

/// Adds `piece`, or extends the last piece when the same files simply play on.
fn push(pieces: &mut Vec<PieceDto>, piece: PieceDto) {
    let continues = |last: &PieceDto| {
        let length = last.end - last.start;
        let flows = |from: f64, to: f64| (from + length - to).abs() < SAME;
        last.version == piece.version
            && last.source == piece.source
            && (last.end - piece.start).abs() < SAME
            && flows(last.at, piece.at)
            && flows(last.broadcast, piece.broadcast)
            && match (&last.sound, &piece.sound) {
                (None, None) => true,
                (Some(last), Some(next)) => last.version == next.version && flows(last.at, next.at),
                _ => false,
            }
    };
    match pieces.last_mut() {
        Some(last) if continues(last) => last.end = piece.end,
        _ => pieces.push(piece),
    }
}

/// Broadcast seconds at `at` seconds into a version whose time falls as `map`: through the span
/// that holds it or that it follows, else the first. A version without a map keeps its own time.
fn broadcast_at(map: &[Span], at: f64) -> f64 {
    let span = (map.iter())
        .take_while(|span| span.at <= at)
        .last()
        .or(map.first());
    span.map_or(at, |span| span.broadcast + (at - span.at))
}

/// Where `version` sits confidently: its measured spans, unless the latest comparison that
/// placed it could not tell. Only a comparison places a VOD. Other versions keep the clock they
/// were captured on, or a slice of one. A Workspace without comparisons, as a fresh one for a
/// copied Archive, keeps a representative VOD where its map says, since only a confident
/// comparison makes a VOD representative over a recording.
fn placed(version: &Version, representative: Option<VersionId>, checks: &[&Check]) -> Vec<Span> {
    let confident = match checks
        .iter()
        .rev()
        .find(|check| check.candidate == version.id)
    {
        Some(check) => check.verdict != Verdict::Uncertain,
        None => {
            version.origin != Origin::Vod
                || (checks.is_empty() && representative == Some(version.id))
        }
    };
    if !confident {
        return Vec::new();
    }
    (version.map.iter())
        .filter(|span| !span.estimated)
        .copied()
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
        let map: Vec<_> = (map.iter())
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
            .collect();
        let (id, file) = (id(n), format!("{n}.mkv"));
        serde_json::from_value(serde_json::json!({
            "id": id, "file": file, "kind": MediaKind::Video, "origin": origin, "map": map,
        }))
        .unwrap()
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

    /// The source of each stretch of the bar, from its start to its end.
    fn sources(program: &ProgramDto) -> Vec<(SourceDto, f64, f64)> {
        let mut found: Vec<(SourceDto, f64, f64)> = Vec::new();
        for piece in &program.pieces {
            match found.last_mut() {
                Some((source, _, end)) if *source == piece.source && *end == piece.start => {
                    *end = piece.end;
                }
                _ => found.push((piece.source, piece.start, piece.end)),
            }
        }
        found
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
        let program = program_of(&listed, 2, &trash, &[vod_check]);
        assert_eq!(program.clock_end, 3600.0);
        assert_eq!(
            sources(&program),
            [
                (Vod, 0.0, 998.0),
                (Recording, 998.0, 1202.0),
                (Vod, 1202.0, 2498.0),
                (Recording, 2498.0, 2602.0),
                (Vod, 2602.0, 3600.0),
            ]
        );
    }

    #[test]
    fn an_unplaced_recording_follows_the_end() {
        let listed = [
            version(2, Origin::Vod, &[(0.0, 3600.0)]),
            version(9, Origin::Recording, &[]),
        ];
        let checks = [check(2, 1, Verdict::Equivalent, &[])];
        let program = program_of(&listed, 2, &[], &checks);
        assert_eq!(program.clock_end, 3600.0);
        assert_eq!(
            sources(&program),
            [(Vod, 0.0, 3600.0), (Recording, 3600.0, 4200.0)]
        );
    }

    #[test]
    fn an_uncertain_vod_is_not_placed() {
        let listed = [
            version(1, Origin::Recording, &[(12.0, 2240.0)]),
            version(2, Origin::Vod, &[(0.0, 2241.0)]),
        ];
        let checks = [check(2, 1, Verdict::Uncertain, &[])];
        let program = program_of(&listed, 1, &[], &checks);
        assert_eq!(program.clock_end, 2240.0);
        assert_eq!(
            sources(&program),
            [(Recording, 12.0, 2240.0), (Vod, 2240.0, 4481.0)]
        );
    }

    #[test]
    fn a_vod_no_comparison_placed_is_not_placed() {
        let listed = [
            version(1, Origin::Recording, &[(0.0, 100.0)]),
            version(2, Origin::Vod, &[(0.0, 100.0)]),
        ];
        let program = program_of(&listed, 1, &[], &[]);
        assert_eq!(
            sources(&program),
            [(Recording, 0.0, 100.0), (Vod, 100.0, 200.0)]
        );
    }

    #[test]
    fn a_post_live_replay_counts_as_a_recording() {
        let listed = [
            version(1, Origin::Recording, &[(0.0, 50.0), (60.0, 100.0)]),
            version(2, Origin::PostLive, &[(40.0, 100.0)]),
        ];
        let checks = [check(2, 1, Verdict::Equivalent, &[])];
        let program = program_of(&listed, 2, &[], &checks);
        assert_eq!(sources(&program), [(Recording, 0.0, 100.0)]);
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
        let program = program_of(&listed, 1, &trash, &[vod_check]);
        assert_eq!(
            sources(&program),
            [(Vod, 0.0, 32.0), (Recording, 32.0, 600.0)]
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
        let program = program_of(&listed, 1, &trash, &[vod_check]);
        assert_eq!(
            sources(&program),
            [
                (Recording, 0.0, 100.0),
                (Vod, 100.0, 120.0),
                (Recording, 120.0, 600.0),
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
        let program = program(&versions, &[], Some(&pending), |_| None);
        assert_eq!(
            sources(&program),
            [
                (Vod, 0.0, 1000.0),
                (Recording, 1000.0, 1100.0),
                (Vod, 1100.0, 3600.0),
            ]
        );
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
        let program = program_of(&[vod, excerpt], 2, &trash, &[vod_check]);
        assert_eq!(program.clock_end, 3600.0);
        assert_eq!(
            sources(&program),
            [
                (Vod, 0.0, 998.0),
                (Recording, 998.0, 1202.0),
                (Vod, 1202.0, 3600.0),
                (Recording, 3600.0, 3648.0),
            ]
        );
    }

    /// The bar of a VOD with spans of `(at, broadcast, length, estimated)` that covered a
    /// recording of 2298-8652.
    fn covering_a_late_recording(spans: &[(f64, f64, f64, bool)]) -> ProgramDto {
        let mut vod_check = check(2, 1, Verdict::Equivalent, &[]);
        vod_check.outcome = Some(Outcome::Covered {
            kept: id(2),
            discarded: vec![id(1)],
        });
        let trash = [Trashed {
            version: version(1, Origin::Recording, &[(2298.0, 8652.0)]),
            reason: fermata_core::archive::Reason::Covered,
            at: jiff::Timestamp::UNIX_EPOCH,
        }];
        let mut vod = version(2, Origin::Vod, &[]);
        vod.map = (spans.iter())
            .map(|&(at, broadcast, length, estimated)| Span {
                at,
                broadcast,
                length,
                estimated,
            })
            .collect();
        program_of(&[vod], 2, &trash, &[vod_check])
    }

    #[track_caller]
    fn assert_plays_whole(program: &ProgramDto, until: f64) {
        let [piece] = &program.pieces[..] else {
            panic!("{:#?}", program.pieces);
        };
        assert_eq!((piece.start, piece.at, piece.broadcast), (1.19, 0.0, 1.19));
        assert!((piece.end - until).abs() < 0.001, "{piece:?}");
        assert_eq!((program.clock_end, program.length), (piece.end, piece.end));
    }

    #[test]
    fn a_vod_plays_in_place_before_a_late_recording_started() {
        let program = covering_a_late_recording(&[
            (0.0, 1.19, 2296.6, true),
            (2296.6, 2297.79, 6354.2, false),
        ]);
        assert_plays_whole(&program, 8651.99);
    }

    #[test]
    fn a_vod_plays_in_place_through_a_run_of_estimated_spans_after_a_recording_stopped() {
        let program = covering_a_late_recording(&[
            (0.0, 1.19, 8650.8, false),
            (8650.8, 8651.99, 100.0, true),
            (8750.8, 8751.99, 50.0, true),
        ]);
        assert_plays_whole(&program, 8801.99);
    }

    #[test]
    fn an_estimated_span_over_a_placed_one_follows_the_end() {
        // The VOD's own sound at 900 leaves no room for its 600-1000.
        let program = covering_a_late_recording(&[
            (0.0, 0.0, 600.0, false),
            (600.0, 600.0, 400.0, true),
            (1000.0, 900.0, 600.0, false),
        ]);
        assert_eq!(program.clock_end, 1500.0);
        let mut estimated = piece(1500.0, 1900.0, 2, 600.0, Vod);
        estimated.broadcast = 600.0;
        assert_eq!(
            program.pieces,
            [
                piece(0.0, 600.0, 2, 0.0, Vod),
                piece(900.0, 1500.0, 2, 1000.0, Vod),
                estimated,
            ]
        );

        // The recording still holds part of what the VOD's map estimates.
        let mut vod = version(2, Origin::Vod, &[(0.0, 1000.0), (1000.0, 1500.0)]);
        vod.map[1].estimated = true;
        let listed = [vod, version(1, Origin::Recording, &[(30.0, 1200.0)])];
        let checks = [check(2, 1, Verdict::Equivalent, &[])];
        let program = program_of(&listed, 2, &[], &checks);
        let mut estimated = piece(1200.0, 1700.0, 2, 1000.0, Vod);
        estimated.broadcast = 1000.0;
        assert_eq!(
            program.pieces,
            [
                piece(0.0, 1000.0, 2, 0.0, Vod),
                piece(1000.0, 1200.0, 1, 970.0, Recording),
                estimated,
            ]
        );
    }

    fn piece(start: f64, end: f64, version: u32, at: f64, source: SourceDto) -> PieceDto {
        PieceDto {
            start,
            end,
            version: id(version),
            at,
            sound: None,
            source,
            broadcast: start,
        }
    }

    fn program_of(
        listed: &[Version],
        representative: u32,
        trash: &[Trashed],
        checks: &[Check],
    ) -> ProgramDto {
        let versions = Versions {
            listed,
            representative: Some(id(representative)),
            trash,
        };
        program(&versions, checks, None, |version| {
            (version.id == id(9)).then_some(600.0)
        })
    }

    /// A VOD that lacks 1000-1200 and ends at 1800, a recording the person restored that runs
    /// to 1900, an excerpt of the recording over the cut, and a silence excerpt of its sound.
    fn crossing() -> (Vec<Version>, Vec<Check>) {
        let cut = Defect {
            kind: DefectKind::Cut,
            start: 1000.0,
            end: 1200.0,
        };
        let mute = Defect {
            kind: DefectKind::Silence,
            start: 1500.0,
            end: 1520.0,
        };
        let end = Defect {
            kind: DefectKind::MissingEnd,
            start: 1800.0,
            end: 1900.0,
        };
        let mut vod_check = check(2, 1, Verdict::Defects, &[cut, mute, end]);
        vod_check.outcome = Some(Outcome::Excerpted {
            kept: id(2),
            discarded: vec![id(1)],
            excerpts: vec![id(3), id(4)],
        });
        let mut silence = version(4, Origin::Excerpt, &[(1500.0, 1520.0)]);
        silence.kind = MediaKind::Audio;
        silence.defect = Some(DefectKind::Silence);
        let excerpt = version(3, Origin::Excerpt, &[(998.0, 1202.0)]);
        let listed = vec![
            version(2, Origin::Vod, &[(0.0, 1000.0), (1200.0, 1800.0)]),
            excerpt,
            silence,
            version(1, Origin::Recording, &[(0.0, 1900.0)]),
        ];
        (listed, vec![vod_check])
    }

    #[test]
    fn a_bar_across_a_vod_an_excerpt_and_a_recording_plays_each_file_in_turn() {
        let (listed, checks) = crossing();
        let program = program_of(&listed, 2, &[], &checks);
        assert_eq!(program.length, 1900.0);
        let mut overlay = piece(1500.0, 1520.0, 2, 1300.0, Recording);
        overlay.sound = Some(SoundDto {
            version: id(4),
            at: 0.0,
        });
        assert_eq!(
            program.pieces,
            [
                piece(0.0, 998.0, 2, 0.0, Vod),
                piece(998.0, 1202.0, 3, 0.0, Recording),
                // The VOD's map jumps over the cut, so its file goes on from 1002.
                piece(1202.0, 1500.0, 2, 1002.0, Vod),
                overlay,
                piece(1520.0, 1800.0, 2, 1320.0, Vod),
                piece(1800.0, 1900.0, 1, 1800.0, Recording),
            ]
        );
    }

    #[test]
    fn content_without_a_confident_place_plays_after_the_end() {
        let mut vod = version(2, Origin::Vod, &[(0.0, 1000.0), (1000.0, 1500.0)]);
        vod.map[1].estimated = true;
        let listed = [
            version(1, Origin::Recording, &[(30.0, 1200.0)]),
            vod,
            version(9, Origin::Recording, &[]),
        ];
        let checks = [check(2, 1, Verdict::Defects, &[])];
        let program = program_of(&listed, 1, &[], &checks);
        let mut estimated = piece(1200.0, 1700.0, 2, 1000.0, Vod);
        estimated.broadcast = 1000.0;
        let mut whole = piece(1700.0, 2300.0, 9, 0.0, Recording);
        whole.broadcast = 0.0;
        assert_eq!(
            program.pieces,
            [
                piece(0.0, 30.0, 2, 0.0, Vod),
                piece(30.0, 1200.0, 1, 0.0, Recording),
                estimated,
                whole,
            ]
        );
        assert_eq!(program.length, 2300.0);
    }

    #[test]
    fn a_fresh_workspace_keeps_a_representative_vod_where_its_map_says() {
        let (listed, _) = crossing();
        let program = program_of(&listed, 2, &[], &[]);
        assert_eq!(program.length, 1900.0);
        assert_eq!(program.pieces[0], piece(0.0, 998.0, 2, 0.0, Vod));
        assert_eq!(program.pieces[2], piece(1202.0, 1500.0, 2, 1002.0, Vod));
        // Another VOD still needs a comparison to place it.
        let listed = [
            version(1, Origin::Recording, &[(0.0, 100.0)]),
            version(2, Origin::Vod, &[(0.0, 100.0)]),
        ];
        let program = program_of(&listed, 1, &[], &[]);
        assert_eq!(program.length, 200.0);
    }

    #[test]
    fn one_version_plays_as_one_piece_on_its_own_clock() {
        let listed = [version(
            1,
            Origin::Recording,
            &[(12.0, 50.0), (50.0, 100.0)],
        )];
        let program = program_of(&listed, 1, &[], &[]);
        assert_eq!(program.pieces, [piece(12.0, 100.0, 1, 0.0, Recording)]);
        assert_eq!(program.length, 100.0);
    }

    #[test]
    fn a_reconnect_gap_stays_a_gap() {
        let listed = [version(1, Origin::Recording, &[(0.0, 50.0), (60.0, 100.0)])];
        let program = program_of(&listed, 1, &[], &[]);
        assert_eq!(
            program.pieces,
            [
                piece(0.0, 50.0, 1, 0.0, Recording),
                piece(60.0, 100.0, 1, 50.0, Recording),
            ]
        );
    }
}
