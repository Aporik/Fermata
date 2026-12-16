//! Asks YouTube whether a jar's session is signed in.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha1::{Digest, Sha1};

use super::Jar;
use crate::youtube::catalog::{CLIENT, CLIENT_VERSION};

const ORIGIN: &str = "https://www.youtube.com";
const ACCOUNT_MENU: &str =
    "https://www.youtube.com/youtubei/v1/account/account_menu?prettyPrint=false";

/// What one account check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    SignedIn,
    /// YouTube answered `loggedOut`, or 401.
    SignedOut,
    /// A rate limit, a 403, a bot check, a server or network error, or an answer without
    /// `loggedOut`. Says nothing about the session.
    Unknown,
}

/// One request of an account check. Tests replace the network with a fake.
pub struct Request {
    pub url: &'static str,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

/// Sends a request and returns the HTTP status and body, or `None` when the network failed.
pub trait Client {
    fn send(&self, request: Request) -> Option<(u16, String)>;
}

/// Checks the session with one InnerTube `account/account_menu` request. YouTube answers 200 with
/// `loggedOut: true` for cookies it does not accept, so only `loggedOut: false` counts.
pub fn check(jar: &Jar, client: &impl Client) -> Verdict {
    let Some(authorization) = authorization(jar, unix_now()) else {
        return Verdict::SignedOut;
    };
    let request = Request {
        url: ACCOUNT_MENU,
        headers: vec![
            ("Cookie", jar.header()),
            ("Authorization", authorization),
            ("X-Goog-AuthUser", "0".to_owned()),
            ("Origin", ORIGIN.to_owned()),
        ],
        body: serde_json::json!({
            "context": { "client": {
                "clientName": CLIENT,
                "clientVersion": CLIENT_VERSION,
                "hl": "en",
                "gl": "US",
            } }
        })
        .to_string(),
    };
    match client.send(request) {
        Some((401, _)) => Verdict::SignedOut,
        Some((200, body)) => match serde_json::from_str::<Value>(&body).ok().and_then(|body| {
            body.pointer("/responseContext/mainAppWebResponseContext/loggedOut")
                .and_then(Value::as_bool)
        }) {
            Some(false) => Verdict::SignedIn,
            Some(true) => Verdict::SignedOut,
            None => Verdict::Unknown,
        },
        _ => Verdict::Unknown,
    }
}

/// `SAPISIDHASH`, then `SAPISID1PHASH` and `SAPISID3PHASH` when their cookies exist.
fn authorization(jar: &Jar, now: u64) -> Option<String> {
    let hash = |scheme: &str, cookie: &str| {
        jar.find(cookie).map(|secret| {
            let digest = Sha1::digest(format!("{now} {secret} {ORIGIN}"));
            let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            format!("{scheme} {now}_{hex}")
        })
    };
    let first =
        hash("SAPISIDHASH", "SAPISID").or_else(|| hash("SAPISIDHASH", "__Secure-3PAPISID"))?;
    let rest = [
        hash("SAPISID1PHASH", "__Secure-1PAPISID"),
        hash("SAPISID3PHASH", "__Secure-3PAPISID"),
    ];
    Some(
        std::iter::once(first)
            .chain(rest.into_iter().flatten())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// Answers every request with one response and keeps the requests.
    struct Fake {
        answer: Option<(u16, &'static str)>,
        sent: RefCell<Vec<Request>>,
    }

    impl Client for Fake {
        fn send(&self, request: Request) -> Option<(u16, String)> {
            self.sent.borrow_mut().push(request);
            self.answer.map(|(status, body)| (status, body.to_owned()))
        }
    }

    fn jar() -> Jar {
        Jar::parse(
            b".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tx\n\
              .youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret\n\
              .youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\tthird\n",
        )
        .unwrap()
    }

    #[test]
    fn only_logged_out_false_or_401_decide() {
        let logged = |value: &str| {
            format!(
                r#"{{"responseContext":{{"mainAppWebResponseContext":{{"loggedOut":{value}}}}}}}"#
            )
        };
        let signed_in: &'static str = Box::leak(logged("false").into_boxed_str());
        let signed_out: &'static str = Box::leak(logged("true").into_boxed_str());
        for (answer, verdict) in [
            (Some((200, signed_in)), Verdict::SignedIn),
            (Some((200, signed_out)), Verdict::SignedOut),
            (Some((401, "")), Verdict::SignedOut),
            (Some((200, "{}")), Verdict::Unknown),
            (
                Some((200, "<html>unusual traffic</html>")),
                Verdict::Unknown,
            ),
            (Some((429, signed_out)), Verdict::Unknown),
            (Some((403, "")), Verdict::Unknown),
            (Some((503, "")), Verdict::Unknown),
            (None, Verdict::Unknown),
        ] {
            let fake = Fake {
                answer,
                sent: RefCell::default(),
            };
            assert_eq!(check(&jar(), &fake), verdict, "{answer:?}");
            let sent = fake.sent.borrow();
            let header = |name| {
                sent[0]
                    .headers
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.as_str())
            };
            assert_eq!(
                header("Cookie"),
                Some("LOGIN_INFO=x; SAPISID=secret; __Secure-3PAPISID=third")
            );
            let authorization = header("Authorization").unwrap();
            assert!(authorization.starts_with("SAPISIDHASH "), "{authorization}");
            assert!(authorization.contains(" SAPISID3PHASH "), "{authorization}");
        }
    }

    #[test]
    fn the_hash_signs_the_time_secret_and_origin() {
        let jar = Jar::parse(
            b".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tx\n\
              .youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret\n",
        )
        .unwrap();
        // sha1("1700000000 secret https://www.youtube.com")
        assert_eq!(
            authorization(&jar, 1_700_000_000).unwrap(),
            "SAPISIDHASH 1700000000_8826f35e8fadc232ceb4c889bdb7a3a586eb7379"
        );
    }
}
