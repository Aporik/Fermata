//! Measures the broadcast clock's zero (HLS media sequence 0) from a live stream's HLS manifest.
//!
//! P17 measured that the watch page's `startTimestamp` and yt-dlp's `release_timestamp` come 6.3
//! to 7.9 seconds after sequence 0's `EXT-X-PROGRAM-DATE-TIME`. Realtime chat counts message
//! offsets from sequence 0 by reading `EXT-X-PROGRAM-DATE-TIME` from the live media playlist and
//! projecting back by `sequence × segment` when the playlist starts past sequence 0, falling back
//! to `startTimestamp` when the manifest or date-time is unavailable.

use std::path::Path;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use ureq::Agent;

use super::part;
use super::probe::Airing;
use crate::youtube::http::{USER_AGENT, agent_with_timeout};

/// Short timeout so a slow manifest never delays starting chat or recording for long.
const TIMEOUT: Duration = Duration::from_secs(3);
/// Cap playlist reads in memory.
const LIMIT: u64 = 4 * 1024 * 1024;

/// The broadcast clock's zero for a recording of `airing` in `folder`: the one that its parts
/// already count from, without a request, else sequence 0's `EXT-X-PROGRAM-DATE-TIME` from
/// [`Airing::hls_manifest`], falling back to [`Airing::start`] (`startTimestamp`).
pub fn broadcast_start(folder: &Path, airing: &Airing) -> Option<Timestamp> {
    let measured = || origin(airing.hls_manifest.as_deref()?, airing.segment);
    (part::stream_start(folder))
        .or_else(measured)
        .or(airing.start)
}

/// Fetches `manifest_url` (master or media playlist) and computes the UTC timestamp of HLS media
/// sequence 0. `segment` is the watch page's `targetDurationSec` when known.
pub fn origin(manifest_url: &str, segment: Option<f64>) -> Option<Timestamp> {
    let agent = agent_with_timeout(TIMEOUT);
    origin_with(manifest_url, segment, |url| fetch(&agent, url))
}

fn origin_with(
    manifest_url: &str,
    segment: Option<f64>,
    mut fetch: impl FnMut(&str) -> Option<String>,
) -> Option<Timestamp> {
    if !is_http_url(manifest_url) {
        return None;
    }
    let body = fetch(manifest_url)?;
    if is_master(&body) {
        let media_url = media_playlist_url(&body, manifest_url)?;
        let media = fetch(&media_url)?;
        parse_origin(&media, segment)
    } else {
        parse_origin(&body, segment)
    }
}

fn fetch(agent: &Agent, url: &str) -> Option<String> {
    if !is_http_url(url) {
        return None;
    }
    let response = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .ok()?;
    response
        .into_body()
        .with_config()
        .limit(LIMIT)
        .read_to_string()
        .ok()
}

/// Whether `playlist` is an HLS master (multivariant) playlist.
fn is_master(playlist: &str) -> bool {
    let mut lines = playlist_lines(playlist);
    if lines.next() != Some("#EXTM3U") {
        return false;
    }
    lines.any(is_stream_inf)
}

/// The first variant media playlist URL listed by a master playlist, resolved against `base`.
fn media_playlist_url(master: &str, base: &str) -> Option<String> {
    let mut lines = playlist_lines(master);
    if lines.next() != Some("#EXTM3U") {
        return None;
    }
    let mut expect_uri = false;
    for line in lines {
        if is_stream_inf(line) {
            expect_uri = true;
        } else if expect_uri && !line.starts_with('#') {
            return resolve_url(base, line);
        }
    }
    None
}

