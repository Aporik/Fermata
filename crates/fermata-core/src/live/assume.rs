//! How a recording reaches YouTube's live stream, as the P17 live capture study and a later
//! measurement on 2026-12-25 found it. Each choice lives here alone, so a later measurement that
//! overturns one changes this file and its tests.
//!
//! - Transport: yt-dlp over HLS with `--hls-use-mpegts`, refusing anything but a live stream, and
//!   ffmpeg's `-live_start_index` to choose the first segment. It kept recording through a
//!   60-second encoder outage. DASH `--live-from-start` reached the start but ended with an error
//!   at the first missing fragment, at an outage and at every end, and left its fragments unmerged.
//! - Format: the video-only and audio-only HLS formats, unless the probe says that DVR is off.
//!   With DVR on, their playlists list the last hour, and those of the formats that carry both
//!   list 30 seconds. yt-dlp has one ffmpeg write the two into one MPEG-TS file, which a kill
//!   leaves readable. Only an H.264 video-only format counts, since ffmpeg writes VP9 into MPEG-TS
//!   as data that nothing plays. An audio recording takes the audio-only format whatever the probe
//!   says about DVR.
//! - Sync: the two playlists can open a segment or more apart, and ffmpeg starts each input at 0.
//!   `-isync 0` moves the second by the difference between their first timestamps. Unlike
//!   `-copyts`, it lets ffmpeg close a jump in the timestamps, as after an encoder outage.
//! - End: `-shortest` ends the part when either input does, as after one failed reload of its
//!   playlist, so the recorder reconnects. Without it ffmpeg goes on with the other input alone.
//! - Pace: `-http_persistent 0` opens a connection per segment, which kept a part that caught up
//!   on an hour at 55 segment requests a second or fewer. Runs that peaked at 111 to 131 got 401
//!   from YouTube, and ffmpeg skipped hundreds of segments and went on. Runs that peaked at 100 or
//!   fewer got none.
//! - Start: the playlist's [first segment](FIRST_INDEX), whether DVR is on or off. A recording
//!   that starts later than the playlist reaches misses the start, which the post-live replay or
//!   the VOD supplies.
//! - Clock: the HLS media sequence is 0 at the stream's first segment, and each segment lasts the
//!   playlist's target duration, so a segment starts at `sequence × target` broadcast seconds.
//!   That runs up to 2.5 seconds off the replay's time, since the first segment and those around
//!   an outage are shorter, and it leaves an encoder outage out of broadcast time, as the replay
//!   does. A place that had [not aired yet](not_yet_aired), or that shows the sequence
//!   [restarted](renumbered) on the same video ID, is dropped for the wall clock's estimate.
//! - Reconnects: one on the same video ID is a new part with its own span. A new video ID is a
//!   separate item, which the catalog already makes it.

use jiff::Timestamp;

use crate::youtube::download::Quality;

/// The playlist index of a recording's first part: the oldest segment the live playlist lists.
pub(super) const FIRST_INDEX: i64 = 0;
/// A reconnect starts this many seconds before the end of what was received.
pub(super) const OVERLAP: f64 = 10.0;
/// The segment length to count with when the probe did not give one. The shortest that YouTube
/// serves, so a backfill reaches further back and overlaps rather than leaves a hole.
pub(super) const SHORTEST_SEGMENT: f64 = 1.0;

/// The best H.264 video-only format.
const VIDEO: &str = "bv[vcodec^=avc1]";

/// The yt-dlp arguments that choose the transport and the first segment of one part.
pub(super) fn transport(index: i64) -> Vec<String> {
    let input = format!("-http_persistent 0 -live_start_index {index}");
    vec![
        "--hls-use-mpegts".into(),
        "--match-filters".into(),
        "live_status=is_live".into(),
        "--no-wait-for-video".into(),
        "--downloader-args".into(),
        format!("ffmpeg_i:{input}"),
        // For the second input, yt-dlp takes these instead of the ones above.
        "--downloader-args".into(),
        format!("ffmpeg_i2:{input} -isync 0"),
        "--downloader-args".into(),
        "ffmpeg_o:-shortest".into(),
    ]
}

