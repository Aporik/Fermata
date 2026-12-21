//! Where a connection sends text. Plain HTTP never leaves this PC or its private network.
use std::net::IpAddr;

use ureq::http::Uri;

use super::ApiProblem;

/// The base that `/chat/completions` follows.
#[derive(Clone, PartialEq)]
pub(super) struct Address {
    https: bool,
    /// In lower case, with the brackets of an IPv6 address.
    host: String,
    port: Option<u16>,
    path: String,
}

impl Address {
    /// Fills in what people leave out: the scheme, and `/v1` where there is no path.
    pub fn parse(text: &str) -> Result<Self, ApiProblem> {
        let text = text.trim();
        let (scheme, rest) = match text.split_once("://") {
            Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
            None => (None, text),
        };
        // The parser drops a fragment without a word.
        if rest.contains(['#', '?']) {
            return Err(ApiProblem::Address);
        }
        let uri: Uri = (format!("http://{rest}").parse()).map_err(|_| ApiProblem::Address)?;
        let authority = uri.authority().ok_or(ApiProblem::Address)?;
        let (host, port) = (authority.host(), authority.port_u16());
        // Anything beside the host and a port, credentials above all, has no place here.
        let whole = port.map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
        if host.is_empty() || authority.as_str() != whole {
            return Err(ApiProblem::Address);
        }
        let host = host.to_ascii_lowercase();
        let https = match scheme.as_deref() {
            Some("https") => true,
            Some("http") if private(&host) => false,
            Some("http") => return Err(ApiProblem::Insecure),
            Some(_) => return Err(ApiProblem::Address),
            None => !private(&host),
        };
        let path = uri.path().trim_end_matches('/');
        let path = path.strip_suffix("/chat/completions").unwrap_or(path);
        Ok(Self {
            https,
            host,
            port,
            path: if path.is_empty() { "/v1" } else { path }.to_owned(),
        })
    }

    pub fn url(&self, endpoint: &str) -> String {
        format!("{self}/{endpoint}")
    }

    pub fn https(&self) -> bool {
        self.https
    }

    /// The host alone, as records keep it.
    pub fn host(&self) -> &str {
        bare(&self.host)
    }

    /// Whether a key for one address can go to the other.
    pub fn same_server(&self, other: &Self) -> bool {
        let port = |address: &Self| (address.port).unwrap_or(if address.https { 443 } else { 80 });
        self.https == other.https && self.host == other.host && port(self) == port(other)
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let scheme = if self.https { "https" } else { "http" };
        write!(f, "{scheme}://{}", self.host)?;
        if let Some(port) = self.port {
            write!(f, ":{port}")?;
        }
        f.write_str(&self.path)
    }
}

fn bare(host: &str) -> &str {
    host.trim_start_matches('[').trim_end_matches(']')
}

/// This PC or its private network, by an address that needs no DNS. A name could resolve to
/// anywhere.
fn private(host: &str) -> bool {
    host == "localhost"
        || match bare(host).parse::<IpAddr>().map(|ip| ip.to_canonical()) {
            Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
            Ok(IpAddr::V6(ip)) => {
                ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
            }
            Err(_) => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<String, ApiProblem> {
        Address::parse(text).map(|address| address.to_string())
    }

    #[test]
    fn missing_parts_are_filled_in() {
        for (text, address) in [
            ("https://api.example.com/v1", "https://api.example.com/v1"),
            (
                " https://API.example.com/v1/ ",
                "https://api.example.com/v1",
            ),
            ("api.example.com", "https://api.example.com/v1"),
            (
                "https://example.com/a/openai/chat/completions",
                "https://example.com/a/openai",
            ),
            ("localhost:11434", "http://localhost:11434/v1"),
            ("http://127.0.0.1:1234/", "http://127.0.0.1:1234/v1"),
            ("192.168.0.7:8080/v1", "http://192.168.0.7:8080/v1"),
            ("https://192.168.0.7", "https://192.168.0.7/v1"),
            ("http://[::1]:8080", "http://[::1]:8080/v1"),
            ("http://[fd00::7]/v1", "http://[fd00::7]/v1"),
        ] {
            assert!(read(text).as_deref() == Ok(address), "{text}");
        }
        assert_eq!(Address::parse("http://[::1]:8").ok().unwrap().host(), "::1");
    }

    #[test]
    fn plain_http_stays_on_this_pc_and_its_network() {
        for text in [
            "http://api.example.com/v1",
            "HTTP://example.com",
            "http://8.8.8.8",
            "http://172.32.0.1",
            "http://100.64.0.1",
            "http://localhost.example.com",
            "http://a.localhost",
            "http://127.0.0.1.example.com",
            "http://2130706433",
            "http://[2001:db8::1]",
            "http://[::ffff:8.8.8.8]",
            "http://nas.local",
        ] {
            assert!(read(text) == Err(ApiProblem::Insecure), "{text}");
        }
        for text in [
            "http://10.0.0.1",
            "http://172.16.0.1",
            "http://169.254.0.1",
            "http://[fe80::1]",
            "http://[::ffff:127.0.0.1]",
        ] {
            assert!(read(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn credentials_and_leftovers_are_refused() {
        for text in [
            "",
            "https://",
            "https://user@example.com/v1",
            "https://user:secret@example.com/v1",
            "https://:secret@example.com",
            "http://127.0.0.1@example.com",
            "https://example.com/v1?key=secret",
            "https://example.com/v1#secret",
            "https://example.com:99999",
            "https://example.com:",
            "ftp://example.com",
            "file:///C:/key",
            "https://exa mple.com",
            "https://example.com\\@evil.example",
        ] {
            assert!(read(text) == Err(ApiProblem::Address), "{text}");
        }
    }

    #[test]
    fn a_key_belongs_to_one_server() {
        let same = |a: &str, b: &str| {
            let [a, b] = [a, b].map(|text| Address::parse(text).ok().unwrap());
            a.same_server(&b)
        };
        assert!(same("https://example.com", "https://example.com:443/other"));
        assert!(!same("https://example.com", "https://api.example.com"));
        assert!(!same("https://example.com", "https://example.com:8443"));
        assert!(!same("https://127.0.0.1", "http://127.0.0.1:443"));
    }
}
