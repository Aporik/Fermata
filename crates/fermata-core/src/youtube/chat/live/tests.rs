use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};

use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::archive::{
    Archive, Attachment, AttachmentKind, Channel, ChatMode, ChatSource, ChatView, Item, SourceId,
};
use crate::index::Workspace;
use crate::youtube::account::{Jar, Session};

const START: &str = "2026-12-17T00:00:00Z";

fn start() -> Timestamp {
    START.parse().unwrap()
}

/// A text message sent `at` seconds into the broadcast.
fn message(id: &str, at: f64) -> Value {
    #[expect(clippy::cast_possible_truncation, reason = "test times")]
    let usec = start().as_microsecond() + (at * 1e6) as i64;
    json!({ "addChatItemAction": {
        "item": { "liveChatTextMessageRenderer": {
            "id": id,
            "message": { "runs": [{ "text": "hello" }] },
            "timestampUsec": usec.to_string(),
        }},
        "clientId": "client",
    }})
}

fn deletion(id: &str) -> Value {
    json!({ "markChatItemAsDeletedAction": {
        "deletedStateMessage": { "runs": [{ "text": "[message deleted]" }] },
        "targetItemId": id,
    }})
}

fn menu(full_selected: bool) -> Value {
    json!({ "liveChatHeaderRenderer": { "viewSelector": { "sortFilterSubMenuRenderer": {
        "subMenuItems": [
            { "title": "Top chat", "selected": !full_selected,
              "continuation": { "reloadContinuationData": { "continuation": "top" } } },
            { "title": "Live chat", "selected": full_selected,
              "continuation": { "reloadContinuationData": { "continuation": "full" } } },
        ],
    }}}})
}

/// The popout chat page, which shows Top chat. Its own message must never be stored.
fn popout() -> String {
    let data = json!({ "contents": { "liveChatRenderer": {
        "header": menu(false),
        "actions": [message("top-only", 1.0)],
        "continuations": [{ "invalidationContinuationData": {
            "continuation": "top-next", "timeoutMs": 10000,
        }}],
    }}});
    format!("<html><script>window[\"ytInitialData\"] = {data};</script></html>")
}

/// The popout page of a stream without chat, as after it turns private.
fn popout_without_chat() -> String {
    let data = json!({ "contents": { "messageRenderer": {
        "text": { "runs": [{ "text": "Chat is disabled for this live stream." }] },
    }}});
    format!("<html><script>var ytInitialData = {data};</script></html>")
}

fn response(next: &str, actions: &[Value]) -> String {
    json!({ "continuationContents": { "liveChatContinuation": {
        "continuations": [{ "invalidationContinuationData": {
            "continuation": next, "timeoutMs": 10000,
        }}],
        "actions": actions,
    }}})
    .to_string()
}

/// The first response of the full view, whose menu selects it.
fn opened(next: &str, actions: &[Value]) -> String {
    let mut body: Value = serde_json::from_str(&response(next, actions)).unwrap();
    body["continuationContents"]["liveChatContinuation"]["header"] = menu(true);
    body.to_string()
}

#[derive(Clone)]
enum Answer {
    Body(String),
    Status(u16),
    Down,
}

#[derive(Clone)]
struct Step {
    key: &'static str,
    answer: Answer,
    /// Seconds that pass before the answer.
    advance: i64,
    then: Option<Command>,
    /// The account's sessions after the answer, the current one last.
    sessions: Option<Vec<u64>>,
}

fn step(key: &'static str, answer: Answer, advance: i64) -> Step {
    Step {
        key,
        answer,
        advance,
        then: None,
        sessions: None,
    }
}

impl Step {
    fn then(mut self, command: Command) -> Self {
        self.then = Some(command);
        self
    }

    fn sessions(mut self, sessions: &[u64]) -> Self {
        self.sessions = Some(sessions.to_vec());
        self
    }
}

/// Opens the full view with `actions`, `advance` seconds later.
fn open(actions: &[Value], advance: i64) -> [Step; 2] {
    [
        step("popout", Answer::Body(popout()), advance),
        step("full", Answer::Body(opened("n1", actions)), 0),
    ]
}

/// Answers each request with the next step, which names the request's token, and moves the clock.
struct Script {
    steps: Mutex<VecDeque<Step>>,
    clock: Arc<AtomicI64>,
    control: Arc<Control>,
    sessions: Arc<Mutex<Vec<u64>>>,
    sent: Mutex<Vec<String>>,
}

impl Transport for Script {
    fn send(&self, request: &Request) -> Result<String, TransportError> {
        let key = match request {
            Request::LivePopout { video } => {
                assert_eq!(video, "live-video");
                "popout".to_owned()
            }
            Request::Live { continuation } => continuation.clone(),
            request => panic!("a live collection sent {request:?}"),
        };
        lock(&self.sent).push(key.clone());
        let step = lock(&self.steps)
            .pop_front()
            .unwrap_or_else(|| panic!("no step for {key}"));
        assert_eq!(step.key, key);
        self.clock
            .fetch_add(step.advance * 1_000_000, Ordering::SeqCst);
        if let Some(command) = step.then {
            self.control.set(command);
        }
        if let Some(sessions) = step.sessions {
            *lock(&self.sessions) = sessions;
        }
        match step.answer {
            Answer::Body(body) => Ok(body),
            Answer::Status(status) => Err(TransportError::Status(status)),
            Answer::Down => Err(TransportError::Network("connection reset".into())),
        }
    }

    fn signed_in(&self) -> bool {
        false
    }
}

/// Lends one script to every signed-in session.
struct Signed(Arc<Script>);

impl Transport for Signed {
    fn send(&self, request: &Request) -> Result<String, TransportError> {
        self.0.send(request)
    }

    fn signed_in(&self) -> bool {
        true
    }
}

/// An account whose session is the last of `sessions`. An expired one gives way to the one
/// before it.
struct FakeAccount {
    sessions: Arc<Mutex<Vec<u64>>>,
    expired: Mutex<Vec<u64>>,
    backoff: Mutex<Backoff>,
}

impl FakeAccount {
    fn with(sessions: &[u64]) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(sessions.iter().rev().copied().collect())),
            expired: Mutex::default(),
            backoff: Mutex::default(),
        }
    }
}

