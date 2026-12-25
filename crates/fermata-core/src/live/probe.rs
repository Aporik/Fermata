//! Asks a stream's watch page whether it is live, through the InnerTube pacer.
//!
//! A private or deleted video is the end of its stream. `LOGIN_REQUIRED` without a private
//! message, as for a members-only or age-restricted stream or an expired session, tells nothing,
//! like a network error.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::Value;

use super::recorder::Ended;
use crate::lock;
use crate::promotion::watch::processed;
use crate::youtube::account::{Account, Session};
use crate::youtube::chat::page::assigned;
use crate::youtube::chat::{Http, Request, Transport, TransportError};
use crate::youtube::{Backoff, Pacer};

/// What a watch page said about its stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Live(Airing),
    Upcoming {
        scheduled: Option<Timestamp>,
    },
    /// An official YouTube Station, which Fermata neither records nor saves. An ordinary stream that
    /// runs around the clock is [`Self::Live`].
    Station,
    Ended {
        replay: Replay,
        /// When the stream went live.
        started: Option<Timestamp>,
    },
    /// The video turned private or was deleted, which ends its stream.
    Gone {
        private: bool,
    },
    /// The probe could not tell. Says why.
    Unknown(Unknown),
}

/// What YouTube serves of a stream that ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replay {
    /// Nothing yet. YouTube has shown such a page for a stream that went on.
    None,
    /// The replay from the live playlist, before processing.
    PostLive,
    /// The processed archive.
    Processed,
}

/// A start that a watch page gave a broadcast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BroadcastTime {
    Scheduled(Timestamp),
    Started(Timestamp),
}

impl Status {
    /// Whether one page settles that there is nothing more to record. YouTube serves a replay only
    /// once it closed the broadcast, a private or deleted video cannot go on, and a Station is never
    /// recorded.
    pub fn is_final(&self) -> bool {
        matches!(
            self,
            Self::Gone { .. }
                | Self::Station
                | Self::Ended {
                    replay: Replay::PostLive | Replay::Processed,
                    ..
                }
        )
    }

    /// How the stream ended, once this page settles it or the one before said that it ended too,
    /// as `ended_before` says.
    pub fn ended(&self, ended_before: bool) -> Option<Ended> {
        match self {
            Self::Gone { private } => Some(Ended::Gone { private: *private }),
            Self::Station => Some(Ended::Station),
            Self::Ended { replay, .. } if self.is_final() || ended_before => {
                Some(Ended::Stream(*replay))
            }
            _ => None,
        }
    }

    /// The start that the watch page gave: the scheduled one before the stream airs, then the actual
    /// one.
    pub fn broadcast_time(&self) -> Option<BroadcastTime> {
        match self {
            Self::Live(Airing {
                start: Some(at), ..
            })
            | Self::Ended {
                started: Some(at), ..
            } => Some(BroadcastTime::Started(*at)),
            Self::Upcoming {
                scheduled: Some(at),
            } => Some(BroadcastTime::Scheduled(*at)),
            _ => None,
        }
    }
}

/// Why a probe could not tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// The page asks for a sign-in, as for a members-only or age-restricted stream.
    SignIn,
    /// The context backs off, so nothing was sent, or YouTube limited the request.
    Limited,
    Network,
    /// YouTube answered with a page that this probe cannot read.
    Unreadable,
}

/// What a live stream's watch page tells about its recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Airing {
    /// The stream's start time: `startTimestamp` from the watch page until [`super::broadcast_start`]
    /// replaces it with HLS sequence 0's `EXT-X-PROGRAM-DATE-TIME`.
    pub start: Option<Timestamp>,
    pub dvr: Option<bool>,
    /// The HLS segment length in seconds.
    pub segment: Option<f64>,
    /// The live HLS manifest URL from the watch page, used to measure sequence 0's
    /// `EXT-X-PROGRAM-DATE-TIME`.
    pub hls_manifest: Option<String>,
}