/// The yt-dlp format of a part, given what the probe said about DVR. A height limit applies to
/// the shorter side, as for a saved video, and the smallest format serves when none fits.
pub(super) fn format(quality: Quality, dvr: Option<bool>) -> String {
    let (pair, muxed) = match quality {
        Quality::Best => (format!("{VIDEO}+ba"), "b".to_owned()),
        Quality::Height(limit) => {
            let (wide, tall) = (
                format!("[aspect_ratio>=1][height<={limit}]"),
                format!("[aspect_ratio<1][width<={limit}]"),
            );
            (
                format!("{VIDEO}{wide}+ba/{VIDEO}{tall}+ba"),
                format!("b{wide}/b{tall}/w"),
            )
        }
        // The audio is kept alone when the part is finalized.
        Quality::Audio => return "ba/w".into(),
    };
    if dvr == Some(false) {
        muxed
    } else {
        format!("{pair}/{muxed}")
    }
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

/// Whether a part's measured place, `at` broadcast seconds, is after the wall clock's time since
/// the stream started, where nothing had aired yet. `tolerance` allows for latency and clock
/// error. This computer's clock may be the wrong one, so it says nothing about later parts.
pub(super) fn not_yet_aired(at: f64, wall: Option<f64>, tolerance: f64) -> bool {
    wall.is_some_and(|wall| at > wall + tolerance)
}

/// Whether the media sequence started again: a part's measured place, `at` broadcast seconds, is
/// before what an earlier part received, `before`, less the reach of a reconnect from playlist
/// index `index`. Media sequences only grow on one stream, so this holds even after the encoder
/// paused, and later parts count from the new start too.
pub(super) fn renumbered(
    at: f64,
    index: i64,
    segment: Option<f64>,
    before: Option<f64>,
    tolerance: f64,
) -> bool {
    #[expect(clippy::cast_precision_loss, reason = "a playlist is far shorter")]
    let reach = (index < 0).then(|| {
        index.unsigned_abs() as f64 * segment.filter(|s| *s > 0.0).unwrap_or(LONGEST_SEGMENT)
    });
    before
        .zip(reach)
        .is_some_and(|(before, reach)| at < before - reach - tolerance)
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
    fn a_part_chooses_its_first_segment_over_hls() {
        let args = transport(-12).join(" ");
        assert!(args.contains("--hls-use-mpegts"));
        assert!(args.contains("live_status=is_live"));
        let input = "-http_persistent 0 -live_start_index -12";
        assert!(args.contains(&format!("ffmpeg_i:{input} ")));
        assert!(args.contains(&format!("ffmpeg_i2:{input} -isync 0")));
        assert!(!args.contains("live-from-start"));
    }

    #[test]
    fn a_part_takes_the_separate_formats_unless_dvr_is_off() {
        let limited = Quality::Height(720);
        for dvr in [Some(true), None] {
            assert_eq!(format(Quality::Best, dvr), "bv[vcodec^=avc1]+ba/b");
            assert_eq!(
                format(limited, dvr),
                "bv[vcodec^=avc1][aspect_ratio>=1][height<=720]+ba\
                 /bv[vcodec^=avc1][aspect_ratio<1][width<=720]+ba\
                 /b[aspect_ratio>=1][height<=720]/b[aspect_ratio<1][width<=720]/w"
            );
        }
        assert_eq!(format(Quality::Best, Some(false)), "b");
        assert_eq!(
            format(limited, Some(false)),
            "b[aspect_ratio>=1][height<=720]/b[aspect_ratio<1][width<=720]/w"
        );
        for dvr in [Some(true), None, Some(false)] {
            assert_eq!(format(Quality::Audio, dvr), "ba/w");
        }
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
    fn a_place_after_the_wall_clock_had_not_aired() {
        // ffmpeg's `start:` far past the time since the stream started.
        assert!(not_yet_aired(36_000.0, Some(700.0), 5.0));
        // The wall clock runs ahead after an encoder pause, which is no contradiction.
        assert!(!not_yet_aired(590.0, Some(900.0), 5.0));
        assert!(!not_yet_aired(36_000.0, None, 5.0));
    }

    #[test]
    fn a_place_before_the_reach_of_a_reconnect_was_renumbered() {
        // A reconnect 20 segments back after 600 seconds received lands near 580.
        assert!(!renumbered(585.0, -20, Some(1.0), Some(600.0), 5.0));
        assert!(renumbered(3.0, -20, Some(1.0), Some(600.0), 5.0));
        // A first part from the window start, and a part with nothing to check against.
        assert!(!renumbered(0.0, 0, Some(1.0), None, 5.0));
        assert!(!renumbered(3.0, -20, None, None, 5.0));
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