impl Account for FakeAccount {
    fn session(&self) -> Option<Session> {
        let id = *lock(&self.sessions).last()?;
        let jar = ".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tsession\n\
                   .youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret\n";
        Some(Session {
            id,
            jar: Jar::parse(jar.as_bytes()).unwrap(),
            data_sync_id: None,
            page_id: None,
        })
    }

    fn expired(&self, id: u64) -> bool {
        lock(&self.expired).push(id);
        let mut sessions = lock(&self.sessions);
        if sessions.last() == Some(&id) {
            sessions.pop();
        }
        !sessions.is_empty()
    }

    fn backoff(&self) -> &Mutex<Backoff> {
        &self.backoff
    }
}

#[derive(Default)]
struct Memory {
    bytes: Vec<u8>,
    gaps: Vec<Gap>,
    listed: bool,
    /// Writes that fail before the rest succeed.
    failing: u32,
    /// Each write that succeeded: the gaps saved, or the message IDs appended.
    log: Vec<String>,
}

impl Memory {
    fn fails(&mut self) -> Result<(), String> {
        if self.failing == 0 {
            return Ok(());
        }
        self.failing -= 1;
        Err("disk full".to_owned())
    }
}

impl Sink for Memory {
    fn existing(&mut self) -> Result<(Vec<u8>, Vec<Gap>), String> {
        Ok((self.bytes.clone(), self.gaps.clone()))
    }

    fn append(&mut self, lines: &[u8], gaps: &[Gap], _: Timestamp) -> Result<(), String> {
        self.fails()?;
        self.bytes.extend_from_slice(lines);
        self.log.push(format!("append {}", ids(lines).join(" ")));
        if !self.listed {
            self.listed = true;
            self.gaps = gaps.to_vec();
        }
        Ok(())
    }

    fn save(&mut self, gaps: &[Gap], _: Timestamp) -> Result<(), String> {
        self.fails()?;
        if self.listed {
            self.gaps = gaps.to_vec();
            self.log.push(format!("save {gaps:?}"));
        }
        Ok(())
    }
}

struct Ran {
    report: Report,
    polled: Vec<Polled>,
    anonymous: Vec<String>,
    signed: Vec<String>,
    /// The sessions that signed-in transports were made for.
    sessions: Vec<u64>,
}

/// Collects from the clock at 60 seconds into the broadcast until the steps stop it. Signed-in
/// requests take `signed`, and the rest `anonymous`.
fn collect_with(
    anonymous: Vec<Step>,
    signed: Vec<Step>,
    target_signed_in: bool,
    account: &FakeAccount,
    sink: &mut dyn Sink,
) -> Ran {
    let control = Arc::new(Control::default());
    let clock = Arc::new(AtomicI64::new(start().as_microsecond() + 60_000_000));
    let script = |steps: Vec<Step>| {
        Arc::new(Script {
            steps: Mutex::new(steps.into()),
            clock: Arc::clone(&clock),
            control: Arc::clone(&control),
            sessions: Arc::clone(&account.sessions),
            sent: Mutex::default(),
        })
    };
    let (anonymous, signed) = (script(anonymous), script(signed));
    let sessions = Arc::new(Mutex::new(Vec::new()));
    let signed_chat: SignedChat = {
        let (signed, sessions) = (Arc::clone(&signed), Arc::clone(&sessions));
        Box::new(move |session| {
            lock(&sessions).push(session.id);
            Box::new(Signed(Arc::clone(&signed)))
        })
    };
    let config = Config {
        shortest: Duration::ZERO,
        longest: Duration::ZERO,
        usual: Duration::ZERO,
        retries: [Duration::ZERO; 4],
        no_chat: Duration::ZERO,
        clock: {
            let clock = Arc::clone(&clock);
            Arc::new(move || Timestamp::from_microsecond(clock.load(Ordering::SeqCst)).unwrap())
        },
    };
    let target = Target {
        item: Item::new("Live", None).id(),
        video: "live-video".to_owned(),
        start: start(),
        signed_in: target_signed_in,
    };
    let mut polled = Vec::new();
    let report = collect(
        &target,
        sink,
        account,
        &*anonymous,
        &signed_chat,
        &config,
        &control,
        &mut |poll| polled.push(poll.clone()),
    );
    assert!(lock(&anonymous.steps).is_empty(), "steps left over");
    assert!(lock(&signed.steps).is_empty(), "signed-in steps left over");
    let anonymous = lock(&anonymous.sent).clone();
    let signed = lock(&signed.sent).clone();
    let sessions = lock(&sessions).clone();
    Ran {
        report,
        polled,
        anonymous,
        signed,
        sessions,
    }
}

fn collect_anonymously(steps: Vec<Step>, sink: &mut dyn Sink) -> Ran {
    collect_with(steps, Vec::new(), false, &FakeAccount::with(&[]), sink)
}

/// Each line's message ID, or its whole action when it adds none, and its offset.
fn lines(bytes: &[u8]) -> Vec<(String, i64)> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let line: Value = serde_json::from_str(line).unwrap();
            assert_eq!(line["isLive"], true);
            let actions = inner_actions(&line);
            assert_eq!(actions.len(), 1);
            let id = merge::message_id(&actions[0])
                .map_or_else(|| actions[0].to_string(), str::to_owned);
            (id, offset_ms(&line).unwrap())
        })
        .collect()
}

fn ids(bytes: &[u8]) -> Vec<String> {
    lines(bytes).into_iter().map(|(id, _)| id).collect()
}

fn gap(from: f64, to: f64) -> Gap {
    Gap { from, to }
}

