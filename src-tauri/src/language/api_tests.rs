//! Checks and runs against a local server that stands in for services with different habits.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

use fermata_core::language::{Model, Request};
use fermata_core::summaries;
use serde_json::json;

use super::super::catalog::SUMMARY;
use super::*;

/// Would show up in a log, an error or the page.
const KEY: &str = "sk-private-key";

#[derive(Clone)]
pub(in crate::language) struct Seen {
    pub path: String,
    /// In lower case, one header a line.
    pub headers: String,
    pub body: Value,
}

/// `None` keeps the connection open without an answer.
pub(in crate::language) type Answer = Option<(u16, &'static str, String)>;

pub(in crate::language) struct Server {
    pub root: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    pub fn new(answer: impl Fn(&Seen) -> Answer + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let (shared, answer) = (seen.clone(), Arc::new(answer));
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (shared, answer) = (shared.clone(), answer.clone());
                thread::spawn(move || serve(&stream, &shared, &*answer));
            }
        });
        Self { root, seen }
    }

    /// A service that lists `models` and answers each chat request with `answer`.
    pub fn chat(
        models: &'static [&'static str],
        answer: impl Fn(&Value) -> Answer + Send + Sync + 'static,
    ) -> Self {
        Self::new(move |seen| match &*seen.path {
            "/v1/models" => {
                let data: Vec<_> = models.iter().map(|id| json!({"id":id})).collect();
                Some((200, "", json!({"data":data}).to_string()))
            }
            "/v1/chat/completions" => answer(&seen.body),
            _ => Some((404, "", "404 page not found".into())),
        })
    }

    pub fn seen(&self) -> Vec<Seen> {
        lock(&self.seen).clone()
    }

    fn chats(&self) -> Vec<Value> {
        (self.seen().into_iter())
            .filter(|seen| seen.path.ends_with("/chat/completions"))
            .map(|seen| seen.body)
            .collect()
    }
}

fn serve(
    stream: &TcpStream,
    seen: &Mutex<Vec<Seen>>,
    answer: &dyn Fn(&Seen) -> Answer,
) -> Option<()> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let path = line.split(' ').nth(1)?.to_owned();
    let mut headers = String::new();
    loop {
        line.clear();
        reader.read_line(&mut line).ok()?;
        if line.trim().is_empty() {
            break;
        }
        headers.push_str(&line.to_lowercase());
    }
    let length = (headers.lines())
        .find_map(|line| line.strip_prefix("content-length: "))
        .map_or(0, |length| length.trim().parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let request = Seen {
        path,
        headers,
        body: serde_json::from_slice(&body).unwrap_or_default(),
    };
    lock(seen).push(request.clone());
    let Some((status, extra, body)) = answer(&request) else {
        // Until the client gives up.
        let _ = reader.read(&mut [0]);
        return None;
    };
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .ok()
}

pub(in crate::language) fn said(text: &str) -> Answer {
    let choice = json!({"finish_reason":"stop", "message":{"role":"assistant", "content":text}});
    Some((200, "", json!({"choices":[choice]}).to_string()))
}

pub(in crate::language) fn refuses(status: u16, message: &str) -> Answer {
    Some((status, "", json!({"error":{"message":message}}).to_string()))
}

const GOOD: &str = r#"{"sentences":[{"first":1,"last":1,"text":"좋습니다."}],"keywords":["말"]}"#;

struct Fixture {
    api: Api,
    folder: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let api = Api::load(folder.path().join("api"));
        Self { api, folder }
    }

    fn check(&self, address: &str, key: Option<&str>, model: &str) -> Checked {
        (self.api).check(&SUMMARY, address, key, model, &summaries::probe())
    }

    fn connect(&self, server: &Server, key: Option<&str>, model: &str) {
        let checked = self.check(&server.root, key, model);
        let proven = checked.result.expect("a working connection");
        assert!(self.api.keep(proven).unwrap());
    }

    fn problem(&self, address: &str, key: Option<&str>, model: &str) -> Option<ApiProblem> {
        self.check(address, key, model).result.err()
    }

    fn file(&self) -> String {
        fs::read_to_string(self.folder.path().join("api").join(FILE)).unwrap_or_default()
    }

    fn session(&self, cancel: &Cancel, timeout: Duration) -> Session {
        let mut session = self.api.open(&SUMMARY, cancel).unwrap();
        session.hurry(timeout);
        session
    }
}

