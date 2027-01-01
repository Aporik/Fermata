//! Requests to one service. Nothing here keeps or reports what a service says, since a message
//! can repeat the key or the text it was sent.
use std::io::Read;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use fermata_core::import::Cancel;
use fermata_core::language::Error;
use fermata_core::translation::{Answer, Request, Writer};
use serde::Deserialize;
use serde_json::Value;
use ureq::Agent;
use ureq::http::Response;

use super::address::Address;
use super::dialect::Dialect;
use crate::asset;
use crate::language::{Result, child};

const CONNECT: Duration = Duration::from_secs(10);
/// What a check asks.
const PROBE: &str = "Translate into Korean. Answer with the translation alone.\n\nこんにちは";

pub(super) struct Client {
    agent: Agent,
    address: Address,
    key: Option<String>,
    cancel: Cancel,
    /// For one request, from sending it to the whole reply.
    timeout: Duration,
    /// Requests sent so far.
    pub requests: u32,
}

/// Why a request has no reply. Dropped where it is read, except its [`Error`].
pub(super) struct Refusal {
    pub error: Error,
    /// The service's words in lower case, for [`Dialect::adapt`] alone.
    pub reason: String,
    retry_after: Option<Duration>,
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self {
            error,
            reason: String::new(),
            retry_after: None,
        }
    }
}

type Reply = std::result::Result<Vec<u8>, Refusal>;

impl Client {
    pub fn new(address: Address, key: Option<String>, cancel: Cancel, timeout: Duration) -> Self {
        let agent = asset::agent()
            .https_only(address.https())
            .max_redirects(0)
            // A connection that waits between requests can close just as the next one starts.
            .max_idle_connections(0)
            .timeout_resolve(Some(CONNECT))
            .timeout_connect(Some(CONNECT))
            // A model can think for minutes before the first byte.
            .timeout_recv_response(Some(timeout))
            // Names neither the app nor the person.
            .user_agent("ureq");
        let agent = if address.https() {
            agent
        } else {
            // A proxy elsewhere would carry the text in the open.
            agent.proxy(None)
        };
        Self {
            agent: agent.build().into(),
            address,
            key,
            cancel,
            timeout,
            requests: 0,
        }
    }

    #[cfg(test)]
    pub fn hurry(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// One request, stopped at once by a cancel. The thread left behind ends with its socket.
    pub fn send(&mut self, endpoint: &str, body: Option<&Value>) -> Reply {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        self.requests += 1;
        let (agent, url) = (self.agent.clone(), self.address.url(endpoint));
        let auth = self.key.as_ref().map(|key| format!("Bearer {key}"));
        let body = body.map(|body| body.to_string().into_bytes());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let response = match body {
                Some(body) => {
                    let mut request = agent.post(url).header("Content-Type", "application/json");
                    if let Some(auth) = auth {
                        request = request.header("Authorization", auth);
                    }
                    request.send(body)
                }
                None => {
                    let mut request = agent.get(url);
                    if let Some(auth) = auth {
                        request = request.header("Authorization", auth);
                    }
                    request.call()
                }
            };
            let _ = tx.send(Ok(response
                .map_err(|error| lost(&error))
                .map_err(Refusal::from)
                .and_then(read)));
        });
        match child::wait(&self.cancel, Instant::now() + self.timeout, rx) {
            Ok(reply) => reply,
            Err(error) => {
                self.agent.clone().shutdown();
                Err(error.into())
            }
        }
    }

    pub fn ask(
        &mut self,
        model: &str,
        dialect: &Dialect,
        request: &Request,
    ) -> std::result::Result<Answer, Refusal> {
        let body = dialect.body(model, request);
        self.send("chat/completions", Some(&body))
            .and_then(|reply| answer(&reply))
    }
}

/// A connection that failed. Its details can hold the address.
fn lost(error: &ureq::Error) -> Error {
    use ureq::Timeout;
    match error {
        ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect) => Error::Unreachable,
        ureq::Error::Timeout(_) => Error::Timeout,
        ureq::Error::Io(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::Tls(_)
        | ureq::Error::NativeTls(_) => Error::Unreachable,
        _ => Error::Protocol,
    }
}

fn read(mut response: Response<ureq::Body>) -> Reply {
    const REPLY: u64 = 4 << 20;
    const REASON: u64 = 64 << 10;
    let status = response.status().as_u16();
    if status == 200 {
        let body = response.body_mut().with_config().limit(REPLY).read_to_vec();
        return body.map_err(|error| lost(&error).into());
    }
    let retry_after = (response.headers().get("retry-after"))
        .and_then(|value| asset::delay(value.to_str().ok()?, SystemTime::now()));
    let mut body = Vec::new();
    // A reason cut short still helps.
    let _ = response
        .body_mut()
        .as_reader()
        .take(REASON)
        .read_to_end(&mut body);
    Err(Refusal {
        retry_after,
        ..refusal(status, &body)
    })
}