#[test]
fn writes_the_full_view_in_the_replay_format_on_the_broadcast_clock() {
    let mut sink = Memory::default();
    let ran = collect_anonymously(
        [
            open(&[message("a", 50.0), message("b", 60.0)], 0).into(),
            vec![
                step("n1", Answer::Body(response("n2", &[])), 10),
                step(
                    "n2",
                    Answer::Body(response("n3", &[message("c", 75.0), deletion("a")])),
                    10,
                )
                .then(Command::Stop),
            ],
        ]
        .concat(),
        &mut sink,
    );
    assert_eq!(ran.report.ended, Ended::Stopped);
    assert_eq!((ran.report.actions, ran.report.messages), (4, 3));
    assert!(ran.report.gaps.is_empty());
    // Top chat from the popout page is never stored, and an action without a time takes the
    // time it arrived. Message b arrived at once, so this computer's clock agrees with YouTube's.
    assert_eq!(
        lines(&sink.bytes),
        [
            ("a".to_owned(), 50_000),
            ("b".to_owned(), 60_000),
            ("c".to_owned(), 75_000),
            (deletion("a").to_string(), 80_000),
        ]
    );
    let outcomes: Vec<_> = ran.polled.iter().map(|poll| poll.outcome).collect();
    assert_eq!(
        outcomes,
        [
            PollOutcome::Ok,
            PollOutcome::Ok,
            PollOutcome::Empty,
            PollOutcome::Ok
        ]
    );
    let event = ran.polled[1].event(
        Channel::new("Creator", Vec::new()).id(),
        "UC-channel".to_owned(),
        Mode::Tray,
    );
    let Event::Poll(poll) = event else {
        panic!("{event:?}")
    };
    assert_eq!(poll.source, Source::LiveChat);
    assert_eq!(poll.item, Some(ran.polled[1].item));
    assert_eq!((poll.status, poll.listed, poll.requests), (Some(200), 2, 1));
}

#[test]
fn an_outage_is_a_gap_from_the_last_success_to_where_a_fresh_view_resumes() {
    let mut sink = Memory::default();
    let ran = collect_anonymously(
        [
            open(&[message("a", 50.0)], 0).into(),
            vec![
                step(
                    "n1",
                    Answer::Body(response("n2", &[message("b", 70.0)])),
                    10,
                ),
                step("n2", Answer::Down, 10),
                step("n2", Answer::Status(503), 100),
                // The token still answers, but with nothing, so a fresh view decides.
                step("n2", Answer::Body(response("n3", &[])), 120),
                step("popout", Answer::Body(popout()), 0),
                step(
                    "full",
                    Answer::Body(opened("n4", &[message("c", 250.0), message("d", 290.0)])),
                    0,
                )
                .then(Command::Stop),
            ],
        ]
        .concat(),
        &mut sink,
    );
    assert_eq!(ran.report.gaps, [gap(70.0, 250.0)]);
    assert_eq!(sink.gaps, ran.report.gaps);
    assert_eq!(ids(&sink.bytes), ["a", "b", "c", "d"]);
    let outcomes: Vec<_> = ran.polled.iter().map(|poll| poll.outcome).collect();
    assert_eq!(
        outcomes[3..6],
        [
            PollOutcome::Network,
            PollOutcome::Network,
            PollOutcome::Empty
        ]
    );
    assert_eq!(ran.polled[4].status, Some(503));
}

#[test]
fn a_message_served_again_after_a_reconnect_is_written_once_and_leaves_no_gap() {
    let mut sink = Memory::default();
    let ran = collect_anonymously(
        [
            open(&[message("a", 50.0)], 0).into(),
            vec![
                step("n1", Answer::Down, 10),
                step(
                    "n1",
                    Answer::Body(response("n2", &[message("b", 68.0)])),
                    10,
                ),
                // The fresh view still serves messages from before the outage.
                step("popout", Answer::Body(popout()), 0),
                step(
                    "full",
                    Answer::Body(opened(
                        "n3",
                        &[message("x", 20.0), message("a", 50.0), message("b", 68.0)],
                    )),
                    0,
                ),
                step(
                    "n3",
                    Answer::Body(response("n4", &[message("c", 90.0)])),
                    10,
                )
                .then(Command::Stop),
            ],
        ]
        .concat(),
        &mut sink,
    );
    assert!(ran.report.gaps.is_empty(), "{:?}", ran.report.gaps);
    assert_eq!(ids(&sink.bytes), ["a", "b", "x", "c"]);
}

#[test]
fn a_stream_that_ends_private_keeps_what_arrived_and_the_gap_to_its_end() {
    let mut sink = Memory::default();
    let ran = collect_anonymously(
        [
            open(&[message("a", 50.0)], 0).into(),
            vec![
                step(
                    "n1",
                    Answer::Body(response("n2", &[message("b", 70.0)])),
                    10,
                ),
                // The recorder's probe sees the video turn private and finishes the collection.
                step("n2", Answer::Status(403), 10).then(Command::Finish),
                step("popout", Answer::Body(popout_without_chat()), 5),
            ],
        ]
        .concat(),
        &mut sink,
    );
    assert_eq!(ran.report.ended, Ended::Finished);
    assert_eq!(ids(&sink.bytes), ["a", "b"]);
    assert_eq!(ran.report.gaps, [gap(70.0, 85.0)]);
    assert_eq!(sink.gaps, ran.report.gaps);
    assert_eq!(ran.polled.last().unwrap().outcome, PollOutcome::Absent);
}

#[test]
fn three_looks_without_chat_end_the_collection() {
    let mut sink = Memory::default();
    let ran = collect_anonymously(
        (0..3)
            .map(|_| step("popout", Answer::Body(popout_without_chat()), 30))
            .collect(),
        &mut sink,
    );
    assert_eq!(ran.report.ended, Ended::NoChat);
    assert!(sink.bytes.is_empty() && !sink.listed);
}

#[test]
fn a_limit_backs_the_context_off_and_marks_the_gap() {
    let mut sink = Memory::default();
    let ran = collect_anonymously(
        [
            open(&[message("a", 60.0)], 0).into(),
            vec![step("n1", Answer::Status(429), 10).then(Command::Stop)],
        ]
        .concat(),
        &mut sink,
    );
    let limited = ran.polled.last().unwrap();
    assert_eq!(limited.outcome, PollOutcome::Throttled);
    assert_eq!(
        limited.backoff_until,
        Some(start() + jiff::SignedDuration::from_secs(70 + 15 * 60))
    );
    assert_eq!(ran.report.gaps, [gap(60.0, 70.0)]);
}

