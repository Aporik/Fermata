//! The signed-in listing of a channel's members-only uploads, the playlist `VLUUMO<id without
//! UC>`. The anonymous members feed lists only the newest 15.
//!
//! [`SignedIn`] is the signed-in context. Its backoff holds back only signed-in requests, and a
//! listing that throttling stops keeps its next page for the next scan that lists the channel.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use jiff::Timestamp;
use serde_json::{Value, json};

use super::{
    Error, NotFound, NotSignedIn, Page, Request, Scan, ScanMode, Throttled, Transport,
    TransportError,
};
use crate::archive::{Archive, ChannelId, SourceId};
use crate::index::Workspace;
use crate::youtube::Backoff;
use crate::youtube::account::{Answer, Innertube};

/// What one [`SignedIn::page`] did.
#[derive(Debug)]
pub enum Listed {
    /// It saved a page, and more pages follow.
    More(Page),
    /// The listing ended. `None` when it was skipped because no one is signed in, and a page
    /// marked `absent` when the account cannot see the playlist. Neither is a failure.
    Done(Option<Page>),
    /// YouTube limited the context, showed a bot check, could not be reached, or answered a
    /// server error, and the context backs off. `None` when it was already backing off and sent
    /// nothing. The next page waits for the next scan.
    Stopped(Option<Error>),
}

pub struct SignedIn {
    account: Arc<dyn Innertube>,
    backoff: Mutex<Backoff>,
    /// The next page of each listing that started and has not ended.
    listings: Mutex<HashMap<SourceId, Scan>>,
}

/// What one signed-in InnerTube `browse` request got (for signed-in Posts tab reads).
#[derive(Debug)]
pub enum SignedBrowse {
    /// HTTP 200 JSON body, not logged out. Backoff reset.
    Ok(String),
    /// Signed out, HTTP 401, or `loggedOut: true`. Skipped without backing off.
    SignedOut,
    /// HTTP 404.
    NotFound,
    /// Rate-limited, bot-checked, unreachable, or 5xx. Signed-in context is now backed off.
    Stopped(Option<TransportError>),
    /// Another 4xx refusal that does not back off.
    Failed(TransportError),
}

impl SignedIn {
    pub fn new(account: Arc<dyn Innertube>) -> Self {
        Self {
            account,
            backoff: Mutex::default(),
            listings: Mutex::default(),
        }
    }

    /// Whether a listing may send a request at `now`: someone is signed in and the context is
    /// not backing off.
    pub fn ready(&self, now: Timestamp) -> bool {
        if !self.account.signed_in() {
            // A next page belongs to the session that listed it.
            lock(&self.listings).clear();
            return false;
        }
        lock(&self.backoff).until(now).is_none()
    }

    /// The end of the context's backoff, if it has not ended by `now`.
    pub fn until(&self, now: Timestamp) -> Option<Timestamp> {
        lock(&self.backoff).until(now)
    }

    /// The context's backoff, which signed-in chat shares.
    pub fn backoff(&self) -> &Mutex<Backoff> {
        &self.backoff
    }

    /// Sends one signed-in InnerTube `browse` request (such as the Posts tab), sharing this
    /// context's session check and backoff. Holds no lock during the request.
    pub fn send_browse(&self, body: Value, now: Timestamp, sent: &mut u32) -> SignedBrowse {
        if self.until(now).is_some() {
            return SignedBrowse::Stopped(None);
        }
        if !self.ready(now) {
            return SignedBrowse::SignedOut;
        }
        let answer = self.account.browse(body);
        if !matches!(answer, Answer::SignedOut) {
            *sent += 1;
        }
        match answer {
            Answer::SignedOut | Answer::Http(401, _) => SignedBrowse::SignedOut,
            Answer::Unreachable => {
                lock(&self.backoff).throttled(now);
                SignedBrowse::Stopped(Some(Unreachable.into()))
            }
            Answer::Http(code @ (403 | 429), _) => {
                lock(&self.backoff).throttled(now);
                SignedBrowse::Stopped(Some(Throttled(code).into()))
            }
            Answer::Http(404, _) => SignedBrowse::NotFound,
            Answer::Http(200, body) => match serde_json::from_str::<Value>(&body) {
                Err(_) => {
                    lock(&self.backoff).throttled(now);
                    SignedBrowse::Stopped(Some(Throttled(200).into()))
                }
                Ok(response)
                    if response
                        .pointer("/responseContext/mainAppWebResponseContext/loggedOut")
                        .and_then(Value::as_bool)
                        == Some(true) =>
                {
                    SignedBrowse::SignedOut
                }
                Ok(_) => {
                    lock(&self.backoff).succeeded(now);
                    SignedBrowse::Ok(body)
                }
            },
            Answer::Http(code @ 500.., _) => {
                lock(&self.backoff).throttled(now);
                SignedBrowse::Stopped(Some(ureq::Error::StatusCode(code).into()))
            }
            Answer::Http(code, _) => SignedBrowse::Failed(ureq::Error::StatusCode(code).into()),
        }
    }

