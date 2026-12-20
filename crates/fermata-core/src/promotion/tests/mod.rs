mod corpus;
mod flow;
mod gate;

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{Comparator, Comparison, DefectKind, Part, Reason, TIME_SHARE, Verdict, seconds};
use crate::archive::Span;
use crate::import::Cancel;
use crate::test_media::synth::{Encoding, RATE, RECORDING, Sound, VOD, encode, render};

/// A piece of a recorded part or the candidate, in order.
#[derive(Clone, Copy, Debug)]
enum Piece {
    /// The broadcast between two of its seconds.
    Take(f64, f64),
    /// Digital silence over the broadcast between two of its seconds, as a copyright mute or a
    /// recorder's dropout.
    Mute(f64, f64),
    /// Seconds of silence off the broadcast clock.
    Lead(f64),
    /// Sound the broadcast never had.
    Other(&'static [(Sound, f64)]),
}

impl Piece {
    fn length(self) -> f64 {
        match self {
            Piece::Take(from, to) | Piece::Mute(from, to) => to - from,
            Piece::Lead(seconds) => seconds,
            Piece::Other(script) => script.iter().map(|(_, seconds)| seconds).sum(),
        }
    }
}

/// Why a case is uncertain.
#[derive(Clone, Copy, Debug)]
enum Why {
    LowMatch,
    NoAlignment,
    Unaligned,
}

impl Why {
    fn explains(self, reason: &Reason) -> bool {
        match self {
            Why::LowMatch => matches!(reason, Reason::LowMatch { .. }),
            Why::NoAlignment => matches!(reason, Reason::NoAlignment),
            Why::Unaligned => matches!(reason, Reason::Unaligned { .. }),
        }
    }
}

/// A corpus case.
#[derive(Clone, Copy, Debug)]
struct Case {
    broadcast: &'static [(Sound, f64)],
    /// The recorded parts, one file each, mapped where they take or mute the broadcast.
    parts: &'static [&'static [Piece]],
    vod: &'static [Piece],
    encoding: Encoding,
    /// Plays the candidate this much faster.
    speed: f64,
    verdict: Verdict,
    /// Required when uncertain.
    why: Option<Why>,
    defects: &'static [(DefectKind, f64, f64)],
}

/// A reported defect may reach this many seconds past an expected one, or fall short of it.
const SLACK: f64 = 3.0;
/// Seconds near the candidate's own edits where its map may be off.
const EDGE: f64 = 1.5;

fn comparator() -> Comparator {
    Comparator::in_folder(&crate::test_tools()).expect("ffmpeg is bundled")
}

fn ffmpeg() -> PathBuf {
    crate::process::bundled(&crate::test_tools(), "ffmpeg").expect("ffmpeg is bundled")
}

/// Seconds as samples.
fn samples(seconds: f64) -> usize {
    (seconds * RATE as f64).round() as usize
}

/// The samples of `pieces`, and the map of those on the broadcast clock.
fn assemble(pieces: &[Piece], broadcast: &[f32]) -> (Vec<f32>, Vec<Span>) {
    let mut sound = Vec::new();
    let mut map = Vec::new();
    for &piece in pieces {
        let at = sound.len() as f64 / RATE as f64;
        match piece {
            Piece::Take(from, to) => {
                sound.extend_from_slice(&broadcast[samples(from)..samples(to)]);
            }
            Piece::Mute(..) | Piece::Lead(_) => {
                sound.resize(sound.len() + samples(piece.length()), 0.0);
            }
            Piece::Other(script) => sound.extend(render(script)),
        }
        if let Piece::Take(from, to) | Piece::Mute(from, to) = piece {
            map.push(Span {
                at,
                broadcast: from,
                length: to - from,
                estimated: false,
            });
        }
    }
    (sound, map)
}