fn ask(session: &mut Session) -> Result<Value, Error> {
    let schema = json!({"type":"object"});
    let decoding = session.decoding();
    session.generate(&Request {
        prompt: "질문",
        json_schema: &schema,
        temperature: Some(0.0),
        top_k: Some(1),
        top_p: Some(1.0),
        seed: Some(42),
        output_tokens: decoding.segment_tokens,
    })
}

const MINUTE: Duration = Duration::from_secs(60);

#[test]
fn a_check_learns_what_each_service_accepts() {
    /// The fields a service's last request keeps.
    fn kept(answer: impl Fn(&Value) -> Answer + Send + Sync + 'static) -> Vec<String> {
        let f = Fixture::new();
        let server = Server::chat(&["m"], answer);
        f.connect(&server, None, "m");
        let last = server.chats().pop().unwrap();
        assert_eq!(last["model"], "m");
        // Runs send the same.
        let mut session = f.session(&Cancel::default(), MINUTE);
        let decoding = session.decoding();
        let sent = [
            ("temperature", decoding.temperature.is_some()),
            ("top_k", decoding.top_k.is_some()),
            ("top_p", decoding.top_p.is_some()),
            ("seed", decoding.seed.is_some()),
        ];
        for (name, sent) in sent {
            assert_eq!(last.get(name).is_some(), sent, "{name}");
        }
        let limit = last.get("max_tokens").or(last.get("max_completion_tokens"));
        assert_eq!(limit, Some(&json!(decoding.segment_tokens)));
        ask(&mut session).unwrap();
        let mut fields: Vec<_> = last.as_object().unwrap().keys().cloned().collect();
        fields.retain(|name| name != "model" && name != "messages");
        fields.sort();
        fields
    }

    // llama-server takes everything a local run sends.
    let all = [
        "max_tokens",
        "response_format",
        "seed",
        "temperature",
        "top_k",
        "top_p",
    ];
    assert_eq!(kept(|_| said(GOOD)), all);

    // A reasoning model names each field it does not take.
    let picky = |body: &Value| {
        if body.get("max_tokens").is_some() {
            return refuses(
                400,
                "Unsupported parameter: 'max_tokens'. Use 'max_completion_tokens' instead.",
            );
        }
        for name in ["top_k", "temperature", "top_p", "seed"] {
            if body.get(name).is_some() {
                return refuses(400, &format!("Unsupported parameter: '{name}'."));
            }
        }
        let schema = body["response_format"]["json_schema"]["schema"].to_string();
        if schema.contains("pattern") || schema.contains("enum") {
            return refuses(400, "Invalid schema for response_format 'answer'");
        }
        said(GOOD)
    };
    assert_eq!(kept(picky), ["max_completion_tokens", "response_format"]);

    // A service that never says what it dislikes.
    let mute = |body: &Value| {
        let known = ["model", "messages", "max_tokens", "temperature", "top_p"];
        let strange = |name: &String| !known.contains(&name.as_str());
        if body.as_object().unwrap().keys().any(strange) {
            return Some((422, "", String::new()));
        }
        said(GOOD)
    };
    assert!(!kept(mute).contains(&"response_format".into()));

    // One that refuses the old limit without naming the new one keeps everything else.
    let strict = |body: &Value| match body.get("max_tokens") {
        Some(_) => refuses(400, "Unknown parameter: 'max_tokens'"),
        None => said(GOOD),
    };
    let fields = kept(strict);
    assert_eq!((fields.len(), &*fields[0]), (6, "max_completion_tokens"));

    // Reasoning in the text does not hide that the format was followed.
    let thinks = |_: &Value| said(&format!("<think>{{}} well</think>\n{GOOD}"));
    assert_eq!(kept(thinks), all);

    // One that takes `response_format`, ignores it and wraps the answer.
    let chatty = |_: &Value| said(&format!("Here you go:\n```json\n{GOOD}\n```"));
    assert!(!kept(chatty).contains(&"response_format".into()));

    // One that fails on a schema.
    let fragile = |body: &Value| match body.get("response_format") {
        Some(_) => refuses(500, "failed to load the grammar"),
        None => said(GOOD),
    };
    assert_eq!(
        kept(fragile),
        ["max_tokens", "seed", "temperature", "top_k", "top_p"]
    );
}

