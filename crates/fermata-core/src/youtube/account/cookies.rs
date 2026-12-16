//! youtube.com cookies in the Netscape format that yt-dlp reads.

use std::fmt;

/// The largest cookie file an import reads.
pub const MAX_FILE: usize = 4 * 1024 * 1024;

/// yt-dlp counts a session as signed in when `LOGIN_INFO` and one of these exist.
const API_COOKIES: [&str; 3] = ["SAPISID", "__Secure-1PAPISID", "__Secure-3PAPISID"];

#[derive(Clone, PartialEq, Eq)]
pub struct Cookie {
    /// Without a leading dot. `subdomains` says whether the cookie reaches subdomains.
    pub domain: String,
    pub subdomains: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// Unix seconds, or 0 for a session cookie.
    pub expires: u64,
    pub name: String,
    pub value: String,
}

impl Cookie {
    fn youtube(&self) -> bool {
        self.domain == "youtube.com" || self.domain.ends_with(".youtube.com")
    }

    /// Whether the cookie reaches `https://www.youtube.com/`.
    fn reaches_www(&self) -> bool {
        self.domain == "www.youtube.com" || (self.subdomains && self.domain == "youtube.com")
    }
}

/// The youtube.com cookies of one signed-in session. Holds no other site's cookies, and its
/// `Debug` shows only names.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Jar(Vec<Cookie>);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CookieFileError {
    #[error("the cookie file is larger than 4 MiB")]
    TooLarge,
    #[error("line {0} is not a Netscape cookie line with 7 tab-separated fields")]
    BadLine(usize),
    #[error("the file has no youtube.com sign-in cookies")]
    NotSignedIn,
}

impl Jar {
    /// Keeps the youtube.com cookies, sorted so the same set always writes the same file.
    pub fn new(cookies: impl IntoIterator<Item = Cookie>) -> Self {
        let mut cookies: Vec<Cookie> = cookies
            .into_iter()
            .filter(|cookie| {
                cookie.youtube()
                    && !cookie.name.is_empty()
                    && ![&cookie.name, &cookie.value, &cookie.domain, &cookie.path]
                        .iter()
                        .any(|field| field.contains(['\t', '\r', '\n']))
            })
            .collect();
        cookies.sort_by(|a, b| {
            (&a.domain, &a.path, &a.name, a.subdomains).cmp(&(
                &b.domain,
                &b.path,
                &b.name,
                b.subdomains,
            ))
        });
        cookies.dedup_by(|a, b| (&a.domain, &a.path, &a.name) == (&b.domain, &b.path, &b.name));
        Self(cookies)
    }

    /// Reads a Netscape cookie file and keeps its youtube.com cookies. One malformed line rejects
    /// the whole file, and the error names only its line number.
    pub fn parse(bytes: &[u8]) -> Result<Self, CookieFileError> {
        if bytes.len() > MAX_FILE {
            return Err(CookieFileError::TooLarge);
        }
        let text = String::from_utf8_lossy(bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let mut cookies = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim_end_matches('\r');
            let (line, http_only) = match line.strip_prefix("#HttpOnly_") {
                Some(rest) => (rest, true),
                None if line.starts_with('#') || line.trim().is_empty() => continue,
                None => (line, false),
            };
            let bad = || CookieFileError::BadLine(index + 1);
            let fields: Vec<&str> = line.split('\t').collect();
            let [domain, subdomains, path, secure, expires, name, value] = fields[..] else {
                return Err(bad());
            };
            let flag = |text: &str| match text {
                "TRUE" => Some(true),
                "FALSE" => Some(false),
                _ => None,
            };
            let expires = match expires {
                "" => 0,
                text => text
                    .parse::<i64>()
                    .map_err(|_| bad())?
                    .max(0)
                    .unsigned_abs(),
            };
            if domain.is_empty() || name.is_empty() {
                return Err(bad());
            }
            cookies.push(Cookie {
                subdomains: flag(subdomains).ok_or_else(bad)? || domain.starts_with('.'),
                domain: domain.trim_start_matches('.').to_ascii_lowercase(),
                path: path.to_owned(),
                secure: flag(secure).ok_or_else(bad)?,
                http_only,
                expires,
                name: name.to_owned(),
                value: value.to_owned(),
            });
        }
        let jar = Self::new(cookies);
        if jar.signed_in() {
            Ok(jar)
        } else {
            Err(CookieFileError::NotSignedIn)
        }
    }

    /// Whether the jar holds the cookies yt-dlp needs to count as signed in.
    pub fn signed_in(&self) -> bool {
        self.find("LOGIN_INFO").is_some()
            && API_COOKIES.iter().any(|name| self.find(name).is_some())
    }