/// One probe.
#[derive(Clone, Debug, PartialEq)]
pub struct Probed {
    pub status: Status,
    pub start: Timestamp,
    pub took: Duration,
    /// `None` when nothing was sent or no response arrived.
    pub http: Option<u16>,
    /// A request went out, so the probe counts in the InnerTube budget.
    pub sent: bool,
    pub signed_in: bool,
    /// The end of the backoff that the probe's context is in afterwards.
    pub backoff_until: Option<Timestamp>,
}

/// How a probe takes its pacer slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pace {
    /// At once, as for the first probe of a stream that airs now. See [`Pacer::take_first`].
    First,
    /// Spaced from the request before it.
    #[default]
    Paced,
}

/// Asks watch pages. Tests stand in a fake.
pub trait Probe: Send + Sync {
    /// Waits for a pacer slot as `pace` says and asks once, signed in when `signed_in`. `None` once
    /// `stopped` returns `true` before a slot came.
    fn probe(
        &self,
        video: &str,
        signed_in: bool,
        pace: Pace,
        stopped: &dyn Fn() -> bool,
    ) -> Option<Probed>;
}

/// Makes the transport that sends signed in as a session.
type Signed = Box<dyn Fn(&Session) -> Box<dyn Transport> + Send + Sync>;

/// Probes through the pacer that the monitor shares. Anonymous probes share the anonymous
/// InnerTube context's backoff, and signed-in ones the account's.
pub struct Prober {
    pacer: Arc<Pacer>,
    backoff: Arc<Mutex<Backoff>>,
    account: Arc<dyn Account + Send>,
    anonymous: Box<dyn Transport>,
    signed: Signed,
}

impl Prober {
    pub fn new(
        pacer: Arc<Pacer>,
        backoff: Arc<Mutex<Backoff>>,
        account: Arc<dyn Account + Send>,
    ) -> Self {
        Self {
            pacer,
            backoff,
            account,
            anonymous: Box::new(Http::default()),
            signed: Box::new(|session| Box::new(Http::signed_in(session))),
        }
    }
}

impl Probe for Prober {
    fn probe(
        &self,
        video: &str,
        signed_in: bool,
        pace: Pace,
        stopped: &dyn Fn() -> bool,
    ) -> Option<Probed> {
        let backoff = if signed_in {
            self.account.backoff()
        } else {
            &*self.backoff
        };
        let start = Timestamp::now();
        let unsent = |status| Probed {
            status: Status::Unknown(status),
            start,
            took: Duration::ZERO,
            http: None,
            sent: false,
            signed_in,
            backoff_until: lock(backoff).until(start),
        };
        if lock(backoff).until(start).is_some() {
            return Some(unsent(Unknown::Limited));
        }
        let session = if signed_in {
            match self.account.session() {
                Some(session) => Some(session),
                None => return Some(unsent(Unknown::SignIn)),
            }
        } else {
            None
        };
        let taken = match pace {
            Pace::First => self.pacer.take_first(&Timestamp::now, stopped),
            Pace::Paced => self.pacer.take(&Timestamp::now, stopped),
        };
        if !taken {
            return None;
        }
        let start = Timestamp::now();
        let began = Instant::now();
        let signed;
        let transport = match &session {
            Some(session) => {
                signed = (self.signed)(session);
                signed.as_ref()
            }
            None => self.anonymous.as_ref(),
        };
        let response = transport.send(&Request::Watch {
            video: video.to_owned(),
        });
        let took = began.elapsed();
        let (status, http) = match response {
            Ok(html) => {
                lock(backoff).succeeded(start);
                (status(&html), Some(200))
            }
            Err(TransportError::Status(code @ (403 | 429))) => {
                lock(backoff).throttled(Timestamp::now());
                (Status::Unknown(Unknown::Limited), Some(code))
            }
            Err(TransportError::Status(code)) => (Status::Unknown(Unknown::Network), Some(code)),
            Err(TransportError::Unsigned) => (Status::Unknown(Unknown::SignIn), None),
            Err(TransportError::HeldBack) => (Status::Unknown(Unknown::Limited), None),
            Err(TransportError::Network(_)) => (Status::Unknown(Unknown::Network), None),
        };
        let backoff_until = lock(backoff).until(Timestamp::now());
        Some(Probed {
            status,
            start,
            took,
            http,
            sent: true,
            signed_in,
            backoff_until,
        })
    }
}