/// Reads a refusal by its status and what it names, not by who sent it.
fn refusal(status: u16, body: &[u8]) -> Refusal {
    let reason = String::from_utf8_lossy(body).to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| reason.contains(word));
    let model = says(&[
        "model_not_found",
        "model not found",
        "model not exist",
        "invalid model",
        "unknown model",
        "not a valid model",
    ]) || (status == 404 && says(&["model"]));
    let error = match status {
        400 | 403 | 404 | 422 if model => Error::UnknownModel,
        401 | 403 => Error::KeyRefused,
        400 if says(&["api key", "api_key"]) => Error::KeyRefused,
        // The text, not the request, was the problem.
        400 if says(&["content_filter", "content management policy"]) => Error::Rejected,
        400 | 413 | 422 => Error::InvalidInput,
        402 => Error::Unpaid,
        429 if says(&["insufficient_quota", "insufficient balance"]) => Error::Unpaid,
        429 | 503 | 529 => Error::Busy,
        408 | 504 => Error::Timeout,
        500..=599 => Error::Backend,
        // The redirect of a moved address could take the key to another host.
        300..=399 | 404 | 405 | 410 => Error::NotFound,
        _ => Error::Protocol,
    };
    Refusal {
        error,
        reason,
        retry_after: None,
    }
}

#[derive(Deserialize)]
struct Completion {
    choices: Option<Vec<Choice>>,
    /// Gateways report a failure behind them with status 200.
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    refusal: Option<String>,
}

fn answer(reply: &[u8]) -> std::result::Result<Answer, Refusal> {
    // A web page can answer at an address without an API.
    let reply: Value = serde_json::from_slice(reply).map_err(|_| Error::NotFound)?;
    let completion: Completion = serde_json::from_value(reply).map_err(|_| Error::Protocol)?;
    if let Some(error) = completion.error {
        let status = (error["code"].as_u64()).and_then(|code| u16::try_from(code).ok());
        return Err(refusal(status.unwrap_or(500), error.to_string().as_bytes()));
    }
    let choice = (completion.choices.into_iter().flatten().next()).ok_or(Error::Protocol)?;
    let reason = choice.finish_reason.as_deref();
    let cut = matches!(reason, Some("length" | "max_tokens" | "model_length"));
    if reason == Some("content_filter") {
        return Err(Error::Rejected.into());
    }
    let Message { content, refusal } = choice.message;
    if refusal.is_some_and(|text| !text.trim().is_empty()) {
        return Err(Error::Rejected.into());
    }
    let text = content.unwrap_or_default();
    if text.trim().is_empty() && !cut {
        return Err(Error::Rejected.into());
    }
    Ok(Answer { text, cut })
}

/// The connection as it was opened. The settings can change meanwhile.
pub(crate) struct Session {
    client: Client,
    model: String,
    dialect: Dialect,
    /// The pause that the service asked for with its last refusal.
    pub retry_after: Option<Duration>,
}

impl Session {
    pub(super) fn new(client: Client, model: String, dialect: Dialect) -> Self {
        Self {
            client,
            model,
            dialect,
            retry_after: None,
        }
    }

    #[cfg(test)]
    pub fn hurry(&mut self, timeout: Duration) {
        self.client.hurry(timeout);
    }
}

impl Writer for Session {
    /// Services have no `min_p`, which changes nothing for a greedy request.
    fn write(&mut self, request: &Request) -> Result<Answer> {
        match self.client.ask(&self.model, &self.dialect, request) {
            // The service would not write this text, whatever else it does.
            Err(refusal) if refusal.error == Error::Rejected => Ok(Answer::unanswered()),
            Err(refusal) => {
                self.retry_after = refusal.retry_after;
                Err(refusal.error)
            }
            Ok(answer) => Ok(answer),
        }
    }
}

/// Asks until the service takes a request, dropping what it refuses.
pub(super) fn learn(client: &mut Client, model: &str) -> Result<Dialect> {
    // Each dialect leaves out what it does not send.
    let request = Request {
        prompt: PROBE.into(),
        output_tokens: 0,
        temperature: 0.0,
        top_k: 1,
        top_p: 1.0,
        min_p: 0.0,
        seed: 0,
    };
    let mut dialect = Dialect::default();
    loop {
        match client.ask(model, &dialect, &request) {
            Ok(answer) if answer.cut => return Err(Error::OutputLimit),
            Ok(_) => return Ok(dialect),
            Err(refusal) => match refusal.error {
                Error::InvalidInput if dialect.adapt(&refusal.reason) => {}
                error => return Err(error),
            },
        }
    }
}