#[test]
fn members_only_chat_goes_out_signed_in_and_renews_an_expired_session_once() {
    let account = FakeAccount::with(&[1, 2]);
    let mut sink = Memory::default();
    let ran = collect_with(
        Vec::new(),
        [
            open(&[message("a", 50.0)], 0).into(),
            vec![step("n1", Answer::Status(401), 10)],
            open(&[message("a", 50.0), message("b", 72.0)], 5).into(),
            vec![step("n1", Answer::Body(response("n2", &[])), 10).then(Command::Stop)],
        ]
        .concat(),
        true,
        &account,
        &mut sink,
    );
    assert!(ran.anonymous.is_empty());
    assert_eq!(ran.signed, ["popout", "full", "n1", "popout", "full", "n1"]);
    assert_eq!(*lock(&account.expired), [1]);
    assert_eq!(ran.sessions, [1, 2]);
    assert_eq!(ids(&sink.bytes), ["a", "b"]);
    assert_eq!(ran.report.ended, Ended::Stopped);

    // A second expiry in a row signs the collection out.
    let account = FakeAccount::with(&[1, 2, 3]);
    let ran = collect_with(
        Vec::new(),
        [
            open(&[], 0).into(),
            vec![step("n1", Answer::Status(401), 10)],
            vec![step("popout", Answer::Status(401), 0)],
        ]
        .concat(),
        true,
        &account,
        &mut Memory::default(),
    );
    assert_eq!(ran.report.ended, Ended::SignedOut);

    // Without a session, nothing is sent.
    let ran = collect_with(
        Vec::new(),
        Vec::new(),
        true,
        &FakeAccount::with(&[]),
        &mut Memory::default(),
    );
    assert_eq!(ran.report.ended, Ended::SignedOut);
    assert!(ran.signed.is_empty() && ran.polled.is_empty());
}

#[test]
fn a_signed_in_response_that_came_back_signed_out_is_an_expiry() {
    let mut page: Value = serde_json::from_str(&opened("n1", &[])).unwrap();
    page["responseContext"] = json!({ "mainAppWebResponseContext": { "loggedOut": true } });
    let account = FakeAccount::with(&[1]);
    let ran = collect_with(
        Vec::new(),
        vec![
            step("popout", Answer::Body(popout()), 0),
            step("full", Answer::Body(page.to_string()), 0),
        ],
        true,
        &account,
        &mut Memory::default(),
    );
    assert_eq!(ran.report.ended, Ended::SignedOut);
    assert_eq!(*lock(&account.expired), [1]);
}

struct Shared {
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
}

impl Store for Shared {
    fn archive(&self) -> &Mutex<Archive> {
        &self.archive
    }

    fn workspace(&self) -> &Mutex<Workspace> {
        &self.workspace
    }
}

struct Fixture {
    shared: Arc<Shared>,
    item: ItemId,
    _dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let item = Item::new("Live", Some(SourceId::youtube("live-video")));
        let _ = archive
            .create_item(channel.id(), &item, None, &[], &mut workspace)
            .unwrap();
        Self {
            shared: Arc::new(Shared {
                archive: Mutex::new(archive),
                workspace: Mutex::new(workspace),
            }),
            item: item.id(),
            _dir: dir,
        }
    }

    fn sink(&self) -> ArchiveSink {
        ArchiveSink::open(Arc::clone(&self.shared) as Arc<dyn Store>, self.item).unwrap()
    }

    fn folder(&self) -> PathBuf {
        lock(&self.shared.archive).item_folder(self.item).unwrap()
    }

    fn attachments(&self) -> Vec<Attachment> {
        lock(&self.shared.archive).catalog().items[&self.item]
            .record
            .attachments()
            .to_vec()
    }

    fn read(&self, file: &str) -> Vec<u8> {
        fs::read(self.folder().join(file)).unwrap()
    }

    /// Saves a full replay that adds these messages.
    fn add_replay(&self, ids: &[&str]) {
        let mut replay = Vec::new();
        for (at, id) in ids.iter().enumerate() {
            let line = json!({ "replayChatItemAction": {
                "actions": [message(id, 0.0)],
                "videoOffsetTimeMsec": (at * 1000).to_string(),
            }});
            serde_json::to_writer(&mut replay, &line).unwrap();
            replay.push(b'\n');
        }
        self.add_chat("live_chat.json", ChatMode::Replay, &replay);
    }

    /// Saves a full chat with these bytes.
    fn add_chat(&self, file: &str, mode: ChatMode, bytes: &[u8]) {
        let mut archive = lock(&self.shared.archive);
        let staged = archive
            .stage_attachment(Attachment {
                file: file.to_owned(),
                kind: AttachmentKind::LiveChat,
                chat: Some(ChatSource {
                    mode,
                    view: ChatView::Full,
                    at: start(),
                    gaps: Vec::new(),
                }),
            })
            .unwrap();
        fs::write(staged.path(), bytes).unwrap();
        let _ = archive
            .update_item(
                self.item,
                None,
                std::slice::from_ref(&staged),
                &mut lock(&self.shared.workspace),
                |_| {},
            )
            .unwrap();
    }

    fn reduce(&self) {
        self.try_reduce().unwrap();
    }

    fn try_reduce(&self) -> Result<(), ReduceError> {
        reduce(&self.shared.archive, &self.shared.workspace, self.item)
    }
}

/// What reducing leaves of the realtime chat `realtime` when a replay holds the messages
/// `replay`, or `None` when it removes the chat.
fn reduced(realtime: impl AsRef<[u8]>, replay: &[&str]) -> Option<Vec<u8>> {
    let fixture = Fixture::new();
    fixture.add_chat(
        "live_chat.realtime.json",
        ChatMode::Realtime,
        realtime.as_ref(),
    );
    fixture.add_replay(replay);
    fixture.reduce();
    let listed = (fixture.attachments().iter()).any(|chat| chat.file == "live_chat.realtime.json");
    let path = fixture.folder().join("live_chat.realtime.json");
    assert_eq!(path.exists(), listed);
    let staging = fixture._dir.path().join("archive").join("staging");
    assert_eq!(fs::read_dir(staging).map_or(0, Iterator::count), 0);
    listed.then(|| fs::read(path).unwrap())
}

/// A line of chat that wraps `actions`.
fn wrapped(actions: &[Value]) -> String {
    json!({ "replayChatItemAction": { "actions": actions } }).to_string()
}