/// Computes the UTC timestamp of HLS media sequence 0 from a media playlist.
///
/// Uses the first segment with `#EXT-X-PROGRAM-DATE-TIME`, or the first one after the last
/// `#EXT-X-DISCONTINUITY` when a discontinuity falls inside the playlist window. When that
/// segment's sequence is above 0, projects back by `sequence × step`, where `step` prefers
/// `segment` (the watch page's `targetDurationSec`, matching the recorder's placement), then the
/// playlist's median `#EXTINF` duration, then `#EXT-X-TARGETDURATION`.
pub(crate) fn parse_origin(playlist: &str, segment: Option<f64>) -> Option<Timestamp> {
    let mut lines = playlist_lines(playlist);
    if lines.next() != Some("#EXTM3U") {
        return None;
    }
    let mut media_sequence = 0u64;
    let mut segment_index = 0u64;
    let mut target = None::<f64>;
    let mut durations = Vec::new();
    let mut pending_date = None::<Timestamp>;
    let mut anchor = None::<(u64, Timestamp)>;
    let mut need_anchor = true;

    for line in lines {
        if is_stream_inf(line) {
            return None;
        }
        if let Some(value) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_sequence = value.trim().parse::<u64>().ok()?;
        } else if let Some(value) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target = value
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|d| d.is_finite() && *d > 0.0);
        } else if line == "#EXT-X-DISCONTINUITY" {
            need_anchor = true;
            pending_date = None;
        } else if let Some(value) = line.strip_prefix("#EXT-X-PROGRAM-DATE-TIME:") {
            pending_date = value
                .trim()
                .parse::<Timestamp>()
                .ok()
                .filter(|ts| *ts > Timestamp::UNIX_EPOCH);
        } else if let Some(value) = line.strip_prefix("#EXTINF:") {
            if let Some(duration) = value
                .split(',')
                .next()
                .and_then(|text| text.trim().parse::<f64>().ok())
                .filter(|d| d.is_finite() && *d > 0.0)
            {
                durations.push(duration);
            }
        } else if !line.starts_with('#') {
            let index = segment_index;
            segment_index = segment_index.checked_add(1)?;
            let date = pending_date.take();
            if need_anchor && let Some(date) = date {
                anchor = Some((index, date));
                need_anchor = false;
            }
        }
    }

    let (index, date) = anchor?;
    let sequence = media_sequence.checked_add(index)?;
    if sequence == 0 {
        return Some(date);
    }
    let step = segment
        .filter(|s| s.is_finite() && *s > 0.0)
        .or_else(|| median(&durations))
        .or(target)?;
    #[expect(clippy::cast_precision_loss, reason = "sequences stay far below 2^52")]
    let offset = sequence as f64 * step;
    let duration = SignedDuration::try_from_secs_f64(offset).ok()?;
    let origin = date.checked_sub(duration).ok()?;
    (origin > Timestamp::UNIX_EPOCH).then_some(origin)
}

fn playlist_lines(playlist: &str) -> impl Iterator<Item = &str> {
    playlist
        .strip_prefix('\u{feff}')
        .unwrap_or(playlist)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

fn is_stream_inf(line: &str) -> bool {
    line == "#EXT-X-STREAM-INF" || line.starts_with("#EXT-X-STREAM-INF:")
}

fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        f64::midpoint(sorted[mid - 1], sorted[mid])
    })
}

fn is_http_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !rest.is_empty()
}

/// Resolves `reference` against an HTTP(S) `base` URL, refusing non-HTTP(S) schemes.
fn resolve_url(base: &str, reference: &str) -> Option<String> {
    if reference.is_empty() {
        return None;
    }
    if is_http_url(reference) {
        return Some(reference.to_owned());
    }
    let (scheme, rest) = base.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    // Reject explicit non-HTTP(S) schemes such as `file:` or `data:`.
    let before_delim = reference.split(['/', '?', '#']).next().unwrap_or("");
    if before_delim.contains(':') {
        return None;
    }
    if reference.starts_with("//") {
        return Some(format!("{scheme}:{reference}"));
    }
    let (authority, base_path_and_query) = match rest.find(['/', '?', '#']) {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return None;
    }
    let (ref_path, ref_suffix) = match reference.find(['?', '#']) {
        Some(at) => (&reference[..at], &reference[at..]),
        None => (reference, ""),
    };
    let combined = if ref_path.starts_with('/') {
        ref_path.to_owned()
    } else {
        let base_path = base_path_and_query.split(['?', '#']).next().unwrap_or("");
        let dir = match base_path.rfind('/') {
            Some(slash) => &base_path[..=slash],
            None => "/",
        };
        format!("{dir}{ref_path}")
    };
    let normalized = normalize_path(&combined);
    Some(format!("{scheme}://{authority}{normalized}{ref_suffix}"))
}