/// Reads a watch page.
pub fn status(html: &str) -> Status {
    let Some(player) = assigned(html, "ytInitialPlayerResponse") else {
        return Status::Unknown(Unknown::Unreadable);
    };
    let playability = player.get("playabilityStatus");
    let code = playability
        .and_then(|status| status.get("status"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let details = player.get("videoDetails");
    let flag = |name| {
        details
            .and_then(|details| details.get(name))
            .and_then(Value::as_bool)
    };
    let said = playability.map(messages).unwrap_or_default().to_lowercase();
    match code {
        "LOGIN_REQUIRED" if said.contains("private") => return Status::Gone { private: true },
        "LOGIN_REQUIRED" | "AGE_CHECK_REQUIRED" | "CONTENT_CHECK_REQUIRED" => {
            return Status::Unknown(Unknown::SignIn);
        }
        "ERROR" if details.is_none() => {
            return Status::Gone {
                private: said.contains("private"),
            };
        }
        "UNPLAYABLE" if said.contains("member") => return Status::Unknown(Unknown::SignIn),
        "OK" | "LIVE_STREAM_OFFLINE" | "UNPLAYABLE" | "ERROR" => {}
        _ => return Status::Unknown(Unknown::Unreadable),
    }
    let on_air = flag("isLive") == Some(true)
        || broadcast(&player, "isLiveNow").and_then(Value::as_bool) == Some(true);
    if on_air && code == "OK" {
        if is_station(html) {
            return Status::Station;
        }
        let segment = player
            .pointer("/streamingData/adaptiveFormats")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find_map(|format| format.get("targetDurationSec").and_then(Value::as_f64))
            .filter(|segment| *segment > 0.0);
        let hls_manifest = player
            .pointer("/streamingData/hlsManifestUrl")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .map(str::to_owned);
        return Status::Live(Airing {
            start: start_timestamp(&player),
            dvr: flag("isLiveDvrEnabled"),
            segment,
            hls_manifest,
        });
    }
    if flag("isUpcoming") == Some(true) || code == "LIVE_STREAM_OFFLINE" {
        let slate = playability.and_then(|status| {
            status.pointer(
                "/liveStreamability/liveStreamabilityRenderer/offlineSlate/\
                 liveStreamOfflineSlateRenderer/scheduledStartTime",
            )
        });
        let scheduled = slate
            .and_then(Value::as_str)
            .and_then(|seconds| seconds.parse::<i64>().ok())
            .and_then(|seconds| Timestamp::from_second(seconds).ok())
            .or_else(|| start_timestamp(&player));
        return Status::Upcoming { scheduled };
    }
    if code != "OK" {
        return Status::Unknown(Unknown::Unreadable);
    }
    let replay = if flag("isPostLiveDvr") == Some(true) {
        Replay::PostLive
    } else if processed(&player) {
        Replay::Processed
    } else {
        Replay::None
    };
    Status::Ended {
        replay,
        started: start_timestamp(&player),
    }
}

fn broadcast<'a>(player: &'a Value, name: &str) -> Option<&'a Value> {
    player
        .pointer("/microformat/playerMicroformatRenderer/liveBroadcastDetails")?
        .get(name)
}

/// `startTimestamp`: the scheduled start until the stream airs, then the actual one.
pub(crate) fn start_timestamp(player: &Value) -> Option<Timestamp> {
    broadcast(player, "startTimestamp")?.as_str()?.parse().ok()
}

