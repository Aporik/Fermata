//! Sends a check's requests, signed out by default, through the InnerTube pacer.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::json;
use ureq::{Agent, RequestBuilder};

use super::{Fetch, Refused, Request};
use crate::queue::Context;
use crate::youtube::account::{Account, Jar, Session, headers as signed};
use crate::youtube::http::{CLIENT, CLIENT_VERSION, agent};
use crate::youtube::{Backoff, Pacer};

const WATCH: &str = "https://www.youtube.com/watch";
const NEXT: &str = "https://www.youtube.com/youtubei/v1/next?prettyPrint=false";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
const LIMIT: u64 = 16 * 1024 * 1024;

/// Sends as a desktop browser in English, without cookies unless made with a session.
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
    /// brand channel when it has one.
    pub fn signed_in(session: &Session) -> Self {
        Self {
            agent: agent(),
            account: Some((session.jar.clone(), session.page_id.clone())),
        }
    }

    pub fn send(&self, request: &Request) -> Result<String, Refused> {
        let response = match request {
            Request::Watch { video } => self
                .headers(self.agent.get(WATCH))?
                .query("v", video)
                .query("hl", "en")
                .query("bpctr", "9999999999")
                .query("has_verified", "1")
                .call(),
            Request::Next { continuation } => self
                .headers(self.agent.post(NEXT))?
                .content_type("application/json")
                .send(
                    json!({
                        "context": { "client": {
                            "clientName": CLIENT, "clientVersion": CLIENT_VERSION,
                            "hl": "en", "gl": "US", "timeZone": "UTC", "utcOffsetMinutes": 0,
                        }},
                        "continuation": continuation,
                    })
                    .to_string(),
                ),
        };
        let response = response.map_err(|error| match error {
            ureq::Error::StatusCode(status @ (403 | 429)) => Refused::Limited(Some(status)),
            ureq::Error::StatusCode(status) => Refused::Status(status),
            error => Refused::Network(error.to_string()),
        })?;
        response
            .into_body()
            .with_config()
            .limit(LIMIT)
            .read_to_string()
            .map_err(|error| Refused::Network(error.to_string()))
    }

    fn headers<B>(&self, request: RequestBuilder<B>) -> Result<RequestBuilder<B>, Refused> {
        let mut request = request
            .header("User-Agent", USER_AGENT)
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("X-Youtube-Client-Name", "1")
            .header("X-Youtube-Client-Version", CLIENT_VERSION);
        if let Some((jar, page_id)) = &self.account {
            for (name, value) in signed(jar, page_id.as_deref()).ok_or(Refused::SignedOut)? {
                request = request.header(name, value);
            }
        }
        Ok(request)
    }
}

/// One request a check sent, for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub start: Timestamp,
    pub took: Duration,
    pub context: Context,
    /// `None` when no response arrived.
    pub status: Option<u16>,
    pub result: Result<usize, Refused>,
    pub backoff_until: Option<Timestamp>,
}

/// Takes a free InnerTube pacer slot for each request and holds back a context that backs off.
/// Signed-in requests share the account's backoff, which a bot check, a network failure, or a
/// server error also starts.
pub struct Paced {
    pacer: Arc<Pacer>,
    anonymous: Arc<Mutex<Backoff>>,
    account: Arc<dyn Account + Send>,
    stopped: Box<dyn Fn() -> bool + Send>,
    http: Http,
    /// The session that signed the last signed-in request.
    session: Option<u64>,
    /// What each request did, oldest first, until the caller takes them.
    pub sent: Vec<Sent>,
}

impl Paced {
    pub fn new(
        pacer: Arc<Pacer>,
        anonymous: Arc<Mutex<Backoff>>,
        account: Arc<dyn Account + Send>,
        stopped: Box<dyn Fn() -> bool + Send>,
    ) -> Self {
        Self {
            pacer,
            anonymous,
            account,
            stopped,
            http: Http::default(),
            session: None,
            sent: Vec::new(),
        }
    }

    fn backoff(&self, context: Context) -> &Mutex<Backoff> {
        match context {
            Context::Anonymous => &self.anonymous,
            Context::SignedIn => self.account.backoff(),
        }
    }

    fn backs_off(&self, context: Context) -> bool {
        lock(self.backoff(context))
            .until(Timestamp::now())
            .is_some()
    }
}

impl Fetch for Paced {
    fn send(&mut self, request: &Request, context: Context) -> Result<String, Refused> {
        if self.backs_off(context) {
            return Err(Refused::Limited(None));
        }
        if !self.pacer.take_spare(&Timestamp::now, &*self.stopped) {
            return Err(Refused::Stopped);
        }
        // The slot can wait for probes, which may have hit a limit meanwhile.
        if self.backs_off(context) {
            return Err(Refused::Limited(None));
        }
        let signed = match context {
            Context::Anonymous => None,
            Context::SignedIn => {
                let session = self.account.session().ok_or(Refused::SignedOut)?;
                self.session = Some(session.id);
                Some(Http::signed_in(&session))
            }
        };
        let start = Timestamp::now();
        let began = Instant::now();
        let result = signed.as_ref().unwrap_or(&self.http).send(request);
        let took = began.elapsed();
        let backoff = self.backoff(context);
        let status = match &result {
            Ok(_) => {
                lock(backoff).succeeded(start);
                Some(200)
            }
            Err(Refused::Limited(status)) => {
                lock(backoff).throttled(Timestamp::now());
                *status
            }
            Err(Refused::Status(status)) => {
                if context == Context::SignedIn && *status >= 500 {
                    lock(backoff).throttled(Timestamp::now());
                }
                Some(*status)
            }
            Err(Refused::Network(_)) => {
                if context == Context::SignedIn {
                    lock(backoff).throttled(Timestamp::now());
                }
                None
            }
            Err(Refused::SignedOut | Refused::Stopped) => None,
        };
        let backoff_until = lock(backoff).until(Timestamp::now());
        self.sent.push(Sent {
            start,
            took,
            context,
            status,
            result: result.as_ref().map(String::len).map_err(Clone::clone),
            backoff_until,
        });
        result
    }

    fn signed_in(&self) -> bool {
        self.account.session().is_some()
    }

    fn limited(&mut self, context: Context) {
        let until = {
            let mut backoff = lock(self.backoff(context));
            backoff.throttled(Timestamp::now());
            backoff.until(Timestamp::now())
        };
        if let Some(sent) = self.sent.last_mut() {
            sent.backoff_until = until;
        }
    }

    fn expired(&mut self) -> bool {
        self.session
            .take()
            .is_some_and(|id| self.account.expired(id))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