fn normalize_path(path: &str) -> String {
    let trailing = path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..");
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                let _ = segments.pop();
            }
            other => segments.push(other),
        }
    }
    let mut out = String::from("/");
    out.push_str(&segments.join("/"));
    if trailing && !segments.is_empty() {
        out.push('/');
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn ts(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    /// Serves fixed responses to `count` HTTP GET requests on localhost, then exits.
    fn serve(routes: Vec<(String, &'static str, String)>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let expected = routes.len();
        let handle = thread::spawn(move || {
            for _ in 0..expected {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut header = String::new();
                while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                    header.clear();
                }
                let path = request_line.split_whitespace().nth(1).unwrap_or("/");
                let (status, body) = routes
                    .iter()
                    .find(|(route, _, _)| route == path)
                    .map_or(("404 Not Found", ""), |(_, status, body)| {
                        (*status, body.as_str())
                    });
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        (base, handle)
    }

    #[test]
    fn sequence_zero_uses_program_date_time_directly() {
        let playlist = "\
#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:00:00.250+00:00
#EXTINF:0.570,
https://example.invalid/sq/0/seg.ts
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:00:00.820+00:00
#EXTINF:2.000,
https://example.invalid/sq/1/seg.ts
";
        assert_eq!(
            parse_origin(playlist, Some(2.0)),
            Some(ts("2026-12-18T10:00:00.250Z"))
        );
        // Even without a known segment duration, sequence 0 needs no projection.
        assert_eq!(
            parse_origin(playlist, None),
            Some(ts("2026-12-18T10:00:00.250Z"))
        );
    }

    #[test]
    fn late_playlist_projects_back_by_sequence_times_segment() {
        let playlist = "\
#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:3
#EXT-X-MEDIA-SEQUENCE:76
#EXTINF:2.000,
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:02:32.000+00:00
seg-76.ts
#EXTINF:2.000,
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:02:34.000+00:00
seg-77.ts
#EXTINF:2.100,
seg-78.ts
";
        // Watch page targetDurationSec (2.0) matches the recorder's placement.
        assert_eq!(
            parse_origin(playlist, Some(2.0)),
            Some(ts("2026-12-18T10:00:00.000Z"))
        );
        // Without watch page targetDurationSec, median #EXTINF (2.0) avoids #EXT-X-TARGETDURATION
        // integer ceiling rounding (3).
        assert_eq!(
            parse_origin(playlist, None),
            Some(ts("2026-12-18T10:00:00.000Z"))
        );
        // Without #EXTINF either, falls back to #EXT-X-TARGETDURATION.
        let target_only = "\
#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:10
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:00:20.000Z
seg-10.ts
";
        assert_eq!(
            parse_origin(target_only, None),
            Some(ts("2026-12-18T10:00:00.000Z"))
        );
    }

    #[test]
    fn parses_non_utc_offset_without_colon_and_later_segment_anchor() {
        let playlist = "\u{feff}\
#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:10
#EXTINF:2.0,
seg-10.ts
#EXTINF:2.0,
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T19:00:22.500+0900
seg-11.ts
";
        // Segment index 1 -> sequence 11 -> 22 seconds after sequence 0.
        assert_eq!(
            parse_origin(playlist, Some(2.0)),
            Some(ts("2026-12-18T10:00:00.500Z"))
        );
    }

    #[test]
    fn discontinuity_anchors_to_the_post_outage_segment() {
        let playlist = "\
#EXTM3U
#EXT-X-TARGETDURATION:5
#EXT-X-MEDIA-SEQUENCE:41
#EXT-X-DISCONTINUITY-SEQUENCE:0
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:03:25.000Z
#EXTINF:5.0,
seg-41.ts
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:03:30.000Z
#EXTINF:5.0,
seg-42.ts
#EXT-X-DISCONTINUITY
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:04:27.000Z
#EXTINF:5.0,
seg-43.ts
";
        // Sequence 43 sits at broadcast second 215 (43 * 5) and aired at 10:04:27Z, so the
        // post-outage broadcast clock zero is 10:00:52Z.
        assert_eq!(
            parse_origin(playlist, Some(5.0)),
            Some(ts("2026-12-18T10:00:52.000Z"))
        );
        // A discontinuity with no date-time after it keeps the earlier anchor.
        let undated_after = "\
#EXTM3U
#EXT-X-TARGETDURATION:5
#EXT-X-MEDIA-SEQUENCE:41
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:03:25.000Z
#EXTINF:5.0,
seg-41.ts
#EXT-X-DISCONTINUITY
#EXTINF:5.0,
seg-42.ts
";
        assert_eq!(
            parse_origin(undated_after, Some(5.0)),
            Some(ts("2026-12-18T10:00:00.000Z"))
        );
    }

    #[test]
    fn master_playlist_follows_first_variant_and_resolves_relative_urls() {
        let master = "\
#EXTM3U
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-STREAM-INF:BANDWIDTH=500000
variants/low.m3u8?token=abc
#EXT-X-STREAM-INF:BANDWIDTH=2000000
variants/high.m3u8
";
        let media = "\
#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:5
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:00:10.000Z
#EXTINF:2.0,
seg-5.ts
";
        let mut seen = Vec::new();
        let origin = origin_with("https://host.invalid/live/master.m3u8", Some(2.0), |url| {
            seen.push(url.to_owned());
            match url {
                "https://host.invalid/live/master.m3u8" => Some(master.to_owned()),
                "https://host.invalid/live/variants/low.m3u8?token=abc" => Some(media.to_owned()),
                _ => None,
            }
        });
        assert_eq!(origin, Some(ts("2026-12-18T10:00:00.000Z")));
        assert_eq!(
            seen,
            [
                "https://host.invalid/live/master.m3u8",
                "https://host.invalid/live/variants/low.m3u8?token=abc",
            ]
        );
    }

    #[test]
    fn broadcast_start_reads_http_manifest_and_falls_back_to_start_timestamp() {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000\nmedia.m3u8\n";
        let media = "\
#EXTM3U
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:00:00.000Z
#EXTINF:2.0,
seg-0.ts
";
        let (base, server) = serve(vec![
            ("/master.m3u8".into(), "200 OK", master.into()),
            ("/media.m3u8".into(), "200 OK", media.into()),
        ]);
        let start_timestamp = ts("2026-12-18T10:00:07.200Z");
        let folder = tempfile::tempdir().unwrap();
        let broadcast_start = |airing: &Airing| broadcast_start(folder.path(), airing);
        let airing = Airing {
            start: Some(start_timestamp),
            dvr: Some(true),
            segment: Some(2.0),
            hls_manifest: Some(format!("{base}/master.m3u8")),
        };
        assert_eq!(broadcast_start(&airing), Some(ts("2026-12-18T10:00:00Z")));
        server.join().unwrap();

        // When the manifest server fails or lacks program date-time, fall back to `startTimestamp`.
        let (base, server) = serve(vec![(
            "/fail.m3u8".into(),
            "503 Service Unavailable",
            "".into(),
        )]);
        let failed = Airing {
            hls_manifest: Some(format!("{base}/fail.m3u8")),
            ..airing.clone()
        };
        assert_eq!(broadcast_start(&failed), Some(start_timestamp));
        server.join().unwrap();

        let without_manifest = Airing {
            hls_manifest: None,
            ..airing
        };
        assert_eq!(broadcast_start(&without_manifest), Some(start_timestamp));
    }

    #[test]
    fn a_resumed_recording_keeps_the_zero_of_its_newest_part_and_asks_nothing() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let airing = Airing {
            start: Some(ts("2026-12-18T10:00:07.200Z")),
            hls_manifest: Some(format!(
                "http://{}/live.m3u8",
                listener.local_addr().unwrap()
            )),
            ..Airing::default()
        };
        let folder = tempfile::tempdir().unwrap();
        let zero = ts("2026-12-18T10:00:00Z");
        for (number, stream_start) in [
            (1, Some(ts("2026-12-18T09:00:00Z"))),
            (2, Some(zero)),
            (3, None),
        ] {
            let record = part::Record {
                stream_start,
                ..part::Record::default()
            };
            part::write(folder.path(), number, &record).unwrap();
        }
        assert_eq!(broadcast_start(folder.path(), &airing), Some(zero));
        let asked = listener.accept().map(|_| ());
        assert_eq!(asked.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    #[test]
    fn missing_date_time_or_malformed_playlist_returns_none() {
        let no_pdt = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.0,\nseg-0.ts\n";
        assert_eq!(parse_origin(no_pdt, Some(2.0)), None);
        let bad_seq = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:nope\n#EXT-X-PROGRAM-DATE-TIME:2026-12-18T10:00:00Z\nseg.ts\n";
        assert_eq!(parse_origin(bad_seq, Some(2.0)), None);
        let epoch_pdt = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PROGRAM-DATE-TIME:1970-01-01T00:00:00Z\nseg.ts\n";
        assert_eq!(parse_origin(epoch_pdt, Some(2.0)), None);
        assert_eq!(parse_origin("not a playlist", Some(2.0)), None);
    }

    #[test]
    fn resolves_relative_and_rejects_non_http_urls() {
        let base = "https://host.invalid/a/b/master.m3u8?x=1";
        assert_eq!(
            resolve_url(base, "media.m3u8").as_deref(),
            Some("https://host.invalid/a/b/media.m3u8")
        );
        assert_eq!(
            resolve_url(base, "../c/media.m3u8?k=2").as_deref(),
            Some("https://host.invalid/a/c/media.m3u8?k=2")
        );
        assert_eq!(
            resolve_url(base, "/root/media.m3u8").as_deref(),
            Some("https://host.invalid/root/media.m3u8")
        );
        assert_eq!(
            resolve_url(base, "//cdn.invalid/media.m3u8").as_deref(),
            Some("https://cdn.invalid/media.m3u8")
        );
        assert_eq!(
            resolve_url(base, "https://other.invalid/m.m3u8").as_deref(),
            Some("https://other.invalid/m.m3u8")
        );
        assert_eq!(resolve_url(base, "file:///etc/passwd"), None);
    }
}
