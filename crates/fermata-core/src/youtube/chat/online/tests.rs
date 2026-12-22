use std::time::Instant;

use serde_json::{Value, json};

use super::super::tests::{Fake, members_only_page, watch_page};
use super::*;
use crate::youtube::chat::playback::{ChatMessage, added};

fn sender(fake: &Arc<Fake>) -> Sender {
    Sender {
        transport: fake.clone(),
        pace: Pace::new(Duration::ZERO, Duration::ZERO, Duration::ZERO),
        cancel: Cancel::default(),
    }
}

fn item(id: &str, usec: i64) -> Value {
    json!({ "addChatItemAction": { "item": { "liveChatTextMessageRenderer": {
        "id": id,
        "message": { "runs": [{ "text": id }] },
        "timestampUsec": usec.to_string(),
    }}}})
}

fn menu(top: &str, full: &str, shows_full: bool) -> Value {
    json!({ "liveChatHeaderRenderer": { "viewSelector": { "sortFilterSubMenuRenderer": {
        "subMenuItems": [
            { "title": top, "selected": !shows_full,
              "continuation": { "reloadContinuationData": { "continuation": "top" } } },
            { "title": full, "selected": shows_full,
              "continuation": { "reloadContinuationData": { "continuation": "full" } } },
        ],
    }}}})
}

/// A replay page with a message at each of `seconds`, whose ID is the second.
fn replay(seconds: &[i64], next: Option<&str>, shows_full: bool) -> String {
    let actions: Vec<_> = (seconds.iter())
        .map(|second| {
            json!({ "replayChatItemAction": {
                "actions": [item(&second.to_string(), 0)],
                "videoOffsetTimeMsec": (second * 1_000).to_string(),
            }})
        })
        .collect();
    let mut continuations =
        vec![json!({ "playerSeekContinuationData": { "continuation": "seek" } })];
    if let Some(next) = next {
        continuations.push(json!({ "liveChatReplayContinuationData": { "continuation": next } }));
    }
    json!({ "continuationContents": { "liveChatContinuation": {
        "actions": actions,
        "continuations": continuations,
        "header": menu("Top chat replay", "Live chat replay", shows_full),
    }}})
    .to_string()
}

fn watched(is_replay: bool) -> String {
    watch_page(&json!({ "liveChatRenderer": {
        "isReplay": is_replay,
        "continuations": [{ "reloadContinuationData": { "continuation": "top" } }],
    }}))
}

fn live(ids: &[(&str, i64)], next: Option<&str>) -> String {
    let actions: Vec<_> = ids
        .iter()
        .map(|(id, second)| item(id, second * 1_000_000))
        .collect();
    let continuations: Vec<_> = (next.iter())
        .map(|next| {
            json!({ "timedContinuationData": { "continuation": next, "timeoutMs": 10_000 } })
        })
        .collect();
    json!({ "continuationContents": { "liveChatContinuation": {
        "actions": actions, "continuations": continuations,
    }}})
    .to_string()
}

fn popout() -> String {
    let data = json!({ "contents": { "liveChatRenderer": {
        "header": menu("Top chat", "Live chat", false),
    }}});
    format!("<script>window[\"ytInitialData\"] = {data};</script>")
}

fn ids(messages: &[ChatMessage]) -> Vec<&str> {
    messages.iter().map(|message| message.id.as_str()).collect()
}

fn opened(fake: &Arc<Fake>) -> OnlineChat {
    OnlineChat::open_with(sender(fake), "video")
        .unwrap()
        .unwrap()
}

#[test]
fn reads_a_replay_around_the_position() {
    let fake = Arc::new(
        Fake::default()
            .with("watch", watched(true))
            .with("top", replay(&[1], None, false))
            .with("full", replay(&[0, 10], Some("later"), true))
            .with("later", replay(&[20, 30], Some("end"), true))
            .with("seek", replay(&[590, 595, 605], Some("after"), true))
            // A page that leads back to itself ends the replay.
            .with("after", replay(&[605, 620], Some("after"), true)),
    );
    let OnlineChat::Replay(chat) = opened(&fake) else {
        panic!("not a replay");
    };
    let start = chat.window(5_000, 10, 10).unwrap();
    assert_eq!((start.from, ids(&start.messages)), (0, vec!["0", "10"]));
    assert!(start.total > start.to);
    let next = chat.lines(start.to, 100).unwrap();
    assert_eq!(next.index, start.index);
    assert_eq!(ids(&next.messages), ["20", "30"]);
    let sent = fake.sent().len();
    let there = chat.window(600_000, 1, 10).unwrap();
    assert_ne!(there.index, start.index);
    assert_eq!(ids(&there.messages), ["595", "605"]);
    let rest = chat.lines(there.to, there.to + 10).unwrap();
    assert_eq!((ids(&rest.messages), rest.total), (vec!["620"], rest.to));
    // What is held needs no request.
    chat.window(700_000, 10, 10).unwrap();
    let older = chat.lines(there.from - 10, there.from).unwrap();
    assert_eq!(ids(&older.messages), ["590"]);
    assert_eq!(fake.sent().len(), sent + 2);
}

#[test]
fn reads_a_replay_back_until_nothing_is_older() {
    let fake = Arc::new(
        Fake::default()
            .with("watch", watched(true))
            .with("top", replay(&[1], None, false))
            .with("full", replay(&[0], Some("later"), true))
            .with("seek", replay(&[590, 610], Some("after"), true)),
    );
    let OnlineChat::Replay(chat) = opened(&fake) else {
        panic!("not a replay");
    };
    let there = chat.window(600_000, 10, 10).unwrap();
    // The fake serves the same page for every place, so nothing older comes.
    let sent = fake.sent().len();
    for _ in 0..2 {
        let older = chat.lines(there.from - 10, there.from).unwrap();
        // 0 tells the page to ask for no more.
        assert_eq!((older.from, older.messages.len()), (0, 0));
    }
    assert_eq!(fake.sent().len(), sent + 1);
}