/// Three runs on one item, as when the app restarts during a stream.
fn collect_three_runs(fixture: &Fixture) {
    collect_anonymously(
        [
            open(&[message("a", 50.0), message("b", 55.0)], 0).into(),
            vec![
                step(
                    "n1",
                    Answer::Body(response("n2", &[message("c", 65.0)])),
                    10,
                )
                .then(Command::Stop),
            ],
        ]
        .concat(),
        &mut fixture.sink(),
    );
    // The next run's fresh view still serves the last message, so nothing was missed.
    collect_anonymously(
        [
            open(&[message("c", 65.0), message("d", 300.0)], 0).into(),
            vec![step("n1", Answer::Body(response("n2", &[])), 0).then(Command::Stop)],
        ]
        .concat(),
        &mut fixture.sink(),
    );
    // This one starts after the oldest message a fresh view serves.
    collect_anonymously(
        [
            open(&[message("e", 900.0), message("f", 910.0)], 0).into(),
            vec![step("n1", Answer::Body(response("n2", &[deletion("f")])), 0).then(Command::Stop)],
        ]
        .concat(),
        &mut fixture.sink(),
    );
}

#[test]
fn a_restart_appends_to_the_listed_chat_and_records_the_gap_between_runs() {
    let fixture = Fixture::new();
    collect_three_runs(&fixture);
    let [attachment] = &fixture.attachments()[..] else {
        panic!("{:?}", fixture.attachments())
    };
    assert_eq!(attachment.file, "live_chat.realtime.json");
    let chat = attachment.chat.as_ref().unwrap();
    assert_eq!((chat.mode, chat.view), (ChatMode::Realtime, ChatView::Full));
    assert_eq!(chat.gaps, [gap(300.0, 900.0)]);
    let bytes = fixture.read("live_chat.realtime.json");
    assert_eq!(
        ids(&bytes),
        ["a", "b", "c", "d", "e", "f", &deletion("f").to_string()]
    );
}

#[test]
fn a_cut_line_from_a_killed_run_stays_apart_from_the_next_run() {
    let fixture = Fixture::new();
    collect_anonymously(
        [
            open(&[message("a", 50.0)], 0).into(),
            vec![step("n1", Answer::Body(response("n2", &[])), 0).then(Command::Stop)],
        ]
        .concat(),
        &mut fixture.sink(),
    );
    let path = fixture.folder().join("live_chat.realtime.json");
    let mut file = File::options().append(true).open(&path).unwrap();
    file.write_all(br#"{"replayChatItemAction":{"act"#).unwrap();
    drop(file);
    collect_anonymously(
        [
            open(&[message("b", 70.0)], 0).into(),
            vec![step("n1", Answer::Body(response("n2", &[])), 0).then(Command::Stop)],
        ]
        .concat(),
        &mut fixture.sink(),
    );
    let text = String::from_utf8(fs::read(&path).unwrap()).unwrap();
    let parsed: Vec<bool> = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).is_ok())
        .collect();
    assert_eq!(parsed, [true, false, true]);
}

#[test]
fn a_replay_missing_messages_keeps_only_what_it_lacks() {
    let fixture = Fixture::new();
    collect_three_runs(&fixture);
    // The replay lacks the message that was deleted during the stream.
    fixture.add_replay(&["a", "b", "c", "d", "e"]);
    fixture.reduce();
    let attachments = fixture.attachments();
    let files: Vec<_> = attachments.iter().map(|a| a.file.as_str()).collect();
    assert_eq!(files, ["live_chat.realtime.json", "live_chat.json"]);
    // The kept remainder still says where the collection had gaps.
    assert_eq!(
        attachments[0].chat.as_ref().unwrap().gaps,
        [gap(300.0, 900.0)]
    );
    assert_eq!(
        ids(&fixture.read("live_chat.realtime.json")),
        ["f", &deletion("f").to_string()]
    );
    // Reducing again changes nothing.
    fixture.reduce();
    assert_eq!(fixture.attachments(), attachments);
}

#[test]
fn a_replay_with_every_message_removes_the_realtime_chat() {
    let fixture = Fixture::new();
    collect_three_runs(&fixture);
    fixture.add_replay(&["f", "e", "d", "c", "b", "a", "extra"]);
    fixture.reduce();
    let files: Vec<_> = fixture
        .attachments()
        .into_iter()
        .map(|attachment| attachment.file)
        .collect();
    assert_eq!(files, ["live_chat.json"]);
    assert!(!fixture.folder().join("live_chat.realtime.json").exists());
}

#[test]
fn a_line_that_cannot_be_read_is_never_discarded() {
    let read = wrapped(&[message("a", 1.0)]);
    assert_eq!(
        reduced(format!("{read}\n{{\"cut\n"), &["a"]),
        Some(b"{\"cut\n".to_vec())
    );
    assert_eq!(reduced(format!("{read}\n"), &["a"]), None);
    // Neither has valid UTF-8 or a whole surrogate pair.
    let unread = [
        &b"{\"text\":\"\xff\"}\n"[..],
        &b"{\"text\":\"\\ud800\"}\n"[..],
        &b"\r\n"[..],
    ];
    for line in unread {
        let realtime = [read.as_bytes(), b"\n", line].concat();
        assert_eq!(reduced(realtime, &["a"]).as_deref(), Some(line));
    }
}