    /// Lists the next page of `source`'s members-only uploads into the channel `owner`, resuming
    /// the listing where it stopped. Sends at most one request, adds it to `sent`, and holds no
    /// lock during it. Any other answer YouTube refuses ends the listing with an error.
    pub fn page(
        &self,
        owner: ChannelId,
        source: &SourceId,
        now: Timestamp,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        sent: &mut u32,
    ) -> Result<Listed, Error> {
        if self.until(now).is_some() {
            return Ok(Listed::Stopped(None));
        }
        if !self.ready(now) {
            return Ok(Listed::Done(None));
        }
        let scan = lock(&self.listings)
            .remove(source)
            .unwrap_or_else(|| Scan::with_mode(owner, source, ScanMode::Members));
        let resume = scan.clone();
        let Some(prepared) = scan.prepare(&lock(archive))? else {
            return Ok(Listed::Done(None));
        };
        let mut account = Account {
            session: &*self.account,
            sent,
        };
        let fetched = match prepared.fetch_at(&mut account, now) {
            Ok(fetched) => fetched,
            Err(error) if is_missing(&error) => {
                return Ok(Listed::Done(Some(Page {
                    absent: true,
                    ..Page::default()
                })));
            }
            Err(error) if skips(&error) => return Ok(Listed::Done(None)),
            Err(error) if waits(&error) => {
                lock(&self.backoff).throttled(now);
                lock(&self.listings).insert(source.clone(), resume);
                return Ok(Listed::Stopped(Some(error)));
            }
            Err(error) => return Err(error),
        };
        lock(&self.backoff).succeeded(now);
        let mut archive = lock(archive);
        let (page, next) = fetched.commit(&mut archive, &mut lock(workspace))?;
        if next.is_done() {
            return Ok(Listed::Done(Some(page)));
        }
        lock(&self.listings).insert(source.clone(), next);
        Ok(Listed::More(page))
    }
}

/// Whether YouTube has no such playlist for the account.
fn is_missing(error: &Error) -> bool {
    matches!(error, Error::Transport { source, .. } if source.is::<NotFound>())
}

/// Whether no one is signed in, or YouTube did not accept the session.
fn skips(error: &Error) -> bool {
    matches!(error, Error::Transport { source, .. } if source.is::<NotSignedIn>())
}

/// Whether the context must back off and resume the listing later: YouTube limited it, showed a
/// bot check, could not be reached, or answered a server error. Any other refusal would repeat.
fn waits(error: &Error) -> bool {
    let Error::Transport { source, .. } = error else {
        return false;
    };
    source.is::<Throttled>()
        || source.is::<Unreachable>()
        || matches!(source.downcast_ref(), Some(ureq::Error::StatusCode(500..)))
}

/// Sends the listing's requests through the account and counts those it sent. A bot check is the
/// page that YouTube shows instead of JSON, with HTTP 200.
struct Account<'a> {
    session: &'a dyn Innertube,
    sent: &'a mut u32,
}

#[derive(Debug, thiserror::Error)]
#[error("YouTube could not be reached")]
struct Unreachable;

impl Transport for Account<'_> {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        let body = match request {
            Request::Members { channel } => {
                let id = channel
                    .strip_prefix("UC")
                    .ok_or("not a YouTube channel ID")?;
                json!({ "browseId": format!("VLUUMO{id}") })
            }
            Request::MembersNext { token } => json!({ "continuation": token.as_str() }),
            _ => return Err("only the members listing is signed in".into()),
        };
        let answer = self.session.browse(body);
        if !matches!(answer, Answer::SignedOut) {
            *self.sent += 1;
        }
        match answer {
            Answer::SignedOut | Answer::Http(401, _) => Err(NotSignedIn.into()),
            Answer::Unreachable => Err(Unreachable.into()),
            Answer::Http(code @ (403 | 429), _) => Err(Throttled(code).into()),
            Answer::Http(404, _) => Err(NotFound.into()),
            Answer::Http(200, body) => match serde_json::from_str::<Value>(&body) {
                Err(_) => Err(Throttled(200).into()),
                Ok(response)
                    if response
                        .pointer("/responseContext/mainAppWebResponseContext/loggedOut")
                        .and_then(Value::as_bool)
                        == Some(true) =>
                {
                    Err(NotSignedIn.into())
                }
                Ok(_) => Ok(body),
            },
            Answer::Http(code, _) => Err(ureq::Error::StatusCode(code).into()),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Answers(Mutex<Vec<Answer>>);

    impl Innertube for Answers {
        fn signed_in(&self) -> bool {
            true
        }

        fn browse(&self, _: Value) -> Answer {
            lock(&self.0).remove(0)
        }
    }

    #[test]
    fn answers_skip_back_off_or_end_the_listing_and_count_what_was_sent() {
        let ok = |body: Value| Answer::Http(200, body.to_string());
        let logged_out =
            json!({"responseContext": {"mainAppWebResponseContext": {"loggedOut": true}}});
        let cases = [
            (Answer::SignedOut, "skips", 0),
            (Answer::Http(401, String::new()), "skips", 1),
            (Answer::Http(404, String::new()), "skips", 1),
            (ok(logged_out), "skips", 1),
            (Answer::Http(429, String::new()), "waits", 1),
            (Answer::Http(403, String::new()), "waits", 1),
            (Answer::Http(200, "<html>".into()), "waits", 1),
            (Answer::Unreachable, "waits", 1),
            (Answer::Http(503, String::new()), "waits", 1),
            (Answer::Http(400, String::new()), "ends", 1),
            (ok(json!({"responseContext": {}})), "answers", 1),
        ];
        let request = Request::Members {
            channel: "UC0000000000000000000001".into(),
        };
        for (answer, expected, count) in cases {
            let session = Answers(Mutex::new(vec![answer]));
            let mut sent = 0;
            let mut account = Account {
                session: &session,
                sent: &mut sent,
            };
            let kind = match account.send(&request) {
                Ok(_) => "answers",
                Err(source) => {
                    let error = Error::Transport {
                        request: request.clone(),
                        source,
                    };
                    if skips(&error) || is_missing(&error) {
                        "skips"
                    } else if waits(&error) {
                        "waits"
                    } else {
                        "ends"
                    }
                }
            };
            assert_eq!((kind, sent), (expected, count), "{expected} {count}");
        }
    }
}
