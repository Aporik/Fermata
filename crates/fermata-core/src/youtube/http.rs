//! What every request to YouTube shares.

use std::time::Duration;

use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// The InnerTube client that every request names.
pub(crate) const CLIENT: &str = "WEB";
pub(crate) const CLIENT_VERSION: &str = "2.20261210.10.00";
pub(crate) const BROWSE: &str = "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false";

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
