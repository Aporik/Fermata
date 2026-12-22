use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;

/// Answers each request from synthetic pages in the shape YouTube serves, keyed by the
/// request's token, and records what was asked.
#[derive(Default)]
pub(crate) struct Fake {
    pages: Mutex<HashMap<String, Result<String, u16>>>,
    /// Statuses that a key answers before its page, one per request.
    failures: Mutex<HashMap<String, Vec<u16>>>,
    sent: Mutex<Vec<(Request, Instant)>>,
    signed_in: bool,
}

impl Fake {
    pub(crate) fn with(self, key: &str, page: impl Into<String>) -> Self {
        self.serve(key, page);
        self
    }

    /// Answers `key` with `page` from now on.
    pub(crate) fn serve(&self, key: &str, page: impl Into<String>) {
        let mut pages = self.pages.lock().unwrap();
        pages.insert(key.to_owned(), Ok(page.into()));
    }

    pub(crate) fn status(self, key: &str, status: u16) -> Self {
        self.pages
            .lock()
            .unwrap()
            .insert(key.to_owned(), Err(status));
        self
    }

    /// Answers as a transport that carries the account's session.
    pub(crate) fn signed(mut self) -> Self {
        self.signed_in = true;
        self
    }

    pub(crate) fn flaky(self, key: &str, statuses: &[u16]) -> Self {
        self.failures
            .lock()
            .unwrap()
            .insert(key.to_owned(), statuses.to_vec());
        self
    }

    pub(crate) fn sent(&self) -> Vec<Request> {
        let sent = self.sent.lock().unwrap();
        sent.iter().map(|(request, _)| request.clone()).collect()
    }
}

fn key(request: &Request) -> String {
    match request {
        Request::Watch { .. } => "watch".to_owned(),
        Request::Replay { continuation, .. } => continuation.clone(),
        Request::Popout { continuation } => format!("popout {continuation}"),
        Request::LivePopout { .. } => "live popout".to_owned(),
        Request::Live { continuation } => format!("live {continuation}"),
    }
}

impl Transport for Fake {
    fn signed_in(&self) -> bool {
        self.signed_in
    }

    fn send(&self, request: &Request) -> Result<String, TransportError> {
        self.sent
            .lock()
            .unwrap()
            .push((request.clone(), Instant::now()));
        if let Some(statuses) = self.failures.lock().unwrap().get_mut(&key(request))
            && !statuses.is_empty()
        {
            return Err(TransportError::Status(statuses.remove(0)));
        }
        match self.pages.lock().unwrap().get(&key(request)) {
            Some(Ok(page)) => Ok(page.clone()),
            Some(Err(status)) => Err(TransportError::Status(*status)),
            None => Err(TransportError::Network(
                format!("no page for {request:?}").into(),
            )),
        }
    }
}

pub(crate) fn watch_page(chat: &Value) -> String {
    let data = json!({ "contents": { "twoColumnWatchNextResults": { "conversationBar": chat } } });
    format!("<html><script>var ytInitialData = {data};</script><script>var other = 1;</script>")
}

/// A watch page that YouTube served to no account, with the player's answer to that viewer.
fn signed_out_page(chat: &Value, player: &Value) -> String {
    served_page(chat, player, true)
}

fn served_page(chat: &Value, player: &Value, logged_out: bool) -> String {
    let mut player = player.clone();
    player["responseContext"] = json!({ "mainAppWebResponseContext": { "loggedOut": logged_out } });
    format!(
        "<html><script>var ytInitialPlayerResponse = {player};</script>{}",
        watch_page(chat)
    )
}

fn chat_off() -> Value {
    json!({ "conversationBarRenderer": { "availabilityMessage": { "messageRenderer": {
        "text": { "runs": [{ "text": "Live chat replay was turned off for this video." }] },
    }}}})
}

/// A members-only video as a signed-out viewer sees it.
pub(crate) fn members_only_page() -> String {
    served_page(&chat_off(), &members_only(), true)
}

