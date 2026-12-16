use serde_json::json;
use ureq::Agent;

use super::{Request, Tab, Throttled, Transport, TransportError};
use crate::youtube::http::{CLIENT, CLIENT_VERSION, agent};

const FEED: &str = "https://www.youtube.com/feeds/videos.xml";
const BROWSE: &str = "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false";

/// Sends requests to YouTube without cookies or an API key.
///
/// Uses the operating system's TLS and certificate store, so a proxy that the system trusts works.
pub struct Http {
    agent: Agent,
}

impl Default for Http {
    fn default() -> Self {
        Self { agent: agent() }
    }
}

/// Selects the tab in a browse request.
fn params(tab: Tab) -> &'static str {
    match tab {
        Tab::Videos => "EgZ2aWRlb3PyBgQKAjoA",
        Tab::Shorts => "EgZzaG9ydHPyBgUKA5oBAA%3D%3D",
        Tab::Live => "EgdzdHJlYW1z8gYECgJ6AA%3D%3D",
    }
}

impl Transport for Http {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        let response = match request {
            Request::Rss { channel } => self.agent.get(FEED).query("channel_id", channel).call(),
            Request::BrowseFirst { channel, tab } => self.post(
                BROWSE,
                json!({
                    "browseId": channel, "params": params(*tab)
                }),
            ),
            Request::BrowseNext { token } => self.post(
                BROWSE,
                json!({
                    "continuation": token.as_str()
                }),
            ),
        };
        let response = match response {
            Err(ureq::Error::StatusCode(code @ (403 | 429))) => return Err(Throttled(code).into()),
            response => response?,
        };
        Ok(response.into_body().read_to_string()?)
    }
}

impl Http {
    pub(crate) fn post(
        &self,
        endpoint: &str,
        mut body: serde_json::Value,
    ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        body["context"] = json!({
            // Relative dates are parsed as English, so the language is fixed.
            "client": { "clientName": CLIENT, "clientVersion": CLIENT_VERSION, "hl": "en", "gl": "US",
                "timeZone": "UTC", "utcOffsetMinutes": 0 }
        });
        self.agent
            .post(endpoint)
            .content_type("application/json")
            .send(body.to_string())
    }
}
