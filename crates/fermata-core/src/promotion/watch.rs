//! Reads an ended broadcast's watch page, and decides when to read it again.
//!
//! A post-live replay sets `videoDetails.isPostLiveDvr`, with `lengthSeconds` above zero and no
//! `approxDurationMs`. A processed archive drops the flag and lists `approxDurationMs` on its
//! adaptive formats. The P17 study saw both.

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::live::probe::start_timestamp;
use crate::youtube::chat;

/// Watching stops this long after the end.
pub const WATCH_WINDOW: SignedDuration = SignedDuration::from_hours(7 * 24);
/// YouTube may not archive a broadcast longer than this.
pub const ARCHIVED_AT_MOST: f64 = 12.0 * 3600.0;

/// What the watch page says about the broadcast.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum Watch {
    /// Still live.
    Live,
    /// YouTube serves the post-live replay.
    PostLive,
    /// The archive is processed.
    Processed,
    /// Ended, and neither a replay nor processed yet.
    Unprocessed,
    /// Private, deleted, or not playable.
    Unavailable,
    /// Members-only or age-restricted, so a signed-out page says nothing about processing.
    SignInRequired,
}

/// One read of the watch page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Probe {
    pub watch: Watch,
    /// The page lists the full chat replay.
    pub chat_replay: bool,
    /// When the broadcast went live.
    pub started: Option<Timestamp>,
    /// The shorter side of the largest video format the page lists, in pixels.
    pub height: Option<u32>,
}

/// Reads a watch page. Fails when the page has no player response or playability status, or asks
/// to sign in for a reason other than a private video, as a bot check does, since neither says
/// what became of the broadcast.
pub fn read(html: &str) -> Result<Probe, String> {
    let player = chat::assigned(html, "ytInitialPlayerResponse")
        .ok_or("the watch page has no ytInitialPlayerResponse")?;
    let status = player.get("playabilityStatus");
    let state = status
        .and_then(|status| status.get("status"))
        .and_then(Value::as_str)
        .ok_or("the watch page has no playability status")?;
    let reason = (status.and_then(|status| status.get("reason")))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let state = Some(state);
    let details = player.get("videoDetails");
    let flag = |name| details.and_then(|details| details.get(name)) == Some(&Value::Bool(true));
    let watch = if status.is_some_and(chat::needs_sign_in) {
        Watch::SignInRequired
    } else if state == Some("LIVE_STREAM_OFFLINE") {
        Watch::Unprocessed
    } else if state == Some("LOGIN_REQUIRED") && !reason.to_lowercase().contains("private") {
        return Err(format!("the watch page asks to sign in: {reason}"));
    } else if state != Some("OK") {
        Watch::Unavailable
    } else if flag("isLive") {
        Watch::Live
    } else if flag("isPostLiveDvr") {
        Watch::PostLive
    } else if processed(&player) {
        Watch::Processed
    } else {
        Watch::Unprocessed
    };
    // Before a broadcast airs, the page gives its schedule in the same place.
    let aired = state == Some("OK") && !flag("isUpcoming");
    Ok(Probe {
        watch,
        started: aired.then(|| start_timestamp(&player)).flatten(),
        chat_replay: chat::lists_replay(html),
        height: height(&player),
    })
}

/// YouTube can list only low renditions for a while after processing, so a VOD's save waits
/// for one as high as the representative.
fn height(player: &Value) -> Option<u32> {
    ["/streamingData/formats", "/streamingData/adaptiveFormats"]
        .into_iter()
        .filter_map(|pointer| player.pointer(pointer)?.as_array())
        .flatten()
        .filter_map(|format| {
            let side = |name| format.get(name)?.as_u64();
            u32::try_from(side("width")?.min(side("height")?)).ok()
        })
        .max()
}

/// Whether the page of an ended broadcast lists the processed archive.
pub(crate) fn processed(player: &Value) -> bool {
    let length = player
        .pointer("/videoDetails/lengthSeconds")
        .and_then(Value::as_str)
        .and_then(|length| length.parse::<u64>().ok());
    let durations = player
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .is_some_and(|formats| {
            formats
                .iter()
                .any(|format| format.get("approxDurationMs").is_some())
        });
    length.is_some_and(|length| length > 0) && durations
}