#[test]
fn a_small_window_shrinks_the_budget_and_a_missing_format_moves_into_the_prompt() {
    let f = Fixture::new();
    let server = Server::chat(&[], |body| {
        if body["max_tokens"].as_u64().unwrap() > 4096 {
            return refuses(400, "max_tokens is too large: 8192");
        }
        if body.get("response_format").is_some() {
            return refuses(400, "response_format is unavailable now");
        }
        said(GOOD)
    });
    f.connect(&server, None, "m");
    let mut session = f.session(&Cancel::default(), MINUTE);
    let decoding = session.decoding();
    assert_eq!(
        (decoding.context_tokens, decoding.segment_tokens),
        (8192, 2048)
    );
    // The estimate covers the schema that goes along.
    let content = server.chats().pop().unwrap()["messages"][0]["content"].clone();
    let content = content.as_str().unwrap();
    assert!(content.contains("JSON Schema") && content.contains(r#""keywords""#));
    let (prompt, _) = summaries::probe();
    assert!(session.tokens(&prompt).unwrap() > content.chars().count());
}

#[test]
fn a_failed_check_says_what_to_fix_and_changes_nothing() {
    use ApiProblem as P;
    let f = Fixture::new();
    let good = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&good, Some(KEY), "m");
    let before = f.file();
    let answers: [(fn() -> Answer, ApiProblem); 11] = [
        (|| refuses(401, "Incorrect API key"), P::Key),
        (|| refuses(403, "no access"), P::Key),
        (|| refuses(400, "API key not valid."), P::Key),
        (|| refuses(404, "The model `m` does not exist"), P::Model),
        (|| refuses(400, "m is not a valid model ID"), P::Model),
        (|| refuses(402, "Insufficient credits"), P::Unpaid),
        (|| refuses(429, "insufficient_quota"), P::Unpaid),
        (|| refuses(429, "slow down"), P::Busy),
        (|| Some((404, "", "404 page not found".into())), P::Address),
        (|| Some((200, "", "<html></html>".into())), P::Address),
        (|| said("I cannot help with that."), P::Unusable),
    ];
    for (answer, problem) in answers {
        let server = Server::chat(&["m", "other"], move |_| answer());
        let checked = f.check(&server.root, Some(KEY), "m");
        assert!(checked.result.err() == Some(problem), "{problem:?}");
        // The names help to fix a wrong one.
        assert_eq!(checked.models, ["m", "other"]);
    }
    let down = Server::chat(&["m"], |_| refuses(500, "down"));
    assert_eq!(f.problem(&down.root, None, "m"), Some(P::Server));
    // Nobody listens on a port that was just free.
    let free = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let closed = format!("http://{free}/v1");
    assert_eq!(f.problem(&closed, None, "m"), Some(P::Unreachable));
    assert_eq!(
        f.problem("http://example.com", None, "m"),
        Some(P::Insecure)
    );
    assert_eq!(
        f.problem("https://u:p@example.com", None, "m"),
        Some(P::Address)
    );
    assert_eq!(f.problem(&good.root, Some("sk\nkey"), "m"), Some(P::Key));
    assert_eq!(f.file(), before);
}

#[test]
fn a_missing_name_takes_the_only_model_or_offers_the_list() {
    let f = Fixture::new();
    let one = Server::chat(&["only"], |_| said(GOOD));
    f.connect(&one, None, "");
    assert_eq!(f.api.view(&SUMMARY).unwrap().model.unwrap(), "only");
    let many = Server::chat(&["b", "a"], |_| said(GOOD));
    let checked = f.check(&many.root, None, " ");
    assert!(checked.result.err() == Some(ApiProblem::Model));
    assert_eq!(checked.models, ["a", "b"]);
    assert!(many.chats().is_empty());
    // A key that may only chat, and a server that lists nothing.
    let hidden = Server::new(|seen| match &*seen.path {
        "/v1/models" => refuses(403, "missing scope"),
        _ => said(GOOD),
    });
    assert_eq!(f.problem(&hidden.root, None, ""), Some(ApiProblem::Key));
    f.connect(&hidden, None, "m");
}

#[test]
fn the_key_stays_encrypted_and_out_of_every_answer() {
    let f = Fixture::new();
    let echo = Server::chat(&["m"], |_| {
        refuses(401, &format!("Incorrect API key: {KEY}"))
    });
    let events = crate::diagnostics::capture(|| {
        let checked = f.check(&echo.root, Some(KEY), "private-model");
        assert!(checked.result.err() == Some(ApiProblem::Key));
        let good = Server::chat(&["m"], |_| said(GOOD));
        f.connect(&good, Some(KEY), "private-model");
    });
    assert_eq!(events.len(), 2);
    let log = serde_json::to_string(&events).unwrap();
    for secret in [KEY, "private-model", "127.0.0.1", "좋습니다", "Reply"] {
        assert!(!log.contains(secret), "{secret}");
    }
    assert!(!f.file().contains(KEY));
    // The next launch reads it back.
    let again = Api::load(f.folder.path().join("api"));
    let view = again.view(&SUMMARY).unwrap();
    assert!(view.keyed && view.chosen);
    assert!(again.open(&SUMMARY, &Cancel::default()).is_ok());
    // A file from another Windows user holds a key that this one cannot open.
    let mut foreign: Value = serde_json::from_str(&f.file()).unwrap();
    foreign["key"] = json!(STANDARD.encode("someone else's"));
    fs::write(&again.path, foreign.to_string()).unwrap();
    let foreign = Api::load(f.folder.path().join("api"));
    let refused = foreign.open(&SUMMARY, &Cancel::default()).err();
    assert_eq!(refused, Some(Error::KeyRefused));
}

#[test]
fn no_redirect_or_new_address_carries_the_key_elsewhere() {
    let f = Fixture::new();
    let other = Server::chat(&["m"], |_| said(GOOD));
    let target = other.root.clone();
    let location: &'static str = format!("Location: {target}/chat/completions\r\n").leak();
    for status in [301, 307, 308] {
        let moved = Server::new(move |_| Some((status, location, String::new())));
        assert_eq!(
            f.problem(&moved.root, Some(KEY), "m"),
            Some(ApiProblem::Address)
        );
    }
    assert!(other.seen().is_empty());

    let first = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&first, Some(KEY), "m");
    let auth = format!("authorization: bearer {KEY}");
    assert!(first.seen().iter().all(|seen| seen.headers.contains(&auth)));
    // The same server keeps the saved key. Another one, even on this PC, never gets it.
    f.connect(&first, None, "m2");
    assert!(first.seen().iter().all(|seen| seen.headers.contains(&auth)));
    assert!(f.api.view(&SUMMARY).unwrap().keyed);
    f.connect(&other, None, "m");
    assert!((other.seen().iter()).all(|seen| !seen.headers.contains("authorization")));
    assert!(!f.api.view(&SUMMARY).unwrap().keyed);
}

