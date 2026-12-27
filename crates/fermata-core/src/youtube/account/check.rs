//! Asks YouTube whether a jar's session is signed in.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha1::{Digest, Sha1};

use super::{Answer, Jar};
use crate::youtube::http::{BROWSE, CLIENT, CLIENT_VERSION};
use crate::youtube::with_scheme;

const ORIGIN: &str = "https://www.youtube.com";
const ACCOUNT_MENU: &str =
    "https://www.youtube.com/youtubei/v1/account/account_menu?prettyPrint=false";
const ACCOUNTS_LIST: &str =
    "https://www.youtube.com/youtubei/v1/account/accounts_list?prettyPrint=false";

/// One YouTube channel of the signed-in Google account, as the account switcher lists it. Its
/// `Debug` shows only which fields are present.
#[derive(Clone, PartialEq, Eq)]
pub struct Channel {
    /// Shown only in the account screen, never logged.
    pub name: String,
    /// The `@handle`. `None` for a Google account without a channel. As private as `name`.
    pub handle: Option<String>,
    /// The address of the largest profile photo. As private as `name`.
    pub photo: Option<String>,
    /// `None` for the Google account's own channel. A brand channel's ID, sent as
    /// `X-Goog-PageId`.
    pub page_id: Option<String>,
    /// yt-dlp's `data_sync_id` for this channel.
    pub data_sync_id: Option<String>,
    /// The path that makes a YouTube page act as this channel.
    pub switch_path: Option<String>,
    pub selected: bool,
}

impl std::fmt::Debug for Channel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Channel")
            .field("handle", &self.handle.is_some())
            .field("photo", &self.photo.is_some())
            .field("brand", &self.page_id.is_some())
            .field("data_sync_id", &self.data_sync_id.is_some())
            .field("switch_path", &self.switch_path.is_some())
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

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
pub fn check(jar: &Jar, page_id: Option<&str>, client: &impl Client) -> Verdict {
    let Some(request) = request(ACCOUNT_MENU, jar, page_id, serde_json::json!({})) else {
        return Verdict::SignedOut;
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

/// Sends one InnerTube `browse` request with `body`, acting as the brand channel `page_id` when
/// given.
pub fn browse(jar: &Jar, page_id: Option<&str>, body: Value, client: &impl Client) -> Answer {
    let Some(request) = request(BROWSE, jar, page_id, body) else {
        return Answer::SignedOut;
    };
    client
        .send(request)
        .map_or(Answer::Unreachable, |(status, body)| {
            Answer::Http(status, body)
        })
}

/// The channels the account switcher offers, or `None` when YouTube did not list them.
pub fn channels(jar: &Jar, page_id: Option<&str>, client: &impl Client) -> Option<Vec<Channel>> {
    let body = serde_json::json!({
        "accountReadMask": {
            "returnOwner": true,
            "returnBrandAccounts": true,
            "returnPersonaAccounts": false,
        }
    });
    let (status, body) = client.send(request(ACCOUNTS_LIST, jar, page_id, body)?)?;
    if status != 200 {
        return None;
    }
    let body: Value = serde_json::from_str(&body).ok()?;
    let mut items = Vec::new();
    collect("accountItem", &body, &mut items);
    let channels: Vec<Channel> = items.into_iter().filter_map(channel).collect();
    (!channels.is_empty()).then_some(channels)
}

fn channel(item: &Value) -> Option<Channel> {
    let text = |path: &str| Some(item.pointer(path)?.as_str()?.to_owned());
    let name = text("/accountName/simpleText")?;
    let photo = item
        .pointer("/accountPhoto/thumbnails")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .max_by_key(|photo| photo["width"].as_u64())
        .and_then(|photo| photo["url"].as_str())
        .map(with_scheme);
    let mut tokens = Vec::new();
    collect("supportedTokens", item, &mut tokens);
    let token = |kind: &str, field: &str| {
        tokens
            .iter()
            .filter_map(|list| list.as_array())
            .flatten()
            .find_map(|token| token.get(kind)?.get(field)?.as_str().map(str::to_owned))
    };
    Some(Channel {
        name,
        handle: text("/channelHandle/simpleText"),
        photo,
        page_id: token("pageIdToken", "pageId"),
        data_sync_id: token("datasyncIdToken", "datasyncIdToken"),
        switch_path: token("accountSigninToken", "signinUrl"),
        selected: item.get("isSelected").and_then(Value::as_bool) == Some(true),
    })
}

/// Every value under `key`, at any depth.
fn collect<'a>(key: &str, value: &'a Value, found: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            for (name, child) in map {
                if name == key {
                    found.push(child);
                } else {
                    collect(key, child, found);
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|child| collect(key, child, found)),
        _ => {}
    }
}

/// A signed InnerTube request, acting as the brand channel `page_id` when given. `None` when the
/// jar cannot sign requests.
fn request(
    url: &'static str,
    jar: &Jar,
    page_id: Option<&str>,
    mut body: Value,
) -> Option<Request> {
    let headers = headers(jar, page_id)?;
    body["context"] = serde_json::json!({ "client": {
        "clientName": CLIENT,
        "clientVersion": CLIENT_VERSION,
        "hl": "en",
        "gl": "US",
    } });
    Some(Request {
        url,
        headers,
        body: body.to_string(),
    })
}

/// The headers that sign a request as the account, signed now, acting as the brand channel
/// `page_id` when given. `None` when the jar cannot sign requests.
pub fn headers(jar: &Jar, page_id: Option<&str>) -> Option<Vec<(&'static str, String)>> {
    let mut headers = vec![
        ("Cookie", jar.header()),
        ("Authorization", authorization(jar, unix_now())?),
        ("X-Goog-AuthUser", "0".to_owned()),
        ("Origin", ORIGIN.to_owned()),
    ];
    if let Some(page_id) = page_id {
        headers.push(("X-Goog-PageId", page_id.to_owned()));
    }
    Some(headers)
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
            assert_eq!(check(&jar(), None, &fake), verdict, "{answer:?}");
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
    fn a_listed_channel_carries_its_handle_and_largest_photo() {
        let fake = Fake {
            answer: Some((
                200,
                r#"{"contents":[
                    {"accountItem":{
                        "accountName":{"simpleText":"One"},
                        "channelHandle":{"simpleText":"@one"},
                        "accountPhoto":{"thumbnails":[
                            {"url":"https://photos.invalid/one=s48","width":48,"height":48},
                            {"url":"https://photos.invalid/one=s108","width":108,"height":108},
                            {"url":"https://photos.invalid/one=s88","width":88,"height":88}
                        ]},
                        "isSelected":true
                    }},
                    {"accountItem":{"accountName":{"simpleText":"Two"}}},
                    {"accountItem":{
                        "accountName":{"simpleText":"Three"},
                        "accountPhoto":{"thumbnails":[{"url":"//photos.invalid/three=s88"}]}
                    }}
                ]}"#,
            )),
            sent: RefCell::default(),
        };
        let found = channels(&jar(), None, &fake).unwrap();
        let shown: Vec<_> = found
            .iter()
            .map(|channel| {
                (
                    &*channel.name,
                    channel.handle.as_deref(),
                    channel.photo.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("One", Some("@one"), Some("https://photos.invalid/one=s108")),
                ("Two", None, None),
                ("Three", None, Some("https://photos.invalid/three=s88")),
            ]
        );
        let debug = format!("{found:?}");
        assert!(!debug.contains("one") && !debug.contains("One"), "{debug}");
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
