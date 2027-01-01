//! Checks and runs against a local server that stands in for services with different habits.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

use fermata_core::translation::{self, Request, Writer};
use serde_json::json;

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

const GOOD: &str = "좋습니다.";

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
        self.api.check(address, key, model)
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
        let mut session = self.api.open(cancel).unwrap();
        session.hurry(timeout);
        session
    }
}

fn ask(session: &mut Session) -> Result<translation::Answer, Error> {
    session.write(&Request {
        prompt: "질문".into(),
        output_tokens: 16,
        temperature: 0.0,
        top_k: 1,
        top_p: 1.0,
        min_p: 0.0,
        seed: 0,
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
        ask(&mut f.session(&Cancel::default(), MINUTE)).unwrap();
        let mut fields = server.chats().into_iter().rev().take(2).map(|body| {
            assert_eq!(body["model"], "m");
            let mut fields: Vec<_> = body.as_object().unwrap().keys().cloned().collect();
            fields.retain(|name| name != "model" && name != "messages");
            fields.sort();
            fields
        });
        let (run, checked) = (fields.next().unwrap(), fields.next().unwrap());
        assert_eq!(run, checked, "translation sends what the check did");
        run
    }

    // llama-server takes everything a local run sends.
    let all = ["max_tokens", "seed", "temperature", "top_k", "top_p"];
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
        said(GOOD)
    };
    assert_eq!(kept(picky), ["max_completion_tokens"]);

    // A service that never says what it dislikes.
    let mute = |body: &Value| {
        let known = ["model", "messages", "max_tokens", "temperature", "top_p"];
        let strange = |name: &String| !known.contains(&name.as_str());
        if body.as_object().unwrap().keys().any(strange) {
            return Some((422, "", String::new()));
        }
        said(GOOD)
    };
    assert_eq!(kept(mute), ["max_tokens", "temperature", "top_p"]);

    // One that refuses the old limit without naming the new one keeps everything else.
    let strict = |body: &Value| match body.get("max_tokens") {
        Some(_) => refuses(400, "Unknown parameter: 'max_tokens'"),
        None => said(GOOD),
    };
    let fields = kept(strict);
    assert_eq!((fields.len(), &*fields[0]), (5, "max_completion_tokens"));
}

#[test]
fn a_small_window_shrinks_the_room_for_the_answer() {
    let f = Fixture::new();
    let server = Server::chat(&[], |body| {
        if body["max_tokens"].as_u64().unwrap() > 4096 {
            return refuses(400, "max_tokens is too large: 8192");
        }
        said(GOOD)
    });
    f.connect(&server, None, "m");
    ask(&mut f.session(&Cancel::default(), MINUTE)).unwrap();
    assert_eq!(server.chats().pop().unwrap()["max_tokens"], 2048);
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
        (|| said(" "), P::Unusable),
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
    assert_eq!(f.api.view().unwrap().model.unwrap(), "only");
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
    for secret in [KEY, "private-model", "127.0.0.1", "좋습니다", "こんにちは"] {
        assert!(!log.contains(secret), "{secret}");
    }
    assert!(!f.file().contains(KEY));
    // The next launch reads it back.
    let again = Api::load(f.folder.path().join("api"));
    let view = again.view().unwrap();
    assert!(view.keyed && view.chosen);
    assert!(again.open(&Cancel::default()).is_ok());
    // A file from another Windows user holds a key that this one cannot open.
    let mut foreign: Value = serde_json::from_str(&f.file()).unwrap();
    foreign["key"] = json!(STANDARD.encode("someone else's"));
    fs::write(&again.path, foreign.to_string()).unwrap();
    let foreign = Api::load(f.folder.path().join("api"));
    let refused = foreign.open(&Cancel::default()).err();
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
    assert!(f.api.view().unwrap().keyed);
    f.connect(&other, None, "m");
    assert!((other.seen().iter()).all(|seen| !seen.headers.contains("authorization")));
    assert!(!f.api.view().unwrap().keyed);
}

#[test]
fn a_later_choice_outlives_an_earlier_check() {
    let f = Fixture::new();
    let server = Server::chat(&["m"], |_| said(GOOD));
    assert!(!f.api.choose(true).unwrap(), "nothing is saved yet");
    f.connect(&server, None, "m");
    let late = f.check(&server.root, None, "m2").result.ok().unwrap();
    // The person went back to a local model during the check.
    assert!(!f.api.forget().unwrap(), "it is in use");
    assert!(f.api.choose(false).unwrap());
    assert!(!f.api.keep(late).unwrap());
    let view = f.api.view().unwrap();
    assert!(!view.chosen && view.model.unwrap() == "m");
    assert!(f.api.forget().unwrap());
    assert!(f.api.view().is_none() && f.file().is_empty());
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
        assert!(f.api.view().is_none());
    }
}

