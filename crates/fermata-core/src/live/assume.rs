//! What the P17 live capture study has not measured yet. Each assumption lives here alone, so a
//! measurement that overturns one changes this file and its tests.
//!
//! - Transport: yt-dlp over HLS with `--hls-use-mpegts`, refusing anything but a live stream, and
//!   ffmpeg's `-live_start_index` to choose the first segment. DASH `--live-from-start` is never
//!   used, since OshiArchive saw it lose fragments to 403s.
//! - Format: one HLS format that carries video and audio together, as YouTube's live formats do,
//!   so a part is one MPEG-TS file. Two formats would have yt-dlp merge them into a container
//!   that a kill leaves unreadable.
//! - Start: with DVR on, a recording starts at the playlist's first segment, the broadcast's
//!   start. With DVR off, it starts at the live edge, and the missing start is left to the
//!   post-live replay or the VOD.
//! - Clock: the HLS media sequence is 0 at the stream's actual start, and each segment lasts the
//!   playlist's target duration, so a segment starts at `sequence × target` broadcast seconds.
//!   A place that contradicts the wall clock or the reconnect, as when the sequence restarts on
//!   the same video ID, is dropped for the wall clock's estimate. See [`contradicted`].
//! - Reconnects: one on the same video ID is a new part with its own span. A new video ID is a
//!   separate item, which the catalog already makes it.

use jiff::Timestamp;

use crate::youtube::download::Quality;

/// ffmpeg's own default, three segments back from the end of the playlist.
const LIVE_EDGE: i64 = -3;
/// A reconnect starts this many seconds before the end of what was received.
pub(super) const OVERLAP: f64 = 10.0;
/// The segment length to count with when the probe did not give one. The shortest that YouTube
/// serves, so a backfill reaches further back and overlaps rather than leaves a hole.
pub(super) const SHORTEST_SEGMENT: f64 = 1.0;

/// The yt-dlp arguments that choose the transport and the first segment of one part.
pub(super) fn transport(index: i64) -> Vec<String> {
    vec![
        "--hls-use-mpegts".into(),
        "--match-filters".into(),
        "live_status=is_live".into(),
        "--no-wait-for-video".into(),
        "--downloader-args".into(),
        format!("ffmpeg_i:-live_start_index {index}"),
    ]
}

/// The yt-dlp format of a part, one format with both streams. A height limit applies to the
/// shorter side, as for a saved video, and the smallest format serves when none fits.
pub(super) fn format(quality: Quality) -> String {
    match quality {
        Quality::Best => "b".into(),
        Quality::Height(limit) => {
            format!("b[aspect_ratio>=1][height<={limit}]/b[aspect_ratio<1][width<={limit}]/w")
        }
        // The audio is kept alone when the part is finalized.
        Quality::Audio => "ba/w".into(),
    }
}

/// The playlist index of a recording's first part. `dvr` is `None` when the probe did not say.
pub(super) fn first_index(dvr: Option<bool>) -> i64 {
    if dvr == Some(false) { LIVE_EDGE } else { 0 }
}

/// The playlist index, counted back from its end, that a reconnect starts from when the stream
/// is `behind` seconds past what was received.
pub(super) fn backfill(behind: f64, segment: Option<f64>) -> i64 {
    let segment = segment.filter(|s| *s > 0.0).unwrap_or(SHORTEST_SEGMENT);
    let segments = ((behind.max(0.0) + OVERLAP) / segment).ceil();
    #[expect(clippy::cast_possible_truncation, reason = "a playlist is far shorter")]
    let segments = segments.min(1e9) as i64;
    -segments.max(1)
}

/// How far the live edge is past the end of what a part received, in seconds. Takes the larger
/// of the broadcast clock's answer and the time since the part last grew, so an error in either
/// widens the overlap rather than leaves a hole.
pub(super) fn behind(
    received_until: Option<f64>,
    stream_start: Option<Timestamp>,
    last_growth: Timestamp,
    now: Timestamp,
) -> f64 {
    let idle = seconds(last_growth, now);
    match (received_until, stream_start) {
        (Some(received), Some(start)) => idle.max(seconds(start, now) - received),
        _ => idle,
    }
}

/// Where a part's first segment falls on the broadcast clock, in seconds: its media sequence
/// times the segment length, else ffmpeg's `start:` of the stream, else the wall clock since the
/// stream's start.
pub(super) fn broadcast_at(
    first_sequence: Option<u64>,
    segment: Option<f64>,
    start: Option<f64>,
    began: Timestamp,
    stream_start: Option<Timestamp>,
) -> Option<f64> {
    measured_at(first_sequence, segment, start)
        .or_else(|| stream_start.map(|stream| seconds(stream, began).max(0.0)))
}

/// Where a part falls by its media sequence or ffmpeg's `start:`. `None` when only the wall
/// clock can say, which marks its span estimated.
pub(super) fn measured_at(
    first_sequence: Option<u64>,
    segment: Option<f64>,
    start: Option<f64>,
) -> Option<f64> {
    #[expect(clippy::cast_precision_loss, reason = "sequences stay far below 2^52")]
    let by_sequence = first_sequence
        .zip(segment.filter(|s| *s > 0.0))
        .map(|(sequence, segment)| sequence as f64 * segment);
    by_sequence.or(start.filter(|start| start.is_finite() && *start >= 0.0))
}