/// When to read the watch page after reading it at `now`: 5 minutes later in the first hour
/// after the end, 15 minutes later until 6 hours, then hourly. The last read is at the end of
/// [`WATCH_WINDOW`]. `None` once that has passed.
pub fn next_probe(ended: Timestamp, now: Timestamp) -> Option<Timestamp> {
    let last = ended + WATCH_WINDOW;
    if now >= last {
        return None;
    }
    let since = now.duration_since(ended);
    let every = if since < SignedDuration::from_hours(1) {
        SignedDuration::from_mins(5)
    } else if since < SignedDuration::from_hours(6) {
        SignedDuration::from_mins(15)
    } else {
        SignedDuration::from_hours(1)
    };
    Some((now + every).min(last))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A watch page with `player` as its player response and `data` as its initial data.
    pub(crate) fn page(player: &Value, data: &Value) -> String {
        format!(
            "<script>var ytInitialPlayerResponse = {player};</script>\
             <script>var ytInitialData = {data};</script>"
        )
    }

    pub(crate) fn player(status: &str, details: &Value, formats: bool) -> Value {
        let formats = if formats {
            serde_json::json!([{"itag": 251, "approxDurationMs": "612000"}])
        } else {
            serde_json::json!([{"itag": 251}])
        };
        serde_json::json!({
            "playabilityStatus": {"status": status},
            "videoDetails": details,
            "streamingData": {"adaptiveFormats": formats},
        })
    }

    pub(crate) fn replay_chat() -> Value {
        serde_json::json!({"contents": {"twoColumnWatchNextResults": {"conversationBar": {
            "liveChatRenderer": {"isReplay": true, "continuations": [
                {"reloadContinuationData": {"continuation": "token"}}
            ]}
        }}}})
    }

    fn read_page(status: &str, details: Value, formats: bool) -> Probe {
        read(&page(
            &player(status, &details, formats),
            &serde_json::json!({}),
        ))
        .unwrap()
    }

    #[test]
    fn the_post_live_replay_and_processing_read_from_the_player() {
        let replay = serde_json::json!({"isPostLiveDvr": true, "lengthSeconds": "612"});
        assert_eq!(read_page("OK", replay, true).watch, Watch::PostLive);
        let processed = serde_json::json!({"lengthSeconds": "612"});
        assert_eq!(
            read_page("OK", processed.clone(), true).watch,
            Watch::Processed
        );
        // A length alone never means processed.
        assert_eq!(read_page("OK", processed, false).watch, Watch::Unprocessed);
        let unmeasured = serde_json::json!({"lengthSeconds": "0"});
        assert_eq!(read_page("OK", unmeasured, true).watch, Watch::Unprocessed);
        let live = serde_json::json!({"isLive": true, "isPostLiveDvr": true});
        assert_eq!(read_page("OK", live, false).watch, Watch::Live);
    }

    #[test]
    fn a_page_that_will_not_play_is_unavailable_unless_it_needs_a_sign_in() {
        let none = serde_json::json!({});
        let private = serde_json::json!({"playabilityStatus": {
            "status": "LOGIN_REQUIRED", "reason": "This video is private"
        }});
        let probe = read(&page(&private, &serde_json::json!({}))).unwrap();
        assert_eq!(probe.watch, Watch::Unavailable);
        // A bot check, or a page without a status, says nothing about the broadcast.
        let bot = serde_json::json!({"playabilityStatus": {
            "status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you\u{2019}re not a bot"
        }});
        assert!(read(&page(&bot, &serde_json::json!({}))).is_err());
        assert!(read(&page(&serde_json::json!({}), &serde_json::json!({}))).is_err());
        assert_eq!(
            read_page("ERROR", none.clone(), false).watch,
            Watch::Unavailable
        );
        assert_eq!(
            read_page("LIVE_STREAM_OFFLINE", none, false).watch,
            Watch::Unprocessed
        );
        let members = serde_json::json!({
            "playabilityStatus": {"status": "UNPLAYABLE", "errorScreen": {
                "playerLegacyDesktopYpcOfferRenderer": {}
            }},
        });
        let probe = read(&page(&members, &serde_json::json!({}))).unwrap();
        assert_eq!(probe.watch, Watch::SignInRequired);
    }

    #[test]
    fn the_height_is_the_shorter_side_of_the_largest_listed_video() {
        let mut processed = player("OK", &serde_json::json!({"lengthSeconds": "612"}), true);
        let probe = read(&page(&processed, &serde_json::json!({}))).unwrap();
        assert_eq!(probe.height, None);
        processed["streamingData"]["adaptiveFormats"] = serde_json::json!([
            {"itag": 251, "approxDurationMs": "612000"},
            {"itag": 134, "width": 640, "height": 360, "approxDurationMs": "612000"},
            {"itag": 397, "width": 480, "height": 854, "approxDurationMs": "612000"},
        ]);
        let probe = read(&page(&processed, &serde_json::json!({}))).unwrap();
        assert_eq!(probe.height, Some(480));
    }

    #[test]
    fn the_replay_chat_reads_from_the_initial_data() {
        let processed = player("OK", &serde_json::json!({"lengthSeconds": "612"}), true);
        let probe = read(&page(&processed, &replay_chat())).unwrap();
        assert!(probe.chat_replay);
        let probe = read(&page(&processed, &serde_json::json!({}))).unwrap();
        assert!(!probe.chat_replay);
        assert!(read("<html></html>").is_err());
    }

    #[test]
    fn the_watch_page_is_read_less_often_as_time_passes() {
        let ended: Timestamp = "2026-12-01T00:00:00Z".parse().unwrap();
        let after = |minutes| ended + SignedDuration::from_mins(minutes);
        let gap =
            |minutes| next_probe(ended, after(minutes)).map(|at| at.duration_since(after(minutes)));
        assert_eq!(gap(0), Some(SignedDuration::from_mins(5)));
        assert_eq!(gap(59), Some(SignedDuration::from_mins(5)));
        assert_eq!(gap(60), Some(SignedDuration::from_mins(15)));
        assert_eq!(gap(6 * 60), Some(SignedDuration::from_hours(1)));
        let last = ended + WATCH_WINDOW;
        assert_eq!(
            next_probe(ended, last - SignedDuration::from_mins(10)),
            Some(last)
        );
        assert_eq!(next_probe(ended, last), None);
    }
}