/// Writes the case's parts and candidate into `folder`, and returns the parts' maps and the
/// candidate's path.
fn write(case: &Case, broadcast: &[f32], folder: &Path) -> (Vec<(PathBuf, Vec<Span>)>, PathBuf) {
    let ffmpeg = ffmpeg();
    let parts = case
        .parts
        .iter()
        .enumerate()
        .map(|(index, pieces)| {
            let path = folder.join(format!("part-{index}.mka"));
            let (sound, map) = assemble(pieces, broadcast);
            encode(&ffmpeg, &sound, RECORDING, &path);
            (path, map)
        })
        .collect();
    let (mut candidate, _) = assemble(case.vod, broadcast);
    if case.speed != 1.0 {
        let length = (candidate.len() as f64 / case.speed) as usize;
        candidate = (0..length)
            .map(|index| {
                let source = index as f64 * case.speed;
                let (whole, part) = (source as usize, (source.fract()) as f32);
                let next = candidate.get(whole + 1).copied().unwrap_or(0.0);
                candidate[whole] * (1.0 - part) + next * part
            })
            .collect();
    }
    let extension = if case.encoding.video.is_some() {
        "mkv"
    } else {
        "mka"
    };
    let path = folder.join(format!("candidate.{extension}"));
    encode(&ffmpeg, &candidate, case.encoding, &path);
    (parts, path)
}

/// Compares as [`Comparator::compare`] does, with a limit no busy test machine reaches, so a
/// verdict never depends on load. The time-limit tests below check the limit itself.
fn compare(parts: &[(PathBuf, Vec<Span>)], candidate: &Path) -> Comparison {
    let parts: Vec<Part> = parts.iter().map(|(path, map)| Part { path, map }).collect();
    let limit = Some(Duration::from_secs(3600));
    comparator().compare_within(&parts, candidate, &Cancel::default(), false, limit)
}

/// The candidate's broadcast second at its own second `at`, from the case.
fn expected(case: &Case, at: f64) -> Option<f64> {
    let source = at * case.speed;
    let mut start = 0.0;
    for &piece in case.vod {
        let length = piece.length();
        if source < start + length {
            let inside = source - start >= EDGE && start + length - source >= EDGE;
            let from = match piece {
                Piece::Take(from, _) | Piece::Mute(from, _) => Some(from),
                _ => None,
            };
            return from.filter(|_| inside).map(|from| from + source - start);
        }
        start += length;
    }
    None
}

fn mapped(map: &[Span], at: f64) -> Option<f64> {
    map.iter()
        .find(|span| span.at <= at && at < span.at + span.length)
        .map(|span| span.broadcast + at - span.at)
}

/// Whether the broadcast second `at` is in `ranges`.
fn within(ranges: &[(f64, f64)], at: f64) -> bool {
    ranges.iter().any(|&(start, end)| start <= at && at < end)
}

/// The broadcast ranges that `pieces` take.
fn taken<'a>(pieces: impl IntoIterator<Item = &'a Piece>) -> Vec<(f64, f64)> {
    pieces
        .into_iter()
        .filter_map(|piece| match *piece {
            Piece::Take(from, to) => Some((from, to)),
            _ => None,
        })
        .collect()
}

fn check(name: &str, case: &Case) {
    let folder = tempfile::tempdir().unwrap();
    let broadcast = render(case.broadcast);
    let (parts, candidate) = write(case, &broadcast, folder.path());
    let comparison = compare(&parts, &candidate);
    eprintln!(
        "{name}: {:?} {:?} rate {:?}, {:.2} s, defects {:?}, map {:?}",
        comparison.verdict,
        comparison.reasons,
        comparison.match_rate,
        comparison.elapsed.as_secs_f64(),
        comparison.defects,
        comparison.map,
    );
    assert_eq!(comparison.verdict, case.verdict, "{name}");
    // A candidate that holds the representative's sound leaves none unmatched, so a lower VOD
    // may still go.
    if comparison.verdict == Verdict::Equivalent {
        assert!(
            comparison.unmatched < 2.0,
            "{name}: {} unmatched",
            comparison.unmatched
        );
    }
    assert!(Span::is_valid_map(&comparison.map), "{name}: invalid map");
    if comparison.verdict == Verdict::Uncertain {
        let why = case.why.expect("an uncertain case says why");
        assert!(
            comparison.reasons.iter().any(|reason| why.explains(reason)),
            "{name}: not {why:?}"
        );
        return;
    }
    for &(kind, start, end) in case.defects {
        assert!(
            comparison.defects.iter().any(|defect| defect.kind == kind
                && defect.start <= start + SLACK
                && defect.end >= end - SLACK),
            "{name}: no {kind:?} over {start}-{end}"
        );
    }
    for defect in &comparison.defects {
        assert!(
            case.defects
                .iter()
                .any(|&(kind, start, end)| kind == defect.kind
                    && defect.start >= start - SLACK
                    && defect.end <= end + SLACK),
            "{name}: unexpected {defect:?}"
        );
    }
    no_loss(name, case, &broadcast, &comparison);
    let mut at = 0.0;
    while at < comparison.candidate_length {
        if let Some(broadcast) = expected(case, at) {
            let found = mapped(&comparison.map, at);
            assert!(
                found.is_some_and(|found| (found - broadcast).abs() <= 0.25),
                "{name}: candidate second {at} maps to {found:?}, not {broadcast}"
            );
        }
        at += 2.0;
    }
}