/// A members-only video as a signed-in account that is not a member sees it.
pub(crate) fn not_a_member_page() -> String {
    served_page(&chat_off(), &members_only(), false)
}

fn members_only() -> Value {
    json!({ "playabilityStatus": {
        "status": "UNPLAYABLE",
        "reason": "Join this channel to get access to members-only content like this video.",
        "errorScreen": { "playerLegacyDesktopYpcOfferRenderer": { "offerId": "sponsors_only_video" } },
    }})
}

fn replay_chat() -> Value {
    json!({ "liveChatRenderer": {
        "isReplay": true,
        "continuations": [{ "reloadContinuationData": { "continuation": "watch-top" } }],
    }})
}

fn text(id: &str, offset: u64) -> Value {
    json!({ "replayChatItemAction": {
        "actions": [{ "addChatItemAction": { "item": { "liveChatTextMessageRenderer": {
            "id": id, "message": { "runs": [{ "text": "hi \u{1F600}" }] }, "timestampUsec": "1",
        }}}}],
        "videoOffsetTimeMsec": offset.to_string(),
    }})
}

fn deletion(id: &str, offset: u64) -> Value {
    json!({ "replayChatItemAction": {
        "actions": [{ "markChatItemAsDeletedAction": { "targetItemId": id } }],
        "videoOffsetTimeMsec": offset.to_string(),
    }})
}

fn ticker(offset: u64) -> Value {
    json!({ "replayChatItemAction": {
        "actions": [
            { "addLiveChatTickerItemAction": { "item": {} } },
            { "addChatItemAction": { "item": { "liveChatPaidMessageRenderer": { "id": "paid" } } } },
        ],
        "videoOffsetTimeMsec": offset.to_string(),
    }})
}

fn menu(views: &[(&str, bool, &str)]) -> Value {
    let items: Vec<Value> = views
        .iter()
        .map(|(title, selected, token)| {
            json!({ "title": title, "selected": selected,
                "continuation": { "reloadContinuationData": { "continuation": token } } })
        })
        .collect();
    json!({ "liveChatHeaderRenderer": { "viewSelector": { "sortFilterSubMenuRenderer": {
        "subMenuItems": items,
    }}}})
}

fn english(selected_full: bool) -> Value {
    menu(&[
        ("Top chat replay", !selected_full, "view-top"),
        ("Live chat replay", selected_full, "view-full"),
    ])
}

fn page(actions: &[Value], next: Option<&str>, header: Option<Value>) -> Value {
    let mut continuations =
        vec![json!({ "playerSeekContinuationData": { "continuation": "seek" } })];
    if let Some(next) = next {
        continuations.insert(
            0,
            json!({ "liveChatReplayContinuationData": { "continuation": next } }),
        );
    }
    let mut chat = json!({ "actions": actions, "continuations": continuations });
    if let Some(header) = header {
        chat["header"] = header;
    }
    json!({ "continuationContents": { "liveChatContinuation": chat } })
}