#[test]
fn opens_a_replay_again_once_its_token_is_refused_and_not_at_once() {
    let fake = Arc::new(
        Fake::default()
            .with("watch", watched(true))
            .with("top", replay(&[1], None, false))
            .with("full", replay(&[0], Some("later"), true))
            .status("seek", 400),
    );
    let OnlineChat::Replay(chat) = opened(&fake) else {
        panic!("not a replay");
    };
    let sent = fake.sent().len();
    for _ in 0..3 {
        assert!(chat.window(600_000, 10, 10).is_err());
    }
    assert_eq!(fake.sent().len(), sent + 1);
    fake.serve("seek", replay(&[590, 610], None, true));
    chat.wait_over();
    assert_eq!(chat.window(600_000, 10, 10).unwrap().messages.len(), 2);
    assert!(matches!(fake.sent()[sent + 1], Request::Watch { .. }));
}

#[test]
fn older_messages_go_in_front_and_keep_the_line_numbers() {
    let mut held = held::Held::replay(600_000);
    let message = |id: &str, at: i32| added(&item(id, 0), 0, at).unwrap();
    held.append([message("b", 590_000), message("c", 610_000)]);
    held.prepend(vec![
        message("a", 580_000),
        message("b", 590_000),
        message("c", 610_000),
    ]);
    let lines = held.lines(0, u32::MAX, false);
    assert_eq!(
        (lines.from, ids(&lines.messages)),
        ((1 << 30) - 1, vec!["a", "b", "c"])
    );
    assert_eq!(
        (lines.first, held.position(590_000)),
        (580_000, (1 << 30) + 1)
    );
    // A reopened view repeats messages, and brings one that is older than the last.
    held.append([message("c", 610_000), message("late", 605_000)]);
    let last = held.lines((1 << 30) + 2, u32::MAX, false);
    assert_eq!(
        (ids(&last.messages), last.messages[0].at),
        (vec!["late"], 610_000)
    );
}

#[test]
fn follows_a_broadcast_only_when_asked_and_due() {
    let fake = Arc::new(
        Fake::default()
            .with("watch", watched(false))
            .with("live popout", popout())
            .with("live full", live(&[("a", 100), ("b", 101)], Some("2")))
            .with("live 2", live(&[("c", 103)], Some("3")))
            .status("live 3", 503),
    );
    let OnlineChat::Live(chat) = opened(&fake) else {
        panic!("not live");
    };
    let sent = || fake.sent().len();
    let now = Instant::now();
    let first = chat.last(None, 100);
    assert_eq!((first.from, ids(&first.messages)), (0, vec!["a", "b"]));
    assert_eq!(first.messages[1].at, 1_000);
    assert_eq!(sent(), 3);

    chat.poll(now + Duration::from_secs(11));
    let next = chat.after(first.to, 100);
    assert_eq!((next.from, ids(&next.messages)), (first.to, vec!["c"]));
    assert_eq!(sent(), 4);
    // A failed request keeps its token and what is held.
    chat.poll(now + Duration::from_secs(22));
    chat.poll(now + Duration::from_secs(23));
    assert_eq!(sent(), 5);
    assert_eq!(chat.last(None, 2).messages.len(), 2);
    assert_eq!(ids(&chat.last(Some(1), 100).messages), ["a"]);

    // After a long pause the view opens again, and what it repeats shows once.
    chat.poll(now + Duration::from_secs(300));
    assert_eq!(sent(), 7);
    assert!(matches!(fake.sent()[5], Request::LivePopout { .. }));
    assert_eq!(ids(&chat.last(None, 100).messages), ["a", "b", "c"]);
}

#[test]
fn stops_once_the_broadcast_shows_no_chat() {
    let over = format!(
        "<script>var ytInitialData = {};</script>",
        json!({ "contents": {} })
    );
    let fake = Arc::new(
        Fake::default()
            .with("watch", watched(false))
            .with("live popout", over.clone()),
    );
    assert!(
        OnlineChat::open_with(sender(&fake), "video")
            .unwrap()
            .is_none()
    );

    let fake = Arc::new(
        Fake::default()
            .with("watch", watched(false))
            .with("live popout", popout())
            .with("live full", live(&[("a", 100)], None)),
    );
    let OnlineChat::Live(chat) = opened(&fake) else {
        panic!("not live");
    };
    fake.serve("live popout", over);
    let now = Instant::now();
    for step in 1..10 {
        chat.poll(now + Duration::from_secs(step * 100));
    }
    assert_eq!(fake.sent().len(), 3 + 3);
    assert_eq!(ids(&chat.last(None, 10).messages), ["a"]);
}

#[test]
fn has_none_where_a_signed_out_viewer_sees_none() {
    for page in [members_only_page(), watch_page(&json!({}))] {
        let fake = Arc::new(Fake::default().with("watch", page));
        assert!(
            OnlineChat::open_with(sender(&fake), "video")
                .unwrap()
                .is_none()
        );
        assert_eq!(fake.sent().len(), 1);
    }
}

#[test]
fn sends_nothing_once_the_page_left() {
    let fake = Arc::new(Fake::default().with("watch", watched(true)));
    let sender = sender(&fake);
    sender.cancel.cancel();
    assert!(OnlineChat::open_with(sender, "video").is_err());
    assert_eq!(fake.sent(), []);
}