/// Every audible tenth of a second that the parts record and the candidate lacks is in a defect,
/// except what the documented thresholds allow. Every second that only the candidate holds is in
/// its coverage.
fn no_loss(name: &str, case: &Case, broadcast: &[f32], comparison: &Comparison) {
    // Codecs move levels near the threshold by a few dB.
    let audible: Vec<bool> = levels(broadcast)
        .into_iter()
        .map(|level| level >= -57.0)
        .collect();
    let frames = audible.len();
    let recorded = taken(case.parts.iter().copied().flatten());
    let held = taken(case.vod);
    let lost: Vec<bool> = (0..frames)
        .map(|frame| {
            let at = (frame as f64 + 0.5) / 10.0;
            within(&recorded, at) && !within(&held, at)
        })
        .collect();
    let first_held =
        (0..frames).find(|&frame| !lost[frame] && within(&recorded, frame as f64 / 10.0));
    let last_held =
        (0..frames).rfind(|&frame| !lost[frame] && within(&recorded, frame as f64 / 10.0));
    let defects: Vec<(f64, f64)> = comparison
        .defects
        .iter()
        .filter(|defect| defect.kind != DefectKind::Reorder)
        .map(|defect| (defect.start, defect.end))
        .collect();
    let mut frame = 0;
    while frame < frames {
        if !lost[frame] {
            frame += 1;
            continue;
        }
        let end = (frame..frames)
            .find(|&other| !lost[other])
            .unwrap_or(frames);
        let heard: Vec<usize> = (frame..end).filter(|&at| audible[at]).collect();
        if let (Some(&first), Some(&last)) = (heard.first(), heard.last()) {
            let span = (last + 1 - first) as f64 / 10.0;
            let edge = first_held.is_none_or(|held| end <= held)
                || last_held.is_none_or(|held| frame > held);
            let allowed = span < 2.0 || (edge && span <= 5.0);
            if !allowed {
                for at in heard {
                    let time = (at as f64 + 0.5) / 10.0;
                    assert!(
                        within(&defects, time),
                        "{name}: lost {time} without a defect"
                    );
                }
            }
        }
        frame = end;
    }
    let covered: Vec<(f64, f64)> = comparison
        .coverage
        .candidate
        .iter()
        .map(|range| (range.start, range.end))
        .collect();
    for &(from, to) in &held {
        let mut at = from + EDGE;
        while at < to - EDGE {
            if !within(&recorded, at) {
                assert!(
                    within(&covered, at),
                    "{name}: candidate-only second {at} not covered"
                );
            }
            at += 0.5;
        }
    }
    // Sound the broadcast never had, where the map places it on the broadcast clock.
    let mut start = 0.0;
    for &piece in case.vod {
        if let Piece::Other(script) = piece {
            let levels = levels(&render(script));
            for frame in 2..levels.len().saturating_sub(2) {
                let at = start + (frame as f64 + 0.5) / 10.0;
                let clear = levels[frame - 2..=frame + 2]
                    .iter()
                    .all(|&level| level >= -60.0);
                if let Some(broadcast) = mapped(&comparison.map, at).filter(|_| clear) {
                    assert!(
                        within(&covered, broadcast),
                        "{name}: other sound at {at} not covered"
                    );
                }
            }
        }
        start += piece.length();
    }
}