#[test]
fn a_later_choice_outlives_an_earlier_check() {
    let f = Fixture::new();
    let server = Server::chat(&["m"], |_| said(GOOD));
    assert!(
        !f.api.choose(&SUMMARY, true).unwrap(),
        "nothing is saved yet"
    );
    f.connect(&server, None, "m");
    let late = f.check(&server.root, None, "m2").result.ok().unwrap();
    // The person went back to a local model during the check.
    assert!(!f.api.forget().unwrap(), "it is in use");
    assert!(f.api.choose(&SUMMARY, false).unwrap());
    assert!(!f.api.keep(late).unwrap());
    let view = f.api.view(&SUMMARY).unwrap();
    assert!(!view.chosen && !view.used && view.model.unwrap() == "m");
    assert!(f.api.forget().unwrap());
    assert!(f.api.view(&SUMMARY).is_none() && f.file().is_empty());
}

#[test]
fn a_stopped_check_ends_at_once_sends_no_more_and_saves_nothing() {
    for (silent, model) in [("models", ""), ("models", "m"), ("chat/completions", "m")] {
        let f = Fixture::new();
        let server = Server::new(move |seen| {
            (!seen.path.ends_with(silent)).then(|| (404, "", String::new()))
        });
        let events = thread::scope(|scope| {
            scope.spawn(|| {
                while !(server.seen().iter()).any(|seen| seen.path.ends_with(silent)) {
                    thread::yield_now();
                }
                f.api.stop();
            });
            crate::diagnostics::capture(|| {
                let start = Instant::now();
                assert!(f.check(&server.root, None, model).result.is_err());
                assert!(start.elapsed() < Duration::from_secs(20));
            })
        });
        assert!(server.seen().last().unwrap().path.ends_with(silent));
        let [Event::LanguageApi(event)] = &events[..] else {
            panic!("{events:?}")
        };
        assert_eq!(event.outcome, RuntimeOutcome::Cancelled, "{silent}");
        assert!(f.api.view(&SUMMARY).is_none());
    }
}