/// Whether the page of a live stream calls it a Station. Watch pages are asked for in English.
fn is_station(html: &str) -> bool {
    assigned(html, "ytInitialData").is_some_and(|data| {
        data.pointer("/playerOverlays/playerOverlayRenderer/liveIndicatorText/simpleText")
            .and_then(Value::as_str)
            == Some("Station")
    })
}

/// The reason and messages a refusal shows, in one string.
fn messages(status: &Value) -> String {
    let mut text = String::new();
    let mut add = |value: Option<&Value>| {
        if let Some(value) = value.and_then(Value::as_str) {
            text.push_str(value);
            text.push('\n');
        }
    };
    add(status.get("reason"));
    for message in status
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        add(Some(message));
    }
    let subreason = status.pointer("/errorScreen/playerErrorMessageRenderer/subreason");
    for run in subreason
        .and_then(|subreason| subreason.get("runs"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        add(run.get("text"));
    }
    add(subreason.and_then(|subreason| subreason.get("simpleText")));
    text
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A watch page whose player response is `player`.
    pub(crate) fn page(player: &Value) -> String {
        format!("<script>var ytInitialPlayerResponse = {player};</script>")
    }

    fn ended(replay: Replay) -> Status {
        Status::Ended {
            replay,
            started: None,
        }
    }

    pub(crate) fn live(start: &str, dvr: bool, segment: f64) -> Value {
        json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": { "isLive": true, "isLiveContent": true, "isLiveDvrEnabled": dvr },
            "streamingData": {
                "hlsManifestUrl": "https://manifest.googlevideo.com/api/manifest/hls_variant/index.m3u8",
                "adaptiveFormats": [
                    { "itag": 301, "targetDurationSec": segment },
                ],
            },
            "microformat": { "playerMicroformatRenderer": { "liveBroadcastDetails": {
                "isLiveNow": true, "startTimestamp": start,
            }}},
        })
    }

    #[test]
    fn a_live_page_gives_its_start_dvr_and_segment_length() {
        let status = status(&page(&live("2026-12-17T10:00:00+00:00", true, 2.0)));
        assert_eq!(
            status,
            Status::Live(Airing {
                start: Some("2026-12-17T10:00:00Z".parse().unwrap()),
                dvr: Some(true),
                segment: Some(2.0),
                hls_manifest: Some(
                    "https://manifest.googlevideo.com/api/manifest/hls_variant/index.m3u8".into()
                ),
            })
        );
        assert_eq!(
            status.broadcast_time(),
            Some(BroadcastTime::Started(
                "2026-12-17T10:00:00Z".parse().unwrap()
            ))
        );
    }

    #[test]
    fn a_page_that_only_its_broadcast_details_call_live_is_live() {
        let mut player = live("2026-12-17T10:00:00+00:00", true, 2.0);
        let whole = status(&page(&player));
        player["videoDetails"]
            .as_object_mut()
            .unwrap()
            .remove("isLive");
        assert_eq!(status(&page(&player)), whole);
        player["playabilityStatus"]["status"] = json!("LIVE_STREAM_OFFLINE");
        assert!(matches!(status(&page(&player)), Status::Upcoming { .. }));
    }

    #[test]
    fn the_page_of_an_ended_stream_gives_its_start() {
        let mut player = live("2026-12-17T10:00:00+00:00", true, 2.0);
        player["videoDetails"]["isLive"] = json!(false);
        player["videoDetails"]["isPostLiveDvr"] = json!(true);
        player["microformat"]["playerMicroformatRenderer"]["liveBroadcastDetails"]["isLiveNow"] =
            json!(false);
        let page = status(&page(&player));
        assert_eq!(page.ended(false), Some(Ended::Stream(Replay::PostLive)));
        assert_eq!(
            page.broadcast_time(),
            Some(BroadcastTime::Started(
                "2026-12-17T10:00:00Z".parse().unwrap()
            ))
        );
    }

    #[test]
    fn only_a_live_page_that_youtube_calls_a_station_is_one() {
        let indicated = |player: &Value, text: &str| {
            let data = json!({ "playerOverlays": { "playerOverlayRenderer": {
                "liveIndicatorText": { "simpleText": text },
            }}});
            status(&format!(
                "{}<script>var ytInitialData = {data};</script>",
                page(player)
            ))
        };
        let player = live("2026-12-17T10:00:00+00:00", true, 2.0);
        let station = indicated(&player, "Station");
        assert_eq!(station, Status::Station);
        assert!(station.is_final());
        assert_eq!(station.ended(false), Some(Ended::Station));
        assert_eq!(station.broadcast_time(), None);

        let ordinary = indicated(&player, "Live");
        assert_eq!(ordinary, status(&page(&player)));
        assert!(matches!(ordinary, Status::Live(_)));
        assert_eq!(ordinary.ended(false), None);
    }

    #[test]
    fn upcoming_ended_and_post_live_pages() {
        let upcoming = json!({
            "playabilityStatus": {
                "status": "LIVE_STREAM_OFFLINE",
                "liveStreamability": { "liveStreamabilityRenderer": { "offlineSlate": {
                    "liveStreamOfflineSlateRenderer": { "scheduledStartTime": "1800000000" },
                }}},
            },
            "videoDetails": { "isUpcoming": true, "isLiveContent": true },
        });
        let scheduled = Timestamp::from_second(1_800_000_000).unwrap();
        assert_eq!(
            status(&page(&upcoming)),
            Status::Upcoming {
                scheduled: Some(scheduled)
            }
        );
        assert_eq!(
            status(&page(&upcoming)).broadcast_time(),
            Some(BroadcastTime::Scheduled(scheduled))
        );
        let post_live = json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": { "isLiveContent": true, "isPostLiveDvr": true },
        });
        assert_eq!(status(&page(&post_live)), ended(Replay::PostLive));
        assert_eq!(status(&page(&post_live)).broadcast_time(), None);
        let mut over = json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": { "isLiveContent": true, "lengthSeconds": "0" },
            "streamingData": { "adaptiveFormats": [{ "itag": 251, "approxDurationMs": "0" }] },
        });
        assert_eq!(status(&page(&over)), ended(Replay::None));
        assert!(!status(&page(&over)).is_final());
        over["videoDetails"]["lengthSeconds"] = json!("612");
        assert_eq!(status(&page(&over)), ended(Replay::Processed));
        assert!(status(&page(&over)).is_final());
    }

    #[test]
    fn private_and_deleted_end_the_stream_and_a_sign_in_tells_nothing() {
        let private = json!({ "playabilityStatus": {
            "status": "LOGIN_REQUIRED",
            "messages": ["This is a private video. Please sign in to verify that you may see it."],
        }});
        assert_eq!(status(&page(&private)), Status::Gone { private: true });
        let deleted = json!({ "playabilityStatus": {
            "status": "ERROR", "reason": "This video has been removed by the uploader",
        }});
        assert_eq!(status(&page(&deleted)), Status::Gone { private: false });
        let members = json!({ "playabilityStatus": {
            "status": "LOGIN_REQUIRED", "reason": "Sign in to confirm your age",
        }});
        assert_eq!(status(&page(&members)), Status::Unknown(Unknown::SignIn));
        let join = json!({ "playabilityStatus": {
            "status": "UNPLAYABLE", "reason": "Join this channel to get access to members-only content",
        }, "videoDetails": { "isLive": true }});
        assert_eq!(status(&page(&join)), Status::Unknown(Unknown::SignIn));
        assert_eq!(
            status("<html>no player</html>"),
            Status::Unknown(Unknown::Unreadable)
        );
    }
}
