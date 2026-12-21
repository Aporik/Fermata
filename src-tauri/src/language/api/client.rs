//! Requests to one service. Nothing here keeps or reports what a service says, since a message
//! can repeat the key or the text it was sent.
use std::io::Read;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use fermata_core::import::Cancel;
use fermata_core::language::{Error, Model, Request};
use fermata_core::music::detection::rest;
use fermata_core::translation::{self, Answer};
use serde::Deserialize;
use serde_json::Value;
use ureq::Agent;
use ureq::http::Response;

use super::address::Address;
use super::dialect::{Dialect, Format};
use crate::asset;
use crate::language::{Result, child};

const CONNECT: Duration = Duration::from_secs(10);
/// The longest pause between tries that a run waits out.
const PATIENCE: Duration = Duration::from_secs(60);

pub(super) struct Client {
    agent: Agent,
    pub address: Address,
    key: Option<String>,
    cancel: Cancel,
    /// For one request, from sending it to the whole reply.
    timeout: Duration,
    /// How often a busy or failing service gets the same request again.
    retries: u32,
    /// The pause before the first retry, then twice as long each time.
    pause: Duration,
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
    pub fn new(
        address: Address,
        key: Option<String>,
        cancel: Cancel,
        timeout: Duration,
        retries: u32,
    ) -> Self {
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
            retries,
            pause: Duration::from_secs(2),
            requests: 0,
        }
    }

    #[cfg(test)]
    pub fn hurry(&mut self, timeout: Duration) {
        self.timeout = timeout;
        self.pause = Duration::from_millis(1);
    }

    /// One request, stopped at once by a cancel. The thread left behind ends with its socket.
    fn once(&mut self, endpoint: &str, body: Option<Vec<u8>>) -> Reply {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        self.requests += 1;
        let (agent, url) = (self.agent.clone(), self.address.url(endpoint));
        let auth = self.key.as_ref().map(|key| format!("Bearer {key}"));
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

    /// Reads each reply with `read`, whose refusals count like the server's own, as gateways put
    /// some into a successful reply.
    pub fn send<T>(
        &mut self,
        endpoint: &str,
        body: Option<&Value>,
        read: impl Fn(Vec<u8>) -> std::result::Result<T, Refusal>,
    ) -> std::result::Result<T, Refusal> {
        let body = body.map(|body| body.to_string().into_bytes());
        let mut pause = self.pause;
        for left in (0..=self.retries).rev() {
            let refusal = match self.once(endpoint, body.clone()).and_then(&read) {
                Err(refusal) if left > 0 => refusal,
                reply => return reply,
            };
            let wait = match refusal.error {
                Error::Busy => refusal.retry_after.unwrap_or(pause),
                Error::Backend | Error::Unreachable => pause,
                _ => return Err(refusal),
            };
            if wait > PATIENCE {
                return Err(refusal);
            }
            rest(wait, &self.cancel);
            pause *= 2;
        }
        unreachable!("the last try returns")
    }

    /// One answer. With a null schema the service writes plain text.
    pub fn ask(
        &mut self,
        model: &str,
        dialect: &Dialect,
        request: &Request<'_>,
    ) -> std::result::Result<Answer, Refusal> {
        let body = dialect.body(model, request);
        self.send("chat/completions", Some(&body), |reply| answer(&reply))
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

/// The text of an answer that has to be whole.
fn whole(answer: Answer) -> std::result::Result<String, Refusal> {
    if answer.cut {
        return Err(Error::OutputLimit.into());
    }
    Ok(answer.text)
}

/// What follows the reasoning that some servers leave in the text.
fn after_reasoning(text: &str) -> &str {
    (text.rsplit_once("</think>")).map_or(text, |(_, answer)| answer)
}

/// The answer in a reply that can wrap it in reasoning, prose or a code block: the longest whole
/// JSON object.
pub(super) fn object(text: &str) -> Option<Value> {
    let text = after_reasoning(text);
    let mut found: Option<(usize, Value)> = None;
    let mut at = 0;
    while let Some(open) = text[at..].find('{') {
        at += open;
        let mut values = serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>();
        match values.next() {
            Some(Ok(value)) => {
                let length = values.byte_offset();
                if found.as_ref().is_none_or(|(longest, _)| length > *longest) {
                    found = Some((length, value));
                }
                at += length;
            }
            _ => at += 1,
        }
    }
    found.map(|(_, value)| value)
}

/// One run's connection. The settings can change meanwhile.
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

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn host(&self) -> &str {
        self.client.address.host()
    }

    pub fn decoding(&self) -> fermata_core::archive::summary::Decoding {
        self.dialect.decoding()
    }

    pub fn requests(&self) -> u32 {
        self.client.requests
    }

    #[cfg(test)]
    pub fn hurry(&mut self, timeout: Duration) {
        self.client.hurry(timeout);
    }
}

impl Model for Session {
    fn tokens(&mut self, prompt: &str) -> Result<usize> {
        Ok(self.dialect.tokens(prompt))
    }

    fn generate(&mut self, request: &Request<'_>) -> Result<Value> {
        let text = (self.client.ask(&self.model, &self.dialect, request))
            .and_then(whole)
            .map_err(|refusal| refusal.error)?;
        object(&text).ok_or(Error::Rejected)
    }
}

impl translation::Writer for Session {
    /// Services have no `min_p`, which changes nothing for a greedy request.
    fn write(&mut self, request: &translation::Request) -> Result<Answer> {
        let request = Request {
            prompt: &request.prompt,
            json_schema: &Value::Null,
            temperature: Some(request.temperature),
            top_k: Some(request.top_k),
            top_p: Some(request.top_p),
            seed: Some(request.seed),
            output_tokens: request.output_tokens,
        };
        match self.client.ask(&self.model, &self.dialect, &request) {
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
pub(super) fn learn(client: &mut Client, model: &str, probe: &(String, Value)) -> Result<Dialect> {
    let (prompt, schema) = probe;
    // Each dialect leaves out what it does not send.
    let request = Request {
        prompt,
        json_schema: schema,
        temperature: Some(0.0),
        top_k: Some(1),
        top_p: Some(1.0),
        seed: Some(42),
        output_tokens: 0,
    };
    let complete = |value: &Value| {
        (schema["required"].as_array().into_iter().flatten())
            .all(|name| name.as_str().is_some_and(|name| value.get(name).is_some()))
    };
    let mut dialect = Dialect::default();
    if schema.is_null() {
        // Nothing to simplify, so a refusal is not asked again in the same words.
        dialect.format = Format::Prompt;
    }
    loop {
        match client.ask(model, &dialect, &request).and_then(whole) {
            Ok(_) if schema.is_null() => return Ok(dialect),
            Ok(text) => {
                let bare = serde_json::from_str(after_reasoning(&text).trim())
                    .ok()
                    .filter(|value| complete(value));
                if bare.is_some() {
                    return Ok(dialect);
                }
                // A service that takes `response_format` and ignores it needs the prompt.
                if dialect.format != Format::Prompt {
                    dialect.format = Format::Prompt;
                } else if object(&text).as_ref().is_some_and(complete) {
                    return Ok(dialect);
                } else {
                    return Err(Error::Rejected);
                }
            }
            Err(refusal) => match refusal.error {
                Error::InvalidInput if dialect.adapt(&refusal.reason) => {}
                // Some servers fail on a schema they cannot follow.
                Error::Backend if dialect.simplify() => {}
                error => return Err(error),
            },
        }
    }
}