#[test]
fn a_second_purpose_shares_the_connection_and_keeps_its_own_model() {
    let other = Purpose {
        folder: "translation",
        ..SUMMARY
    };
    let f = Fixture::new();
    let first = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&first, Some(KEY), "m");
    let view = f.api.view(&other).unwrap();
    assert!(view.keyed && view.used && !view.chosen && view.model.is_none());
    assert!(!f.api.choose(&other, true).unwrap(), "not checked yet");
    // It moves to another server, where summaries stay chosen until the person decides.
    let second = Server::chat(&["n"], |_| said(GOOD));
    let checked = (f.api).check(&other, &second.root, None, "n", &summaries::probe());
    assert!(
        f.api
            .keep(checked.result.unwrap_or_else(|p| panic!("{p:?}")))
            .unwrap()
    );
    assert_eq!(f.api.view(&other).unwrap().model.unwrap(), "n");
    let view = f.api.view(&SUMMARY).unwrap();
    assert!(view.chosen && view.model.unwrap() == "m");
    f.api.choose(&SUMMARY, false).unwrap();
    assert!(!f.api.forget().unwrap(), "the other one still uses it");
}

#[test]
fn an_answer_counts_only_whole_and_as_json() {
    let f = Fixture::new();
    let server = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&server, None, "m");
    let after = |answer: Answer| {
        let server = Server::chat(&["m"], move |_| answer.clone());
        let mut saved = lock(&f.api.state);
        saved.saved.as_mut().unwrap().address = server.root;
        drop(saved);
        ask(&mut f.session(&Cancel::default(), MINUTE))
    };
    let choice = |finish: &str, message: Value| {
        let choice = json!({"finish_reason":finish, "message":message});
        Some((200, "", json!({"choices":[choice]}).to_string()))
    };
    let value = json!({"a":{"b":1}});
    for text in [
        "{\"a\":{\"b\":1}}",
        "Sure! {\"a\":{\"b\":1}} Is that what you {wanted}?",
        "```json\n{\"a\": {\"b\": 1}}\n```",
        "<think>maybe {\"a\":{\"b\":2,\"c\":3}}</think>{\"a\":{\"b\":1}}",
        "The format {\"x\":1} gives {\"a\":{\"b\":1}}",
    ] {
        assert_eq!(after(said(text)), Ok(value.clone()), "{text}");
    }
    // A limit fails the job even where the JSON happens to be whole.
    let cut = json!({"content":"{\"a\":1}"});
    assert_eq!(after(choice("length", cut)), Err(Error::OutputLimit));
    for message in [
        json!({"content":null, "refusal":"I can't help with that."}),
        json!({"content":null}),
        json!({"content":" "}),
        json!({"content":"{\"a\":"}),
        json!({"content":"죄송합니다."}),
    ] {
        assert_eq!(after(choice("stop", message)), Err(Error::Rejected));
    }
    let filtered = choice("content_filter", json!({"content":"{}"}));
    assert_eq!(after(filtered), Err(Error::Rejected));
    let behind = json!({"choices":null, "error":{"code":402, "message":"credits"}}).to_string();
    assert_eq!(after(Some((200, "", behind))), Err(Error::Unpaid));
    assert_eq!(after(Some((200, "", "[]".into()))), Err(Error::Protocol));
}

