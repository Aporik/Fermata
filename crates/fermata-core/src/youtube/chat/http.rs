use serde_json::json;
use ureq::{Agent, RequestBuilder};

use super::{Request, Transport, TransportError};
use crate::youtube::account::{Jar, Session, headers as signed};
use crate::youtube::http::{CLIENT, CLIENT_VERSION, agent};

const WATCH: &str = "https://www.youtube.com/watch";
const REPLAY: &str =
    "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat_replay?prettyPrint=false";
const POPOUT: &str = "https://www.youtube.com/live_chat_replay";
const LIVE_POPOUT: &str = "https://www.youtube.com/live_chat";
const LIVE: &str = "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
/// A popout page embeds its first page of chat.
const LIMIT: u64 = 64 * 1024 * 1024;

/// Sends chat requests as a desktop browser in English, signed out without cookies by default.
pub struct Http {
    agent: Agent,
    account: Option<(Jar, Option<String>)>,
}

impl Default for Http {
    fn default() -> Self {
        Self {
            agent: agent(),
            account: None,
        }
    }
}

impl Http {
    /// Signs every request with `session`'s cookies and a fresh `Authorization`, acting as its
    /// brand channel when it has one, as the account check does.
    pub fn signed_in(session: &Session) -> Self {
        Self {
            agent: agent(),
            account: Some((session.jar.clone(), session.page_id.clone())),
        }
    }

    fn headers<B>(&self, request: RequestBuilder<B>) -> Result<RequestBuilder<B>, TransportError> {
        let mut request = headers(request);
        if let Some((jar, page_id)) = &self.account {
            for (name, value) in signed(jar, page_id.as_deref()).ok_or(TransportError::Unsigned)? {
                request = request.header(name, value);
            }
        }
        Ok(request)
    }
}

impl Transport for Http {
    fn signed_in(&self) -> bool {
        self.account.is_some()
    }

    fn send(&self, request: &Request) -> Result<String, TransportError> {
        let response = match request {
            Request::Watch { video } => self
                .headers(self.agent.get(WATCH))?
                .query("v", video)
                .query("hl", "en")
                .query("bpctr", "9999999999")
                .query("has_verified", "1")
                .call(),
            Request::Replay {
                continuation,
                offset_ms,
            } => self
                .headers(self.agent.post(REPLAY))?
                .content_type("application/json")
                .send(
                    json!({
                        "context": context(),
                        "continuation": continuation,
                        "currentPlayerState": { "playerOffsetMs": offset_ms.to_string() },
                    })
                    .to_string(),
                ),
            Request::LivePopout { video } => self
                .headers(self.agent.get(LIVE_POPOUT))?
                .query("v", video)
                .query("is_popout", "1")
                .query("hl", "en")
                .call(),
            Request::Live { continuation } => self
                .headers(self.agent.post(LIVE))?
                .content_type("application/json")
                .send(json!({ "context": context(), "continuation": continuation }).to_string()),
            Request::Popout { continuation } => self
                .headers(self.agent.get(POPOUT))?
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

fn context() -> serde_json::Value {
    json!({ "client": {
        "clientName": CLIENT, "clientVersion": CLIENT_VERSION,
        "hl": "en", "gl": "US", "timeZone": "UTC", "utcOffsetMinutes": 0,
    }})
}

fn headers<B>(request: RequestBuilder<B>) -> RequestBuilder<B> {
    request
        .header("User-Agent", USER_AGENT)
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("X-Youtube-Client-Name", "1")
        .header("X-Youtube-Client-Version", CLIENT_VERSION)
}