#[test]
fn a_reduced_chat_keeps_its_lines_as_they_were_written() {
    let held = wrapped(&[message("a", 1.0)]);
    let lacking = wrapped(&[message("b", 2.0)]);
    let deleted = wrapped(&[deletion("b")]);
    let mixed = wrapped(&[deletion("x"), message("a", 1.0), message("b", 2.0)]);
    let reduced =
        |realtime: String| reduced(realtime, &["a"]).map(|kept| String::from_utf8(kept).unwrap());
    // A chat with nothing to drop stays as it is, and so does the order and spacing of lines.
    for whole in [
        format!("{lacking}\n"),
        format!("{deleted}\n{mixed}\n{lacking}\r\n"),
        format!("  {lacking} \n{lacking}\n"),
    ] {
        assert_eq!(reduced(whole.clone()), Some(whole));
    }
    for (realtime, kept) in [
        // Dropped lines before, between, and after kept ones, one of which repeats.
        (
            format!("{held}\n{deleted}\n{held}\n{lacking}\n{lacking}\n{held}\n"),
            format!("{deleted}\n{lacking}\n{lacking}\n"),
        ),
        // A last line without a break gains one, and empty lines go.
        (lacking.clone(), format!("{lacking}\n")),
        (format!("{held}\n{lacking}"), format!("{lacking}\n")),
        (format!("{lacking}\n{held}"), format!("{lacking}\n")),
        (format!("{lacking}\n\n"), format!("{lacking}\n")),
        (
            format!("\n{lacking}\n\n{deleted}"),
            format!("{lacking}\n{deleted}\n"),
        ),
        // Only an action on a message that this chat adds and the replay lacks stays.
        (
            format!(
                "{lacking}\n{}\n{}\n{}\n",
                wrapped(&[deletion("a")]),
                wrapped(&[deletion("elsewhere")]),
                wrapped(&[]),
            ),
            format!("{lacking}\n"),
        ),
    ] {
        assert_eq!(reduced(realtime), Some(kept));
    }
    for nothing in [
        String::new(),
        "\n\n".to_owned(),
        format!("\n{held}\n\n{}", wrapped(&[deletion("elsewhere")])),
        "{}\n[]\n1\n".to_owned(),
    ] {
        assert_eq!(reduced(nothing), None);
    }
}

#[test]
fn copying_what_a_replay_lacks_stops_once_the_chat_reads_differently() {
    let dir = tempfile::tempdir().unwrap();
    let (path, copy) = (dir.path().join("chat.json"), dir.path().join("copy.json"));
    let first = wrapped(&[message("a", 1.0)]) + "\n";
    let second = wrapped(&[message("message", 2.0)]) + "\n";
    let whole = first.clone() + &second;
    fs::write(&path, &whole).unwrap();
    let scan = merge::Scan::read(&path).unwrap();
    assert!(scan.copy_kept(&path, &copy).unwrap());
    assert_eq!(fs::read_to_string(&copy).unwrap(), whole);
    // Cut short, cut at a line, or of the same size with other lines.
    for changed in [&whole[..whole.len() - 1], &first, &(second + &first)] {
        fs::write(&path, changed).unwrap();
        assert!(!scan.copy_kept(&path, &copy).unwrap());
    }
}

#[test]
fn a_chat_that_cannot_be_opened_stays_after_the_chats_before_it_are_reduced() {
    let fixture = Fixture::new();
    let held = wrapped(&[message("a", 1.0)]) + "\n";
    for file in ["first.json", "second.json", "third.json"] {
        fixture.add_chat(file, ChatMode::Realtime, held.as_bytes());
    }
    fixture.add_replay(&["a"]);
    let files = || -> Vec<_> {
        let chats = fixture.attachments().into_iter();
        chats.map(|chat| chat.file).collect()
    };
    let missing = |file: &str| match fixture.try_reduce() {
        Err(ReduceError::Io { path, source }) => {
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
            assert_eq!(path, fixture.folder().join(file));
        }
        result => panic!("{result:?}"),
    };
    // A replay that cannot be read leaves every realtime chat.
    let replay = fs::read(fixture.folder().join("live_chat.json")).unwrap();
    fs::remove_file(fixture.folder().join("live_chat.json")).unwrap();
    fs::remove_file(fixture.folder().join("second.json")).unwrap();
    missing("live_chat.json");
    assert_eq!(files().len(), 4);

    fs::write(fixture.folder().join("live_chat.json"), replay).unwrap();
    missing("second.json");
    assert_eq!(files(), ["second.json", "third.json", "live_chat.json"]);
    assert_eq!(fixture.read("third.json"), held.as_bytes());
}

#[test]
fn reducing_without_a_full_replay_keeps_the_realtime_chat() {
    let fixture = Fixture::new();
    collect_three_runs(&fixture);
    let before = fixture.attachments();
    fixture.reduce();
    assert_eq!(fixture.attachments(), before);
}

