use serde_json::json;

use super::{Request, Transport, TransportError};
use crate::youtube::account::Session;
use crate::youtube::http::{Browser, context};

const REPLAY: &str =
    "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat_replay?prettyPrint=false";
const POPOUT: &str = "https://www.youtube.com/live_chat_replay";
const LIVE_POPOUT: &str = "https://www.youtube.com/live_chat";
const LIVE: &str = "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false";
/// A popout page embeds its first page of chat.
const LIMIT: u64 = 64 * 1024 * 1024;

/// Sends chat requests as a desktop browser in English, signed out without cookies by default.
#[derive(Default)]
pub struct Http(Browser);

impl Http {
    /// Signs every request with `session`'s cookies and a fresh `Authorization`, acting as its
    /// brand channel when it has one, as the account check does.
    pub fn signed_in(session: &Session) -> Self {
        Self(Browser::new(session))
    }
}

impl Transport for Http {
    fn signed_in(&self) -> bool {
        self.0.signed_in()
    }

    fn send(&self, request: &Request) -> Result<String, TransportError> {
        let response = match request {
            Request::Watch { video } => self.0.watch(video).ok_or(TransportError::Unsigned)?.call(),
            Request::Replay {
                continuation,
                offset_ms,
            } => self.0.post(REPLAY).ok_or(TransportError::Unsigned)?.send(
                json!({
                    "context": context(),
                    "continuation": continuation,
                    "currentPlayerState": { "playerOffsetMs": offset_ms.to_string() },
                })
                .to_string(),
            ),
            Request::LivePopout { video } => self
                .0
                .get(LIVE_POPOUT)
                .ok_or(TransportError::Unsigned)?
                .query("v", video)
                .query("is_popout", "1")
                .query("hl", "en")
                .call(),
            Request::Live { continuation } => self
                .0
                .post(LIVE)
                .ok_or(TransportError::Unsigned)?
                .send(json!({ "context": context(), "continuation": continuation }).to_string()),
            Request::Popout { continuation } => self
                .0
                .get(POPOUT)
                .ok_or(TransportError::Unsigned)?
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