#[test]
fn a_busy_service_is_asked_again_and_a_refusal_is_final() {
    let f = Fixture::new();
    let server = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&server, None, "m");
    let run = |fails: usize, answer: Answer| {
        let count = Mutex::new(0);
        let server = Server::chat(&["m"], move |_| {
            let mut count = lock(&count);
            *count += 1;
            if *count > fails {
                said(GOOD)
            } else {
                answer.clone()
            }
        });
        lock(&f.api.state).saved.as_mut().unwrap().address = server.root.clone();
        let mut session = f.session(&Cancel::default(), MINUTE);
        let result = ask(&mut session).map(|_| ());
        assert_eq!(session.requests() as usize, server.chats().len());
        (result, server.chats().len())
    };
    assert_eq!(run(2, refuses(429, "slow down")), (Ok(()), 3));
    assert_eq!(run(1, refuses(503, "loading")), (Ok(()), 2));
    // Some gateways put it into a successful reply.
    let inside = json!({"error":{"code":429, "message":"slow down"}}).to_string();
    assert_eq!(run(1, Some((200, "", inside))), (Ok(()), 2));
    let soon = Some((429, "Retry-After: 0\r\n", String::new()));
    assert_eq!(run(1, soon), (Ok(()), 2));
    assert_eq!(run(99, refuses(500, "down")), (Err(Error::Backend), 6));
    // Tomorrow is too long to hold the lane.
    let later = Some((429, "Retry-After: 86400\r\n", String::new()));
    assert_eq!(run(99, later), (Err(Error::Busy), 1));
    assert_eq!(run(99, refuses(401, "no")), (Err(Error::KeyRefused), 1));
    assert_eq!(run(99, refuses(402, "no")), (Err(Error::Unpaid), 1));
    assert_eq!(run(99, refuses(400, "no")), (Err(Error::InvalidInput), 1));
}

#[test]
fn a_silent_service_times_out_and_a_cancel_does_not_wait_for_it() {
    let f = Fixture::new();
    let server = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&server, None, "m");
    let silent = Server::chat(&["m"], |_| None);
    lock(&f.api.state).saved.as_mut().unwrap().address = silent.root.clone();
    let mut session = f.session(&Cancel::default(), Duration::from_millis(300));
    assert_eq!(ask(&mut session), Err(Error::Timeout));
    assert_eq!(session.requests(), 1);
    // Nor for its `Retry-After`, after which nothing is sent.
    let busy = Server::chat(&["m"], |_| {
        Some((429, "Retry-After: 50\r\n", String::new()))
    });
    lock(&f.api.state).saved.as_mut().unwrap().address = busy.root.clone();
    let quit = Cancel::default();
    let mut session = f.session(&quit.child(), MINUTE);
    thread::scope(|scope| {
        let run = scope.spawn(|| ask(&mut session));
        while busy.chats().is_empty() {
            thread::yield_now();
        }
        quit.cancel();
        assert_eq!(run.join().unwrap(), Err(Error::Cancelled));
    });
    assert_eq!(busy.chats().len(), 1);
    // The request that timed out may never have reached the first one.
    let silent = Server::chat(&["m"], |_| None);
    lock(&f.api.state).saved.as_mut().unwrap().address = silent.root.clone();
    let quit = Cancel::default();
    let mut session = f.session(&quit.child(), MINUTE);
    let start = Instant::now();
    thread::scope(|scope| {
        let run = scope.spawn(|| ask(&mut session));
        while silent.chats().is_empty() {
            thread::yield_now();
        }
        quit.cancel();
        assert_eq!(run.join().unwrap(), Err(Error::Cancelled));
        // A request that ignores the cancel ends at its own limit.
        assert!(start.elapsed() < MINUTE);
    });
}
