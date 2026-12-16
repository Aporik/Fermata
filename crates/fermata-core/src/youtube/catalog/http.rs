use std::time::Duration;

use serde_json::json;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use super::{Request, Tab, Transport, TransportError};
use crate::youtube::account::check;

const FEED: &str = "https://www.youtube.com/feeds/videos.xml";
const BROWSE: &str = "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false";
/// Relative dates are parsed as English, so the language is fixed.
pub(crate) const CLIENT: &str = "WEB";
pub(crate) const CLIENT_VERSION: &str = "2.20261210.10.00";

/// Sends requests to YouTube without an API key. Only the account check sends cookies, which it
/// adds itself.
///
/// Uses the operating system's TLS and certificate store, so a proxy that the system trusts works.
pub struct Http {
    agent: Agent,
}

impl Default for Http {
    fn default() -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Self {
            agent: config.into(),
        }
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
        Ok(response?.into_body().read_to_string()?)
    }
}

impl Http {
    pub(crate) fn post(
        &self,
        endpoint: &str,
        mut body: serde_json::Value,
    ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        body["context"] = json!({
            "client": { "clientName": CLIENT, "clientVersion": CLIENT_VERSION, "hl": "en", "gl": "US" }
        });
        self.agent
            .post(endpoint)
            .content_type("application/json")
            .send(body.to_string())
    }
}

impl check::Client for Http {
    fn send(&self, request: check::Request) -> Option<(u16, String)> {
        let mut builder = self
            .agent
            .post(request.url)
            .config()
            .http_status_as_error(false)
            .build()
            .content_type("application/json");
        for (name, value) in request.headers {
            builder = builder.header(name, value);
        }
        let mut response = builder.send(request.body).ok()?;
        let status = response.status().as_u16();
        Some((status, response.body_mut().read_to_string().ok()?))
    }
}
