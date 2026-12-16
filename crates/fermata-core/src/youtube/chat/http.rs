use serde_json::json;
use ureq::{Agent, RequestBuilder};

use super::{Request, Transport, TransportError};
use crate::youtube::catalog::http::{CLIENT, CLIENT_VERSION, agent};

const WATCH: &str = "https://www.youtube.com/watch";
const REPLAY: &str =
    "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat_replay?prettyPrint=false";
const POPOUT: &str = "https://www.youtube.com/live_chat_replay";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
/// A popout page embeds its first page of chat.
const LIMIT: u64 = 64 * 1024 * 1024;

/// Sends chat requests signed out, without cookies, as a desktop browser in English.
pub struct Http {
    agent: Agent,
}

impl Default for Http {
    fn default() -> Self {
        Self { agent: agent() }
    }
}

impl Transport for Http {
    fn send(&self, request: &Request) -> Result<String, TransportError> {
        let response = match request {
            Request::Watch { video } => headers(self.agent.get(WATCH))
                .query("v", video)
                .query("hl", "en")
                .query("bpctr", "9999999999")
                .query("has_verified", "1")
                .call(),
            Request::Replay {
                continuation,
                offset_ms,
            } => headers(self.agent.post(REPLAY))
                .content_type("application/json")
                .send(
                    json!({
                        "context": { "client": {
                            "clientName": CLIENT, "clientVersion": CLIENT_VERSION,
                            "hl": "en", "gl": "US", "timeZone": "UTC", "utcOffsetMinutes": 0,
                        }},
                        "continuation": continuation,
                        "currentPlayerState": { "playerOffsetMs": offset_ms.to_string() },
                    })
                    .to_string(),
                ),
            Request::Popout { continuation } => headers(self.agent.get(POPOUT))
                .query("continuation", continuation)
                .query("is_popout", "1")
                .query("hl", "en")
                .call(),
        };
        let response = response.map_err(|error| match error {
            ureq::Error::StatusCode(status) => TransportError::Status(status),
            error => TransportError::Network(error.into()),
        })?;
        response
            .into_body()
            .with_config()
            .limit(LIMIT)
            .read_to_string()
            .map_err(|error| TransportError::Network(error.into()))
    }
}

fn headers<B>(request: RequestBuilder<B>) -> RequestBuilder<B> {
    request
        .header("User-Agent", USER_AGENT)
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("X-Youtube-Client-Name", "1")
        .header("X-Youtube-Client-Version", CLIENT_VERSION)
}