#[test]
fn a_saved_connection_without_a_translation_model_is_not_in_use() {
    let f = Fixture::new();
    let server = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&server, None, "m");
    // An earlier build could save a model for something else, with more settings.
    let mut saved: Value = serde_json::from_str(&f.file()).unwrap();
    let mut other = saved["models"]["translation"].take();
    other["dialect"]["format"] = json!("full");
    saved["models"] = json!({ "other": other });
    let load = |saved: &Value| {
        fs::write(&f.api.path, saved.to_string()).unwrap();
        Api::load(f.folder.path().join("api"))
    };
    let api = load(&saved);
    let view = api.view().unwrap();
    assert!(!view.chosen && view.model.is_none());
    assert!(!api.choose(true).unwrap(), "not checked yet");
    assert_eq!(api.open(&Cancel::default()).err(), Some(Error::Unavailable));
    // Settings that are gone keep no model from its work.
    saved["models"] = json!({ "translation": saved["models"]["other"] });
    assert!(load(&saved).chosen());
    saved["models"] = json!({});
    assert!(load(&saved).forget().unwrap());
    assert!(f.file().is_empty());
}

#[test]
fn an_answer_counts_only_when_the_service_gave_one() {
    let f = Fixture::new();
    let server = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&server, None, "m");
    let after = |answer: Answer| {
        let server = Server::chat(&["m"], move |_| answer.clone());
        lock(&f.api.state).saved.as_mut().unwrap().address = server.root;
        ask(&mut f.session(&Cancel::default(), MINUTE))
    };
    let choice = |finish: &str, message: Value| {
        let choice = json!({"finish_reason":finish, "message":message});
        Some((200, "", json!({"choices":[choice]}).to_string()))
    };
    let answer = |cut| translation::Answer {
        text: GOOD.into(),
        cut,
    };
    assert_eq!(after(said(GOOD)), Ok(answer(false)));
    let whole = json!({ "content": GOOD });
    assert_eq!(after(choice("length", whole.clone())), Ok(answer(true)));
    for message in [
        json!({"content":null, "refusal":"I can't help with that."}),
        json!({"content":null}),
        json!({"content":" "}),
    ] {
        let none = Ok(translation::Answer::unanswered());
        assert_eq!(after(choice("stop", message)), none);
    }
    let none = Ok(translation::Answer::unanswered());
    assert_eq!(after(choice("content_filter", whole)), none);
    let behind = json!({"choices":null, "error":{"code":402, "message":"credits"}}).to_string();
    assert_eq!(after(Some((200, "", behind))), Err(Error::Unpaid));
    assert_eq!(after(Some((200, "", "[]".into()))), Err(Error::Protocol));
}

#[test]
fn a_refusal_is_told_at_once_with_the_pause_that_it_asks_for() {
    let f = Fixture::new();
    let server = Server::chat(&["m"], |_| said(GOOD));
    f.connect(&server, None, "m");
    let run = |answer: Answer| {
        let server = Server::chat(&["m"], move |_| answer.clone());
        lock(&f.api.state).saved.as_mut().unwrap().address = server.root.clone();
        let mut session = f.session(&Cancel::default(), MINUTE);
        let error = ask(&mut session).unwrap_err();
        assert_eq!(server.chats().len(), 1);
        (error, session.retry_after)
    };
    assert_eq!(run(refuses(429, "slow down")), (Error::Busy, None));
    assert_eq!(run(refuses(503, "loading")), (Error::Busy, None));
    // Some gateways put it into a successful reply.
    let inside = json!({"error":{"code":429, "message":"slow down"}}).to_string();
    assert_eq!(run(Some((200, "", inside))), (Error::Busy, None));
    let later = Some((429, "Retry-After: 86400\r\n", String::new()));
    let day = Duration::from_secs(86400);
    assert_eq!(run(later), (Error::Busy, Some(day)));
    assert_eq!(run(refuses(500, "down")), (Error::Backend, None));
    assert_eq!(run(refuses(401, "no")), (Error::KeyRefused, None));
    assert_eq!(run(refuses(402, "no")), (Error::Unpaid, None));
    assert_eq!(run(refuses(400, "no")), (Error::InvalidInput, None));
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
