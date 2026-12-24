//! What every request to YouTube shares.

use std::time::Duration;

use serde_json::{Value, json};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::typestate::{WithBody, WithoutBody};
use ureq::{Agent, RequestBuilder};

use super::account::{Jar, Session, headers};

/// The InnerTube client that every request names.
pub(crate) const CLIENT: &str = "WEB";
pub(crate) const CLIENT_VERSION: &str = "2.20261210.10.00";
pub(crate) const BROWSE: &str = "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false";

/// A desktop browser.
pub(crate) const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";

/// An agent that uses the operating system's TLS and certificate store, so a proxy that the
/// system trusts works.
pub(crate) fn agent() -> Agent {
    agent_with_timeout(Duration::from_secs(30))
}

/// Like [`agent`], with a caller-chosen global request timeout.
pub(crate) fn agent_with_timeout(timeout: Duration) -> Agent {
    config(timeout).build().into()
}

/// Like [`agent`], refusing HTTP redirects (used for image fetches with a host allowlist).
pub(crate) fn no_redirect_agent() -> Agent {
    config(Duration::from_secs(30))
        .max_redirects(0)
        .build()
        .into()
}

/// The options that every agent shares, for one with options of its own.
pub(crate) fn config(
    timeout: Duration,
) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(timeout))
}

/// Sends as a desktop browser in English, without cookies unless made with a session.
pub(crate) struct Browser {
    agent: Agent,
    account: Option<(Jar, Option<String>)>,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            agent: agent(),
            account: None,
        }
    }
}

impl Browser {
    /// Signs every request with `session`'s cookies and a fresh `Authorization`, acting as its
    /// brand channel when it has one, as the account check does.
    pub(crate) fn new(session: &Session) -> Self {
        Self {
            agent: agent(),
            account: Some((session.jar.clone(), session.page_id.clone())),
        }
    }

    pub(crate) fn signed_in(&self) -> bool {
        self.account.is_some()
    }

    /// `None` when the session cannot sign the request.
    pub(crate) fn get(&self, url: &str) -> Option<RequestBuilder<WithoutBody>> {
        self.headers(self.agent.get(url))
    }

    /// Like [`Browser::get`], for a JSON body.
    pub(crate) fn post(&self, url: &str) -> Option<RequestBuilder<WithBody>> {
        let request = self.headers(self.agent.post(url))?;
        Some(request.content_type("application/json"))
    }

    /// The watch page of `video`, past the content warning. `None` as in [`Browser::get`].
    pub(crate) fn watch(&self, video: &str) -> Option<RequestBuilder<WithoutBody>> {
        let request = self.get("https://www.youtube.com/watch")?;
        Some(
            (request.query("v", video).query("hl", "en"))
                .query("bpctr", "9999999999")
                .query("has_verified", "1"),
        )
    }

    fn headers<B>(&self, request: RequestBuilder<B>) -> Option<RequestBuilder<B>> {
        let mut request = request
            .header("User-Agent", USER_AGENT)
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("X-Youtube-Client-Name", "1")
            .header("X-Youtube-Client-Version", CLIENT_VERSION);
        if let Some((jar, page_id)) = &self.account {
            for (name, value) in headers(jar, page_id.as_deref())? {
                request = request.header(name, value);
            }
        }
        Some(request)
    }
}

/// The `context` of a [`Browser`]'s InnerTube request.
pub(crate) fn context() -> Value {
    json!({ "client": {
        "clientName": CLIENT, "clientVersion": CLIENT_VERSION,
        "hl": "en", "gl": "US", "timeZone": "UTC", "utcOffsetMinutes": 0,
    }})
}