/// Each tenth of a second's level in dBFS.
fn levels(samples: &[f32]) -> Vec<f32> {
    let (chunks, _) = samples.as_chunks::<{ RATE / 10 }>();
    chunks
        .iter()
        .map(|frame| {
            let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
            10.0 * power.max(1e-14).log10()
        })
        .collect()
}

/// Short media for the checks that do not need the corpus.
fn short_pair(folder: &Path, broadcast: &[(Sound, f64)]) -> (Vec<(PathBuf, Vec<Span>)>, PathBuf) {
    const SHORT: Case = Case {
        broadcast: &[],
        parts: &[&[Piece::Take(0.0, 30.0)]],
        vod: &[Piece::Take(0.0, 30.0)],
        encoding: VOD,
        speed: 1.0,
        verdict: Verdict::Equivalent,
        why: None,
        defects: &[],
    };
    write(&SHORT, &render(broadcast), folder)
}

#[test]
fn a_candidate_that_cannot_decode_is_uncertain() {
    let folder = tempfile::tempdir().unwrap();
    let (parts, _) = short_pair(folder.path(), &[(Sound::Talk(1), 30.0)]);
    let broken = folder.path().join("broken.mkv");
    std::fs::write(&broken, b"not a media file").unwrap();
    let comparison = compare(&parts, &broken);
    assert_eq!(comparison.verdict, Verdict::Uncertain);
    assert!(matches!(&comparison.reasons[..], [Reason::Decode { path, .. }] if *path == broken));
}

#[test]
fn a_part_without_sound_is_uncertain() {
    let folder = tempfile::tempdir().unwrap();
    let (_, candidate) = short_pair(folder.path(), &[(Sound::Talk(1), 30.0)]);
    let silent = folder.path().join("video.mkv");
    let status = std::process::Command::new(ffmpeg())
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=gray:size=64x36:rate=2:d=30",
        ])
        .args(["-c:v", "mpeg4"])
        .arg(&silent)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success());
    let map = [Span {
        at: 0.0,
        broadcast: 0.0,
        length: 30.0,
        estimated: false,
    }];
    let comparison = compare(&[(silent.clone(), map.to_vec())], &candidate);
    assert_eq!(comparison.verdict, Verdict::Uncertain);
    assert!(matches!(&comparison.reasons[..], [Reason::Decode { path, .. }] if *path == silent));
}

/// A candidate that ffmpeg reads from a connection that never sends.
fn stalled() -> (std::net::TcpListener, PathBuf) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    (listener, PathBuf::from(format!("tcp://{address}")))
}

#[test]
fn cancelling_stops_a_stalled_decode() {
    let folder = tempfile::tempdir().unwrap();
    let (parts, _) = short_pair(folder.path(), &[(Sound::Talk(1), 30.0)]);
    let parts: Vec<Part> = parts.iter().map(|(path, map)| Part { path, map }).collect();
    let (listener, candidate) = stalled();
    let cancel = Cancel::default();
    let comparison = std::thread::scope(|scope| {
        scope.spawn(|| {
            // ffmpeg has connected, and waits for sound that never comes.
            let _connection = listener.accept().unwrap();
            cancel.cancel();
        });
        comparator().compare_within(
            &parts,
            &candidate,
            &cancel,
            false,
            Some(Duration::from_secs(600)),
        )
    });
    assert_eq!(comparison.verdict, Verdict::Uncertain);
    assert_eq!(comparison.reasons, [Reason::Cancelled]);
    assert!(comparison.elapsed < Duration::from_secs(10));
}