fn popout_page(data: &Value) -> String {
    format!(r#"<html><script>window["ytInitialData"] = {data};</script>"#)
}

/// Top chat holds one message that the full view also has, plus fewer of the rest.
pub(crate) fn public_replay() -> Fake {
    Fake::default()
        .with("watch", watch_page(&replay_chat()))
        .with(
            "watch-top",
            page(&[text("top", 900)], Some("top-2"), Some(english(false))).to_string(),
        )
        .with(
            "view-full",
            page(
                &[text("a", 1000), deletion("a", 1500)],
                Some("full-2"),
                Some(english(true)),
            )
            .to_string(),
        )
        .with(
            "full-2",
            page(&[ticker(2000), text("b", 2500)], Some("full-3"), None).to_string(),
        )
        .with("full-3", page(&[], None, None).to_string())
}

pub(crate) fn no_pace() -> Pace {
    Pace::new(Duration::ZERO, Duration::ZERO, Duration::ZERO)
}

fn run(fake: &Fake) -> (Result<Option<Summary>, Error>, Vec<Value>, Vec<Summary>) {
    let mut out = Vec::new();
    let mut reports = Vec::new();
    let result = fetch(
        fake,
        &no_pace(),
        "aaaaaaaaaaa",
        None,
        &Cancel::default(),
        &mut out,
        |summary| reports.push(*summary),
    );
    let lines = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (result, lines, reports)
}

fn failure(result: Result<Option<Summary>, Error>) -> Failure {
    match result {
        Err(Error::Failed { failure, .. }) => failure,
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn the_full_view_replaces_top_chat_and_keeps_every_action() {
    let fake = public_replay();
    let (result, lines, reports) = run(&fake);
    let summary = result.unwrap().unwrap();
    // Every served action, deletions and tickers included, in order, and no Top chat.
    assert_eq!(
        lines,
        [
            text("a", 1000),
            deletion("a", 1500),
            ticker(2000),
            text("b", 2500)
        ]
    );
    assert_eq!(
        summary,
        Summary {
            pages: 3,
            actions: 4,
            messages: 3,
            bytes: summary.bytes,
            reached_ms: 2500,
        }
    );
    assert_eq!(reports.len(), 3);
    assert_eq!(reports.last(), Some(&summary));
    let tokens: Vec<String> = fake.sent().iter().map(key).collect();
    assert_eq!(
        tokens,
        ["watch", "watch-top", "view-full", "full-2", "full-3"]
    );
    // Each page reports the player position of the page before it.
    assert_eq!(
        fake.sent()[4],
        Request::Replay {
            continuation: "full-3".into(),
            offset_ms: 2500
        }
    );
}

#[test]
fn lines_keep_the_served_text_and_field_order() {
    let served = r#"{"replayChatItemAction":{"videoOffsetTimeMsec":"7","actions":[{"addChatItemAction":{"item":{"z":1,"a":"é 😀"}}}]},"clickTrackingParams":"x"}"#;
    let body = format!(
        r#"{{"continuationContents":{{"liveChatContinuation":{{"actions":[{served}],"header":{}}}}}}}"#,
        english(true)
    );
    let fake = public_replay().with("view-full", body);
    let mut out = Vec::new();
    fetch(
        &fake,
        &no_pace(),
        "aaaaaaaaaaa",
        None,
        &Cancel::default(),
        &mut out,
        |_| {},
    )
    .unwrap()
    .unwrap();
    let expected: Value = serde_json::from_str(served).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("{}\n", serde_json::to_string(&expected).unwrap())
    );
    assert!(serde_json::to_string(&expected).unwrap().starts_with(
        r#"{"replayChatItemAction":{"videoOffsetTimeMsec":"7","actions":[{"addChatItemAction":{"item":{"z":1,"a":"é 😀"}}}]}"#
    ));
}

#[test]
fn a_replay_without_a_menu_opens_the_full_view_from_the_popout_page() {
    // Members-only streams answer this way. The popout page still has the menu.
    let disabled = json!({ "continuationContents": { "liveChatContinuation": {
        "actions": [{ "addChatItemAction": { "item": { "liveChatViewerEngagementMessageRenderer": {
            "message": { "runs": [{ "text": "Chat is disabled for this live stream." }] } } } } }],
    }}});
    let popout_top = page(&[text("top", 900)], Some("top-2"), Some(english(false)));
    let popout_full = page(&[text("a", 1000)], Some("full-2"), Some(english(true)));
    let fake = public_replay()
        .with("watch-top", disabled.to_string())
        .with("popout watch-top", popout_page(&popout_top))
        .with("popout view-full", popout_page(&popout_full));
    let (result, lines, _) = run(&fake);
    assert_eq!(result.unwrap().unwrap().pages, 3);
    assert_eq!(lines, [text("a", 1000), ticker(2000), text("b", 2500)]);
    let tokens: Vec<String> = fake.sent().iter().map(key).collect();
    assert_eq!(
        tokens,
        [
            "watch",
            "watch-top",
            "popout watch-top",
            "popout view-full",
            "full-2",
            "full-3"
        ]
    );
}

#[test]
fn a_menu_in_another_language_picks_the_second_of_two_views() {
    let localized = |selected_full: bool| {
        menu(&[
            ("인기 채팅 다시보기", !selected_full, "view-top"),
            ("실시간 채팅 다시보기", selected_full, "view-full"),
        ])
    };
    let fake = public_replay()
        .with(
            "watch-top",
            page(&[], Some("top-2"), Some(localized(false))).to_string(),
        )
        .with(
            "view-full",
            page(&[text("a", 1000)], Some("full-2"), Some(localized(true))).to_string(),
        );
    let (result, lines, _) = run(&fake);
    assert!(result.unwrap().is_some());
    assert_eq!(lines[0], text("a", 1000));

    // The selection decides, whatever the order.
    let first = |selected_full: bool| {
        menu(&[
            ("실시간 채팅 다시보기", selected_full, "view-full"),
            ("인기 채팅 다시보기", !selected_full, "view-top"),
        ])
    };
    let fake = public_replay()
        .with(
            "watch-top",
            page(&[], Some("top-2"), Some(first(false))).to_string(),
        )
        .with(
            "view-full",
            page(&[text("a", 1000)], Some("full-2"), Some(first(true))).to_string(),
        );
    let (result, lines, _) = run(&fake);
    assert!(result.unwrap().is_some());
    assert_eq!(lines[0], text("a", 1000));
}

#[test]
fn without_a_full_view_nothing_is_saved_as_complete() {
    let top_only = menu(&[("Top chat replay", true, "view-top")]);
    let no_menu = page(&[text("top", 900)], Some("top-2"), None);
    let fake = public_replay()
        .with(
            "watch-top",
            page(&[text("top", 900)], Some("top-2"), Some(top_only.clone())).to_string(),
        )
        .with(
            "popout watch-top",
            popout_page(&page(&[], None, Some(top_only))),
        );
    let (result, lines, _) = run(&fake);
    assert_eq!(failure(result), Failure::Changed);
    assert!(lines.is_empty());

    // The popout page opened, but still on Top chat.
    let fake = public_replay()
        .with("watch-top", no_menu.to_string())
        .with(
            "popout watch-top",
            popout_page(&page(&[], None, Some(english(false)))),
        )
        .with(
            "popout view-full",
            popout_page(&page(&[text("top", 900)], None, Some(english(false)))),
        );
    let (result, lines, _) = run(&fake);
    assert_eq!(failure(result), Failure::Changed);
    assert!(lines.is_empty());

    // The full view's first page has no menu to confirm it.
    let fake = public_replay().with(
        "view-full",
        page(&[text("a", 1000)], Some("full-2"), None).to_string(),
    );
    let (result, lines, _) = run(&fake);
    assert_eq!(failure(result), Failure::Changed);
    assert!(lines.is_empty());

    // The full view's first page says Top chat is selected.
    let fake = public_replay().with(
        "view-full",
        page(&[text("top", 900)], None, Some(english(false))).to_string(),
    );
    let (result, lines, _) = run(&fake);
    assert_eq!(failure(result), Failure::Changed);
    assert!(lines.is_empty());
}

#[test]
fn a_rejected_continuation_is_not_a_network_failure() {
    let (result, lines, _) = run(&public_replay().status("full-2", 400));
    assert_eq!(failure(result), Failure::Rejected);
    // The pages before it were written, but no summary says the replay is complete.
    assert_eq!(lines.len(), 2);

    assert_eq!(
        failure(run(&public_replay().status("view-full", 403)).0),
        Failure::Rejected
    );
    assert_eq!(
        failure(run(&public_replay().status("full-2", 429)).0),
        Failure::Limited
    );
    assert_eq!(
        failure(run(&public_replay().status("full-2", 503)).0),
        Failure::Network
    );
    // A page that names itself as the next one would never end.
    let looping = public_replay().with("full-2", page(&[], Some("full-2"), None).to_string());
    assert_eq!(failure(run(&looping).0), Failure::Changed);
    assert_eq!(
        failure(run(&public_replay().with("full-2", "<html>")).0),
        Failure::Changed
    );
    let offline = public_replay();
    offline.pages.lock().unwrap().remove("full-2");
    assert_eq!(failure(run(&offline).0), Failure::Network);
}

#[test]
fn a_video_without_a_replay_says_so() {
    let live = json!({ "liveChatRenderer": {
        "isReplay": false,
        "continuations": [{ "reloadContinuationData": { "continuation": "live" } }],
    }});
    for page in [watch_page(&live), watch_page(&json!({}))] {
        let fake = public_replay().with("watch", page);
        assert_eq!(failure(run(&fake).0), Failure::NoReplay);
        assert_eq!(fake.sent().len(), 1);
    }
    // A watch page without its data is asked for again before it counts as a change.
    let fake = public_replay().with("watch", "<html>consent</html>");
    assert_eq!(failure(run(&fake).0), Failure::Changed);
    assert_eq!(fake.sent().len(), 3);
}

#[test]
fn requests_wait_for_the_pace_shared_by_every_fetch() {
    let gap = Duration::from_millis(40);
    let pace = Pace::new(gap, Duration::ZERO, Duration::ZERO);
    let fake = public_replay();
    for _ in 0..2 {
        fetch(
            &fake,
            &pace,
            "aaaaaaaaaaa",
            None,
            &Cancel::default(),
            &mut Vec::new(),
            |_| {},
        )
        .unwrap()
        .unwrap();
    }
    let sent = fake.sent.lock().unwrap();
    assert_eq!(sent.len(), 10);
    // The fake records a moment after the pace lets a request start.
    let slack = Duration::from_millis(5);
    for pair in sent.windows(2) {
        assert!(pair[1].1.duration_since(pair[0].1) + slack >= gap);
    }
}

#[test]
fn cancelling_stops_before_the_next_request() {
    let fake = public_replay();
    let cancel = Cancel::default();
    let mut out = Vec::new();
    let result = fetch(
        &fake,
        &no_pace(),
        "aaaaaaaaaaa",
        None,
        &cancel,
        &mut out,
        |summary| {
            if summary.pages == 1 {
                cancel.cancel();
            }
        },
    );
    assert_eq!(result.unwrap(), None);
    assert_eq!(fake.sent().len(), 3);
}

#[test]
fn the_production_pace_is_at_least_two_seconds() {
    assert!(Pace::GAP >= Duration::from_secs(2));
    let pace = Pace::default();
    assert_eq!(
        (pace.gap, pace.jitter, pace.retry),
        (Pace::GAP, Pace::JITTER, Pace::RETRY)
    );
    for _ in 0..100 {
        assert!((0.0..1.0).contains(&random()));
    }
}

#[test]
fn a_network_failure_retries_the_same_page_twice() {
    let fake = public_replay().flaky("full-2", &[503, 502]);
    let (result, lines, _) = run(&fake);
    assert_eq!(result.unwrap().unwrap().pages, 3);
    assert_eq!(lines.len(), 4);
    let tokens: Vec<String> = fake.sent().iter().map(key).collect();
    assert_eq!(
        tokens,
        [
            "watch",
            "watch-top",
            "view-full",
            "full-2",
            "full-2",
            "full-2",
            "full-3"
        ]
    );

    let fake = public_replay().flaky("full-2", &[503, 503, 503]);
    assert_eq!(failure(run(&fake).0), Failure::Network);
    // A rejected token is never retried.
    let fake = public_replay().flaky("full-2", &[400]);
    assert_eq!(failure(run(&fake).0), Failure::Rejected);
    assert_eq!(fake.sent().len(), 4);
}

#[test]
fn a_page_that_will_not_play_needs_a_sign_in_even_when_chat_looks_off() {
    let fake = public_replay().with("watch", members_only_page());
    assert_eq!(failure(run(&fake).0), Failure::SignInRequired);
    assert_eq!(fake.sent().len(), 1);

    let age = json!({ "playabilityStatus": {
        "status": "LOGIN_REQUIRED",
        "reason": "Sign in to confirm your age",
    }});
    let fake = public_replay().with("watch", signed_out_page(&replay_chat(), &age));
    assert_eq!(failure(run(&fake).0), Failure::SignInRequired);

    let private = json!({ "playabilityStatus": {
        "status": "LOGIN_REQUIRED",
        "reason": "This video is private",
    }});
    for chat in [json!({}), chat_off()] {
        let fake = public_replay().with("watch", signed_out_page(&chat, &private));
        assert_eq!(failure(run(&fake).0), Failure::NoReplay);
    }
}

#[test]
fn chat_that_youtube_turned_off_is_not_a_missing_replay() {
    let playable = json!({ "playabilityStatus": { "status": "OK" } });
    let fake = public_replay().with("watch", signed_out_page(&chat_off(), &playable));
    assert_eq!(failure(run(&fake).0), Failure::Off);
    assert_eq!(fake.sent().len(), 1);
}

#[test]
fn a_signed_in_request_answered_signed_out_means_the_session_expired() {
    let playable = json!({ "playabilityStatus": { "status": "OK" } });
    let page = signed_out_page(&replay_chat(), &playable);
    let fake = public_replay().with("watch", page.clone());
    assert_eq!(
        run(&fake).0.unwrap().unwrap().pages,
        3,
        "signed out is normal"
    );
    let fake = public_replay().with("watch", page).signed();
    assert_eq!(failure(run(&fake).0), Failure::Expired);
    assert_eq!(fake.sent().len(), 1);

    let fake = public_replay().status("full-2", 401).signed();
    assert_eq!(failure(run(&fake).0), Failure::Expired);
    let fake = public_replay().status("full-2", 401);
    assert_eq!(failure(run(&fake).0), Failure::Rejected);
}

#[test]
fn a_backed_off_context_sends_nothing_until_its_backoff_ends() {
    let backoff = Mutex::new(Backoff::default());
    let fake = public_replay().flaky("full-2", &[429]).signed();
    let backed = Backed {
        transport: &fake,
        backoff: &backoff,
    };
    let fetch = || {
        fetch(
            &backed,
            &no_pace(),
            "aaaaaaaaaaa",
            None,
            &Cancel::default(),
            &mut Vec::new(),
            |_| {},
        )
    };
    assert_eq!(failure(fetch()), Failure::Limited);
    let until = backoff.lock().unwrap().until(Timestamp::now());
    assert!(until.is_some(), "the limit backs the context off");
    let sent = fake.sent().len();
    assert_eq!(failure(fetch()), Failure::Limited);
    assert_eq!(fake.sent().len(), sent, "nothing is sent while it lasts");
    assert_eq!(backoff.lock().unwrap().until(Timestamp::now()), until);

    *backoff.lock().unwrap() = Backoff::default();
    assert!(fetch().unwrap().is_some());
    assert!(backed.signed_in());
}

#[test]
fn a_signed_in_page_that_came_back_signed_out_fails_as_expired_and_writes_nothing() {
    let signed_out = json!({
        "responseContext": { "mainAppWebResponseContext": { "loggedOut": true } }
    })
    .to_string();
    let resume = Checkpoint {
        next: "full-2".to_owned(),
        view: "Live chat replay".to_owned(),
        summary: Summary::default(),
    };
    for (fake, resume) in [
        // A resumed first page, and a page after the first.
        (
            public_replay().with("full-2", signed_out.clone()),
            Some(&resume),
        ),
        (public_replay().with("full-3", signed_out.clone()), None),
    ] {
        let fake = fake.signed();
        let mut out = Vec::new();
        let result = fetch(
            &fake,
            &no_pace(),
            "aaaaaaaaaaa",
            resume,
            &Cancel::default(),
            &mut out,
            |_| {},
        );
        assert_eq!(failure(result), Failure::Expired);
        if resume.is_some() {
            assert!(out.is_empty());
        }
    }
}