    /// The value of a cookie that reaches `https://www.youtube.com/`.
    pub(super) fn find(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .filter(|cookie| cookie.name == name && cookie.reaches_www())
            // A host cookie of www.youtube.com wins over one for every subdomain.
            .max_by_key(|cookie| cookie.domain.len())
            .map(|cookie| cookie.value.as_str())
    }

    /// The `Cookie` header of a request to `https://www.youtube.com/`.
    pub(super) fn header(&self) -> String {
        let mut seen = std::collections::HashSet::new();
        self.0
            .iter()
            .filter(|cookie| cookie.reaches_www())
            .map(|cookie| cookie.name.as_str())
            .filter(|name| seen.insert(*name))
            .filter_map(|name| self.find(name).map(|value| format!("{name}={value}")))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The jar as a Netscape cookie file for yt-dlp.
    pub fn to_netscape(&self) -> String {
        let mut text = String::from("# Netscape HTTP Cookie File\n");
        for cookie in &self.0 {
            let flag = |on| if on { "TRUE" } else { "FALSE" };
            let prefix = if cookie.http_only { "#HttpOnly_" } else { "" };
            let dot = if cookie.subdomains { "." } else { "" };
            text.push_str(&format!(
                "{prefix}{dot}{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                cookie.domain,
                flag(cookie.subdomains),
                cookie.path,
                flag(cookie.secure),
                cookie.expires,
                cookie.name,
                cookie.value
            ));
        }
        text
    }
}

impl fmt::Debug for Jar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|cookie| &cookie.name))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNED_IN: &str = "# Netscape HTTP Cookie File\r\n\
        #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1900000000\tLOGIN_INFO\tlogin\r\n\
        .youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tsecret\r\n\
        www.youtube.com\tFALSE\t/\tFALSE\t0\tPREF\thost\r\n\
        .youtube.com\tTRUE\t/\tFALSE\t0\tPREF\tshared\r\n\
        .google.com\tTRUE\t/\tTRUE\t1900000000\tSID\tgoogle\r\n";

    #[test]
    fn a_file_keeps_only_youtube_cookies() {
        let mut bytes = "\u{feff}".as_bytes().to_vec();
        bytes.extend_from_slice(SIGNED_IN.as_bytes());
        let jar = Jar::parse(&bytes).unwrap();
        assert_eq!(
            format!("{jar:?}"),
            r#"["PREF", "LOGIN_INFO", "PREF", "SAPISID"]"#
        );
        assert_eq!(jar.header(), "PREF=host; LOGIN_INFO=login; SAPISID=secret");
        assert!(!jar.to_netscape().contains("google"));
    }

    #[test]
    fn the_netscape_file_keeps_domains_flags_and_order() {
        let jar = Jar::parse(SIGNED_IN.as_bytes()).unwrap();
        let text = jar.to_netscape();
        assert_eq!(
            text,
            "# Netscape HTTP Cookie File\n\
             www.youtube.com\tFALSE\t/\tFALSE\t0\tPREF\thost\n\
             #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1900000000\tLOGIN_INFO\tlogin\n\
             .youtube.com\tTRUE\t/\tFALSE\t0\tPREF\tshared\n\
             .youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tsecret\n"
        );
        assert_eq!(Jar::parse(text.as_bytes()).unwrap(), jar);
    }

    #[test]
    fn a_bad_file_is_rejected_whole_without_its_values() {
        let six = format!("{SIGNED_IN}.youtube.com\tTRUE\t/\tTRUE\t0\tvalue-without-name\n");
        let error = Jar::parse(six.as_bytes()).unwrap_err();
        assert_eq!(error, CookieFileError::BadLine(7));
        assert!(!error.to_string().contains("value"));
        let expiry = SIGNED_IN.replace("1900000000\tSAPISID", "soon\tSAPISID");
        assert_eq!(
            Jar::parse(expiry.as_bytes()),
            Err(CookieFileError::BadLine(3))
        );
        assert_eq!(
            Jar::parse(&vec![b'#'; MAX_FILE + 1]),
            Err(CookieFileError::TooLarge)
        );
    }

    #[test]
    fn a_file_needs_login_info_and_an_api_cookie() {
        let google = ".google.com\tTRUE\t/\tTRUE\t0\tSID\tx\n";
        let no_login = ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tx\n";
        let no_api = ".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tx\n";
        for file in [google, no_login, no_api, ""] {
            assert_eq!(
                Jar::parse(file.as_bytes()),
                Err(CookieFileError::NotSignedIn),
                "{file}"
            );
        }
        let third_party = format!("{no_api}.youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\tx\n");
        assert!(Jar::parse(third_party.as_bytes()).is_ok());
    }
}