#[test]
fn the_time_limit_stops_a_stalled_decode() {
    let folder = tempfile::tempdir().unwrap();
    let (parts, _) = short_pair(folder.path(), &[(Sound::Talk(1), 30.0)]);
    let parts: Vec<Part> = parts.iter().map(|(path, map)| Part { path, map }).collect();
    let (_listener, candidate) = stalled();
    let comparison = comparator().compare_within(
        &parts,
        &candidate,
        &Cancel::default(),
        false,
        Some(Duration::from_secs(1)),
    );
    assert_eq!(comparison.verdict, Verdict::Uncertain);
    assert!(matches!(comparison.reasons[..], [Reason::TimeLimit { .. }]));
    assert!(comparison.elapsed < Duration::from_secs(10));
}

#[test]
fn the_time_limit_stops_a_comparison() {
    let folder = tempfile::tempdir().unwrap();
    let (parts, candidate) = short_pair(folder.path(), &[(Sound::Talk(1), 30.0)]);
    let parts: Vec<Part> = parts.iter().map(|(path, map)| Part { path, map }).collect();
    let comparison = comparator().compare_within(
        &parts,
        &candidate,
        &Cancel::default(),
        false,
        Some(Duration::ZERO),
    );
    assert_eq!(comparison.verdict, Verdict::Uncertain);
    assert!(matches!(comparison.reasons[..], [Reason::TimeLimit { .. }]));
}

#[test]
fn a_cancelled_comparison_is_uncertain() {
    let folder = tempfile::tempdir().unwrap();
    let (parts, candidate) = short_pair(folder.path(), &[(Sound::Talk(1), 30.0)]);
    let parts: Vec<Part> = parts.iter().map(|(path, map)| Part { path, map }).collect();
    let cancel = Cancel::default();
    cancel.cancel();
    let comparison = comparator().compare(&parts, &candidate, &cancel);
    assert_eq!(comparison.verdict, Verdict::Uncertain);
    assert_eq!(comparison.reasons, [Reason::Cancelled]);
}

#[test]
fn a_silent_representative_has_nothing_to_compare() {
    let folder = tempfile::tempdir().unwrap();
    let (parts, candidate) = short_pair(folder.path(), &[(Sound::Silence, 30.0)]);
    let comparison = compare(&parts, &candidate);
    assert_eq!(comparison.verdict, Verdict::Uncertain);
    assert_eq!(comparison.reasons, [Reason::NoSound]);
}

/// Prints the comparison time per media hour. `mise run check:promotion` runs it in release.
#[test]
#[ignore = "takes minutes in a debug build"]
fn an_hour_compares_within_its_limit() {
    let mut script = Vec::new();
    for index in 0..30 {
        script.push((Sound::Talk(100 + index), 70.0));
        script.push((Sound::Song(100 + index % 7), 50.0));
    }
    let script: &'static [(Sound, f64)] = Box::leak(script.into_boxed_slice());
    let case = Case {
        broadcast: script,
        parts: &[&[Piece::Take(0.0, 1830.0)], &[Piece::Take(1820.0, 3600.0)]],
        vod: &[Piece::Lead(1.5), Piece::Take(0.0, 3600.0)],
        encoding: VOD,
        speed: 1.0,
        verdict: Verdict::Equivalent,
        why: None,
        defects: &[],
    };
    let folder = tempfile::tempdir().unwrap();
    let broadcast = render(case.broadcast);
    let (parts, candidate) = write(&case, &broadcast, folder.path());
    let comparison = compare(&parts, &candidate);
    let hours = comparison.candidate_length / 3600.0;
    eprintln!(
        "compared {:.2} media hours in {:.1} s ({:.1} s decoding): {:.1} s per media hour, \
         coverage {:.0} s of {:.0} s",
        hours,
        comparison.elapsed.as_secs_f64(),
        comparison.decoding.as_secs_f64(),
        comparison.elapsed.as_secs_f64() / hours,
        seconds(&comparison.coverage.candidate),
        comparison.recorded,
    );
    assert_eq!(comparison.verdict, Verdict::Equivalent, "{comparison:?}");
    assert!(comparison.elapsed < Duration::from_secs_f64(TIME_SHARE * 3600.0));
}