/// Starts a collector thread that opens the chat, then waits the 10 seconds that the response
/// asks for. Returns once both requests went out.
fn waiting_collector() -> Collector {
    let (polled, sent) = std::sync::mpsc::channel();
    let script = Script {
        steps: Mutex::new(open(&[message("a", 50.0)], 0).into()),
        clock: Arc::default(),
        control: Arc::default(),
        sessions: Arc::default(),
        sent: Mutex::default(),
    };
    let account: Arc<dyn Account + Send> = Arc::new(FakeAccount::with(&[]));
    let collector = Collector::spawn(
        Target {
            item: Item::new("Live", None).id(),
            video: "live-video".to_owned(),
            start: start(),
            signed_in: false,
        },
        Box::new(Memory::default()),
        account,
        Box::new(script),
        Box::new(|_: &Session| -> Box<dyn Transport> { panic!("signed out") }),
        Config::default(),
        Box::new(move |_| {
            let _ = polled.send(());
        }),
    );
    for _ in 0..2 {
        sent.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    collector
}

#[test]
fn stopping_a_waiting_collector_ends_it_at_once() {
    let collector = waiting_collector();
    assert!(!collector.is_finished());
    let stopped = Instant::now();
    let report = collector.stop();
    assert!(stopped.elapsed() < Duration::from_secs(5));
    assert_eq!(report.ended, Ended::Stopped);
    assert_eq!(report.actions, 1);

    // Dropping it stops it the same way.
    let collector = waiting_collector();
    let dropped = Instant::now();
    drop(collector);
    assert!(dropped.elapsed() < Duration::from_secs(5));
}

/// A response that gives no token to poll next.
fn without_next(actions: &[Value]) -> String {
    json!({ "continuationContents": { "liveChatContinuation": { "actions": actions } } })
        .to_string()
}

/// `action` with the tracking that each response sends anew.
fn tracked(action: &Value, params: &str) -> Value {
    let mut tracked = serde_json::Map::new();
    tracked.insert("clickTrackingParams".to_owned(), params.into());
    tracked.extend(action.as_object().unwrap().clone());
    Value::Object(tracked)
}

/// Opens the full view with `actions`, and is told to stop once it answers.
fn open_and_stop(actions: &[Value], advance: i64) -> Vec<Step> {
    let [popout, full] = open(actions, advance);
    vec![popout, full.then(Command::Stop)]
}

#[test]
fn failures_before_the_first_response_are_a_gap_from_the_start() {
    let mut sink = Memory::default();
    let ran = collect_anonymously(
        [
            vec![step("popout", Answer::Down, 10)],
            open_and_stop(&[message("a", 100.0)], 30),
        ]
        .concat(),
        &mut sink,
    );
    assert_eq!(ran.report.gaps, [gap(60.0, 100.0)]);
    assert_eq!(sink.gaps, ran.report.gaps);
}

#[test]
fn a_response_without_a_next_token_is_a_gap_until_the_chat_opens_again() {
    let ran = collect_anonymously(
        [
            open(&[message("a", 60.0)], 0).into(),
            vec![step(
                "n1",
                Answer::Body(without_next(&[message("b", 70.0)])),
                10,
            )],
            open_and_stop(&[message("c", 195.0), message("d", 200.0)], 130),
        ]
        .concat(),
        &mut Memory::default(),
    );
    assert_eq!(ran.report.gaps, [gap(70.0, 195.0)]);
}

#[test]
fn a_token_that_skipped_messages_saves_the_gap_before_its_lines() {
    let mut sink = Memory::default();
    let ran = collect_anonymously(
        [
            open(&[message("a", 60.0)], 0).into(),
            vec![
                step("n1", Answer::Down, 10),
                step(
                    "n1",
                    Answer::Body(response("n2", &[message("c", 150.0)])),
                    100,
                ),
            ],
            // A fresh view still serves part of what the token skipped.
            open_and_stop(
                &[
                    message("b", 100.0),
                    message("c", 150.0),
                    message("d", 170.0),
                ],
                0,
            ),
        ]
        .concat(),
        &mut sink,
    );
    assert_eq!(ran.report.gaps, [gap(60.0, 100.0)]);
    assert_eq!(
        sink.log,
        [
            "append a".to_owned(),
            format!("save {:?}", [gap(60.0, 150.0)]),
            "append c".to_owned(),
            "append b d".to_owned(),
            format!("save {:?}", [gap(60.0, 100.0)]),
        ]
    );
}

#[test]
fn a_computer_clock_ahead_of_youtube_still_finds_skipped_messages() {
    // This computer's clock runs 120 seconds ahead, so a message sent at 140 arrives at 260.
    let ran = collect_anonymously(
        [
            open(&[message("a", 135.0), message("b", 140.0)], 200).into(),
            vec![
                step("n1", Answer::Down, 10),
                step(
                    "n1",
                    Answer::Body(response("n2", &[message("c", 245.0)])),
                    100,
                ),
            ],
            open_and_stop(&[message("c", 245.0), message("d", 250.0)], 0),
        ]
        .concat(),
        &mut Memory::default(),
    );
    assert_eq!(ran.report.gaps, [gap(140.0, 245.0)]);
}

#[test]
fn lines_that_could_not_be_saved_wait_for_the_next_save() {
    let mut sink = Memory {
        failing: 2,
        ..Memory::default()
    };
    let ran = collect_anonymously(
        [
            open(&[message("a", 60.0)], 0).into(),
            vec![
                step(
                    "n1",
                    Answer::Body(response("n2", &[message("b", 70.0)])),
                    10,
                ),
                step(
                    "n2",
                    Answer::Body(response("n3", &[message("c", 80.0)])),
                    10,
                )
                .then(Command::Stop),
            ],
        ]
        .concat(),
        &mut sink,
    );
    assert_eq!(ran.report.ended, Ended::Stopped);
    assert_eq!(ids(&sink.bytes), ["a", "b", "c"]);

    // Five failed saves in a row end the collection.
    let mut sink = Memory {
        failing: u32::MAX,
        ..Memory::default()
    };
    let ran = collect_anonymously(
        [
            open(&[message("a", 60.0)], 0).into(),
            (1..5)
                .map(|n| {
                    let token = ["n1", "n2", "n3", "n4"][n - 1];
                    let next = format!("n{}", n + 1);
                    step(token, Answer::Body(response(&next, &[])), 10)
                })
                .collect::<Vec<_>>(),
        ]
        .concat(),
        &mut sink,
    );
    assert_eq!(ran.report.ended, Ended::Storage("disk full".to_owned()));
}

#[test]
fn a_stop_between_the_popout_page_and_the_full_view_sends_nothing_more() {
    let ran = collect_anonymously(
        vec![step("popout", Answer::Body(popout()), 0).then(Command::Stop)],
        &mut Memory::default(),
    );
    assert_eq!(ran.report.ended, Ended::Stopped);
    assert_eq!(ran.anonymous, ["popout"]);
}

#[test]
fn a_signed_in_collection_follows_the_account_to_a_new_session_and_out() {
    let account = FakeAccount::with(&[1]);
    let ran = collect_with(
        Vec::new(),
        [
            open(&[message("a", 60.0)], 0).into(),
            vec![
                // The user switches accounts, which the next check finds.
                step("n1", Answer::Body(response("n2", &[])), 300).sessions(&[7]),
                // Then signs out.
                step("n2", Answer::Body(response("n3", &[])), 300).sessions(&[]),
            ],
        ]
        .concat(),
        true,
        &account,
        &mut Memory::default(),
    );
    assert_eq!(ran.sessions, [1, 7]);
    assert_eq!(ran.signed, ["popout", "full", "n1", "n2"]);
    assert_eq!(ran.report.ended, Ended::SignedOut);
}

#[test]
fn tracking_that_differs_between_responses_does_not_repeat_an_action() {
    let mut sink = Memory::default();
    collect_anonymously(
        [
            open(&[message("x", 60.0), tracked(&deletion("x"), "first")], 0).into(),
            vec![
                step(
                    "n1",
                    Answer::Body(response("n2", &[tracked(&deletion("x"), "second")])),
                    10,
                )
                .then(Command::Stop),
            ],
        ]
        .concat(),
        &mut sink,
    );
    assert_eq!(ids(&sink.bytes).len(), 2);

    // A tracked deletion stays with the message it deletes.
    let line = |action: Value| wrapped(&[action]) + "\n";
    let lacking = [message("f", 2.0), tracked(&deletion("f"), "p")]
        .map(line)
        .concat();
    let realtime = line(message("a", 1.0)) + &lacking;
    assert_eq!(reduced(realtime, &["a"]), Some(lacking.into_bytes()));
}

#[test]
fn one_collection_or_reduction_at_a_time_uses_an_item() {
    let fixture = Fixture::new();
    let sink = fixture.sink();
    let store = Arc::clone(&fixture.shared) as Arc<dyn Store>;
    assert!(matches!(
        ArchiveSink::open(Arc::clone(&store), fixture.item),
        Err(StartError::Busy)
    ));
    assert!(matches!(fixture.try_reduce(), Err(ReduceError::Busy)));
    drop(sink);
    fixture.reduce();
    assert!(ArchiveSink::open(store, fixture.item).is_ok());
}

#[test]
fn first_lines_go_straight_to_the_item_folder_and_a_crash_leaves_them_to_the_next_run() {
    let fixture = Fixture::new();
    // A run that crashed before it listed its first line.
    let first = json!({ "replayChatItemAction": {
        "actions": [message("a", 50.0)], "videoOffsetTimeMsec": "50000",
    }, "isLive": true });
    let path = fixture.folder().join("live_chat.realtime.json");
    fs::write(&path, format!("{first}\n")).unwrap();
    collect_anonymously(open_and_stop(&[message("b", 60.0)], 0), &mut fixture.sink());
    let [attachment] = &fixture.attachments()[..] else {
        panic!("{:?}", fixture.attachments())
    };
    assert_eq!(attachment.file, "live_chat.realtime.json");
    assert_eq!(attachment.chat.as_ref().unwrap().gaps, [gap(50.0, 60.0)]);
    assert_eq!(ids(&fs::read(&path).unwrap()), ["a", "b"]);
    let staging = fixture._dir.path().join("archive").join("staging");
    let staged = fs::read_dir(staging).map_or(0, Iterator::count);
    assert_eq!(staged, 0);
}

#[test]
fn chat_lines_up_with_sequence_zero_even_when_start_timestamp_lags() {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    // Sequence 0 airs at START (00:00:00Z), while the watch page's `startTimestamp` lags by 7.2 s,
    // matching the 6.3-7.9 s lag P17 measured. The late recording starts at sequence 30 (60 s in).
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000\nmedia.m3u8\n";
    let media = "\
#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:30
#EXT-X-PROGRAM-DATE-TIME:2026-12-17T00:01:00.000+00:00
#EXTINF:2.000,
seg-30.ts
";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                header.clear();
            }
            let body = match request_line.split_whitespace().nth(1) {
                Some("/master.m3u8") => master,
                Some("/media.m3u8") => media,
                other => panic!("unexpected path {other:?}"),
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
        }
    });

    let player = json!({
        "playabilityStatus": { "status": "OK" },
        "videoDetails": { "isLive": true, "isLiveContent": true, "isLiveDvrEnabled": true },
        "streamingData": {
            "hlsManifestUrl": format!("{base}/master.m3u8"),
            "adaptiveFormats": [{ "itag": 301, "targetDurationSec": 2.0 }],
        },
        "microformat": { "playerMicroformatRenderer": { "liveBroadcastDetails": {
            "isLiveNow": true,
            "startTimestamp": "2026-12-17T00:00:07.200+00:00",
        }}},
    });
    let html = format!("<script>var ytInitialPlayerResponse = {player};</script>");
    let crate::live::Status::Live(airing) = crate::live::probe::status(&html) else {
        panic!("expected live status");
    };
    let folder = tempfile::tempdir().unwrap();
    let origin = crate::live::broadcast_start(folder.path(), &airing).unwrap();
    server.join().unwrap();
    assert_eq!(origin, start());

    let fixture = Fixture::new();
    let control = Arc::new(Control::default());
    // Clock starts at broadcast second 60 (sequence 30).
    let clock = Arc::new(AtomicI64::new(start().as_microsecond() + 60_000_000));
    let account = FakeAccount::with(&[]);
    let script = Arc::new(Script {
        steps: Mutex::new(
            [
                open(&[message("at-60", 60.0)], 0).into(),
                vec![
                    step(
                        "n1",
                        Answer::Body(response("n2", &[message("at-75", 75.0), deletion("at-60")])),
                        15,
                    )
                    .then(Command::Stop),
                ],
            ]
            .concat()
            .into(),
        ),
        clock: Arc::clone(&clock),
        control: Arc::clone(&control),
        sessions: Arc::clone(&account.sessions),
        sent: Mutex::default(),
    });
    let signed_chat: SignedChat = Box::new(|_| panic!("signed out"));
    let config = Config {
        shortest: Duration::ZERO,
        longest: Duration::ZERO,
        usual: Duration::ZERO,
        retries: [Duration::ZERO; 4],
        no_chat: Duration::ZERO,
        clock: {
            let clock = Arc::clone(&clock);
            Arc::new(move || Timestamp::from_microsecond(clock.load(Ordering::SeqCst)).unwrap())
        },
    };
    let target = Target {
        item: fixture.item,
        video: "live-video".to_owned(),
        start: origin,
        signed_in: false,
    };
    let mut sink = fixture.sink();
    let report = collect(
        &target,
        &mut sink,
        &account,
        &*script,
        &signed_chat,
        &config,
        &control,
        &mut |_| {},
    );
    assert_eq!(report.ended, Ended::Stopped);

    let path = fixture.folder().join("live_chat.realtime.json");
    let raw = fs::read(&path).unwrap();
    // Both messages and the undated deletion land on the sequence-0 broadcast clock, not 7.2 s off.
    assert_eq!(
        lines(&raw),
        [
            ("at-60".to_owned(), 60_000),
            ("at-75".to_owned(), 75_000),
            (deletion("at-60").to_string(), 75_000),
        ]
    );
    // Raw message `timestampUsec` stays intact, and ChatIndex reads the exact broadcast ms.
    let first_line: Value =
        serde_json::from_str(std::str::from_utf8(&raw).unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(
        timestamp_usec(&inner_actions(&first_line)[0]),
        Some(start().as_microsecond() + 60_000_000)
    );
    let index = crate::youtube::chat::playback::ChatIndex::open(&path).unwrap();
    let read = index.read(0..index.len()).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!((read[0].id.as_str(), read[0].at), ("at-60", 60_000));
    assert_eq!((read[1].id.as_str(), read[1].at), ("at-75", 75_000));
}