/// The segment length to count with when the probe did not give one and a reach must not fall
/// short: the longest that YouTube serves.
const LONGEST_SEGMENT: f64 = 5.0;

/// Whether a part's measured place, `at` broadcast seconds, cannot be where it aired. It can be
/// neither after the wall clock's time since the stream started, nor before what an earlier part
/// received, `before`, less the reach of a reconnect from playlist index `index`. `tolerance`
/// allows for latency and clock error. Media sequences only grow on one stream, so the second
/// bound holds even after the encoder paused.
pub(super) fn contradicted(
    at: f64,
    index: i64,
    segment: Option<f64>,
    wall: Option<f64>,
    before: Option<f64>,
    tolerance: f64,
) -> bool {
    let late = wall.is_some_and(|wall| at > wall + tolerance);
    #[expect(clippy::cast_precision_loss, reason = "a playlist is far shorter")]
    let reach = (index < 0).then(|| {
        index.unsigned_abs() as f64 * segment.filter(|s| *s > 0.0).unwrap_or(LONGEST_SEGMENT)
    });
    let early = before
        .zip(reach)
        .is_some_and(|(before, reach)| at < before - reach - tolerance);
    late || early
}

/// The media sequence of a segment URL: YouTube's `/sq/<n>/`, or else the number that ends its
/// file name. `None` for a playlist.
pub(super) fn sequence(url: &str) -> Option<u64> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    if let Some(at) = path.find("/sq/") {
        let digits: String = path[at + 4..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        return digits.parse().ok();
    }
    if path.contains(".m3u8") {
        return None;
    }
    let name = path.rsplit('/').next()?;
    let stem = name.split('.').next()?;
    let digits: String = stem
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

fn seconds(from: Timestamp, to: Timestamp) -> f64 {
    from.duration_until(to).as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds).unwrap()
    }

    #[test]
    fn dvr_starts_at_the_broadcast_start_and_no_dvr_at_the_live_edge() {
        assert_eq!(first_index(Some(true)), 0);
        assert_eq!(first_index(None), 0);
        assert_eq!(first_index(Some(false)), -3);
        let args = transport(-12).join(" ");
        assert!(args.contains("--hls-use-mpegts"));
        assert!(args.contains("live_status=is_live"));
        assert!(args.contains("ffmpeg_i:-live_start_index -12"));
        assert!(!args.contains("live-from-start"));
    }

    #[test]
    fn a_backfill_overlaps_what_was_received() {
        // 30 seconds behind with 2-second segments: 20 segments back.
        assert_eq!(backfill(30.0, Some(2.0)), -20);
        // An unknown length counts 1-second segments, which reaches further back.
        assert_eq!(backfill(30.0, None), -40);
        assert_eq!(backfill(0.0, Some(5.0)), -2);
        // A part that was catching up from the start is far behind the live edge.
        let behind = behind(Some(100.0), Some(at(0)), at(595), at(600));
        assert!((behind - 500.0).abs() < 1e-9);
        // Without the clock, the time since the part last grew decides.
        assert!((super::behind(None, None, at(570), at(600)) - 30.0).abs() < 1e-9);
    }

    #[test]
    fn a_part_starts_at_its_sequence_on_the_broadcast_clock() {
        assert_eq!(
            broadcast_at(Some(361), Some(2.0), Some(723.9), at(900), Some(at(0))),
            Some(722.0)
        );
        assert_eq!(
            broadcast_at(None, Some(2.0), Some(723.9), at(900), None),
            Some(723.9)
        );
        assert_eq!(
            broadcast_at(None, None, None, at(900), Some(at(0))),
            Some(900.0)
        );
        assert_eq!(broadcast_at(None, None, None, at(900), None), None);
    }

    #[test]
    fn a_place_that_did_not_air_there_is_contradicted() {
        // A reconnect 20 segments back after 600 seconds received lands near 580.
        assert!(!contradicted(
            585.0,
            -20,
            Some(1.0),
            Some(700.0),
            Some(600.0),
            5.0
        ));
        // The sequence restarted on the same video ID.
        assert!(contradicted(
            3.0,
            -20,
            Some(1.0),
            Some(700.0),
            Some(600.0),
            5.0
        ));
        // ffmpeg's `start:` far past the time since the stream started.
        assert!(contradicted(36_000.0, 0, None, Some(700.0), None, 5.0));
        // The wall clock runs ahead after an encoder pause, which is no contradiction.
        assert!(!contradicted(
            590.0,
            -30,
            Some(1.0),
            Some(900.0),
            Some(600.0),
            5.0
        ));
        // A first part from the window start, and a part with nothing to check against.
        assert!(!contradicted(0.0, 0, Some(1.0), Some(700.0), None, 5.0));
        assert!(!contradicted(3.0, -20, None, None, None, 5.0));
    }

    #[test]
    fn sequences_come_from_youtube_and_plain_segment_urls() {
        let youtube = "https://rr1---sn-x.googlevideo.com/videoplayback/id/abc.1/itag/301/\
            source/yt_live_broadcast/sq/12345/goap/clen%3D1/file/seg.ts";
        assert_eq!(sequence(youtube), Some(12345));
        assert_eq!(sequence("http://127.0.0.1:9/live/seg-0042.ts"), Some(42));
        assert_eq!(sequence("http://127.0.0.1:9/live/index.m3u8"), None);
        assert_eq!(sequence("http://127.0.0.1:9/live/init.mp4"), None);
    }
}
