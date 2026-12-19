//! Synthetic InnerTube responses only. Never commit real comment JSON.

use std::collections::HashMap;
use std::sync::Mutex;

use jiff::Timestamp;
use serde_json::{Value, json};

use super::*;
use crate::archive::music::SourceState;
use crate::archive::{Archive, Channel, Item, ItemId, SourceId};
use crate::index::Workspace;
use crate::queue::setlists::{Outcome, read_and_save};

const VIDEO: &str = "vid00000001";

fn at(minutes: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + minutes * 60).unwrap()
}

/// `count` timed song lines, starting at `from`.
fn list(from: u32, count: u32) -> String {
    (from..from + count)
        .map(|n| format!("{}:{:02}:00 Song {n} / Artist {n}", n / 60, n % 60))
        .collect::<Vec<_>>()
        .join("\n")
}

fn watch_page(status: &str, chapters: Option<&[(u64, &str)]>, comments: Option<&str>) -> String {
    let mut data = json!({
        "contents": { "twoColumnWatchNextResults": { "results": { "results": { "contents": [
            { "videoPrimaryInfoRenderer": {} },
        ]}}}},
    });
    if let Some(token) = comments {
        data["contents"]["twoColumnWatchNextResults"]["results"]["results"]["contents"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "itemSectionRenderer": {
                "sectionIdentifier": "comment-item-section",
                "contents": [{ "continuationItemRenderer": {
                    "continuationEndpoint": { "continuationCommand": { "token": token } },
                }}],
            }}));
    }
    if let Some(chapters) = chapters {
        let chapters: Vec<Value> = chapters
            .iter()
            .map(|(ms, title)| {
                json!({ "chapterRenderer": {
                    "title": { "simpleText": title }, "timeRangeStartMillis": ms,
                }})
            })
            .collect();
        data["playerOverlays"] = markers(chapters);
    }
    html(&json!({ "playabilityStatus": { "status": status } }), &data)
}

/// Player overlays holding a `DESCRIPTION_CHAPTERS` list with these entries.
fn markers(chapters: Vec<Value>) -> Value {
    json!({ "playerOverlayRenderer": { "decoratedPlayerBarRenderer": {
        "decoratedPlayerBarRenderer": { "playerBar": { "multiMarkersPlayerBarRenderer": {
            "visibleOnLoad": { "key": "DESCRIPTION_CHAPTERS" },
            "markersMap": [{ "key": "DESCRIPTION_CHAPTERS", "value": { "chapters": chapters } }],
        }}},
    }}})
}

fn html(player: &Value, data: &Value) -> String {
    format!(
        "<html><script>var ytInitialPlayerResponse = {player};</script>\
         <script>var ytInitialData = {data};</script></html>"
    )
}

#[derive(Clone)]
struct Posted {
    id: &'static str,
    text: String,
    channel: &'static str,
    uploader: bool,
    pinned: bool,
    replies: Option<&'static str>,
    /// UTF-16 start and length of attachment runs.
    runs: Vec<(usize, usize)>,
}

fn posted(id: &'static str, text: String) -> Posted {
    Posted {
        id,
        text,
        channel: "UCviewer",
        uploader: false,
        pinned: false,
        replies: None,
        runs: Vec::new(),
    }
}

fn entity(comment: &Posted) -> Value {
    let runs: Vec<Value> = comment
        .runs
        .iter()
        .map(|(start, length)| json!({ "startIndex": start, "length": length, "element": {} }))
        .collect();
    json!({
        "entityKey": format!("key-{}", comment.id),
        "payload": { "commentEntityPayload": {
            "key": format!("key-{}", comment.id),
            "properties": { "commentId": comment.id, "content": {
                "content": comment.text, "attachmentRuns": runs,
            }},
            "author": {
                "displayName": format!("@{}", comment.channel),
                "channelId": comment.channel,
                "isCreator": comment.uploader,
            },
        }},
    })
}

fn view(comment: &Posted) -> Value {
    let mut view = json!({ "commentKey": format!("key-{}", comment.id) });
    if comment.pinned {
        view["pinnedText"] = json!("Pinned by @host");
    }
    view
}

fn more(token: &str) -> Value {
    json!({ "continuationItemRenderer": {
        "button": { "buttonRenderer": { "command": { "continuationCommand": { "token": token } } } },
    }})
}

fn comment_page(threads: &[Posted], next: Option<&str>) -> String {
    let mut items: Vec<Value> = threads
        .iter()
        .map(|thread| {
            let mut renderer = json!({ "commentViewModel": { "commentViewModel": view(thread) } });
            if let Some(token) = thread.replies {
                renderer["replies"] =
                    json!({ "commentRepliesRenderer": { "contents": [more(token)] } });
            }
            json!({ "commentThreadRenderer": renderer })
        })
        .collect();
    items.extend(next.map(more));
    json!({
        "onResponseReceivedEndpoints": [
            { "reloadContinuationItemsCommand": { "continuationItems": [{ "commentsHeaderRenderer": {} }] } },
            { "reloadContinuationItemsCommand": { "continuationItems": items } },
        ],
        "frameworkUpdates": { "entityBatchUpdate": {
            "mutations": threads.iter().map(entity).collect::<Vec<_>>(),
        }},
    })
    .to_string()
}

fn reply_page(replies: &[Posted], next: Option<&str>) -> String {
    let mut items: Vec<Value> = replies
        .iter()
        .map(|reply| json!({ "commentViewModel": view(reply) }))
        .collect();
    items.extend(next.map(more));
    json!({
        "onResponseReceivedEndpoints": [
            { "appendContinuationItemsAction": { "continuationItems": items } },
        ],
        "frameworkUpdates": { "entityBatchUpdate": {
            "mutations": replies.iter().map(entity).collect::<Vec<_>>(),
        }},
    })
    .to_string()
}

#[derive(Default)]
struct Fake {
    pages: HashMap<(Request, Context), Result<String, Refused>>,
    signed_in: bool,
    /// What [`Fetch::expired`] answers.
    renews: bool,
    expired: u32,
    limited: Vec<Context>,
    sent: Vec<(Request, Context)>,
}

impl Fake {
    fn watch(&mut self, page: String) -> &mut Self {
        self.answer(
            Request::Watch {
                video: VIDEO.into(),
            },
            Context::Anonymous,
            Ok(page),
        )
    }

    fn next(&mut self, token: &str, page: String) -> &mut Self {
        self.answer(
            Request::Next {
                continuation: token.into(),
            },
            Context::Anonymous,
            Ok(page),
        )
    }

    fn answer(
        &mut self,
        request: Request,
        context: Context,
        answer: Result<String, Refused>,
    ) -> &mut Self {
        self.pages.insert((request, context), answer);
        self
    }
}

impl Fetch for Fake {
    fn send(&mut self, request: &Request, context: Context) -> Result<String, Refused> {
        self.sent.push((request.clone(), context));
        self.pages
            .get(&(request.clone(), context))
            .or_else(|| self.pages.get(&(request.clone(), Context::Anonymous)))
            .cloned()
            .unwrap_or(Err(Refused::Status(404)))
    }

    fn signed_in(&self) -> bool {
        self.signed_in
    }

    fn expired(&mut self) -> bool {
        self.expired += 1;
        self.renews
    }

    fn limited(&mut self, context: Context) {
        self.limited.push(context);
    }
}

fn run(fake: &mut Fake, first: bool) -> (Result<Collected, Failed>, Stats) {
    let mut stats = Stats::default();
    let result = collect(VIDEO, first, Context::Anonymous, fake, at(0), &mut stats);
    (result, stats)
}

fn seen(collected: &Collected) -> Vec<(String, bool, bool)> {
    collected
        .observations
        .iter()
        .filter_map(|observation| match observation {
            Observation::Seen {
                snapshot,
                pinned,
                uploader,
            } => Some((snapshot.id.clone(), *pinned, *uploader)),
            Observation::ChaptersAbsent => None,
        })
        .collect()
}

fn first_comment(collected: &Collected) -> &Snapshot {
    collected
        .observations
        .iter()
        .find_map(|observation| match observation {
            Observation::Seen { snapshot, .. } if snapshot.kind == SourceKind::Comment => {
                Some(snapshot)
            }
            _ => None,
        })
        .expect("a comment")
}

fn absent(collected: &Collected) -> bool {
    collected
        .observations
        .iter()
        .any(|observation| matches!(observation, Observation::ChaptersAbsent))
}

#[test]
fn the_title_suggests_singing_after_folding() {
    for title in [
        "【歌枠】夜の",
        "ＫＡＲＡＯＫＥ night",
        "노래 방송 🎤",
        "Singing stream",
        "ｶﾗｵｹ",
    ] {
        assert!(suggests_singing(title), "{title}");
    }
    assert!(!suggests_singing("雑談 / chatting"));
}

#[test]
fn song_chapters_and_a_pinned_list_need_only_the_first_page() {
    let mut fake = Fake::default();
    let chapters = [
        (0, "Opening"),
        (60_000, "Song A"),
        (240_000, "Song B"),
        (3_725_000, "Song C"),
    ];
    fake.watch(watch_page("OK", Some(&chapters), Some("c1")));
    let mut pinned = posted("pinned", list(1, 3));
    pinned.pinned = true;
    let short = posted("short", "0:10 hi\n0:20 there".into());
    fake.next("c1", comment_page(&[pinned, short], Some("c2")));
    let (result, stats) = run(&mut fake, true);
    let collected = result.unwrap();
    assert!(collected.high);
    assert_eq!(
        seen(&collected),
        [
            ("chapters".into(), false, false),
            ("pinned".into(), true, false)
        ]
    );
    let Observation::Seen { snapshot, .. } = &collected.observations[0] else {
        panic!("chapters first");
    };
    assert_eq!(
        snapshot.text,
        "0:00:00 Opening\n0:01:00 Song A\n0:04:00 Song B\n1:02:05 Song C"
    );
    assert_eq!((stats.requests, stats.pages, stats.extra_pages), (2, 1, 0));
}

#[test]
fn chapters_with_fewer_than_three_songs_are_absent() {
    let mut fake = Fake::default();
    let chapters = [
        (0, "START"),
        (180_000, "雑談"),
        (360_000, "END"),
        (540_000, "曲"),
    ];
    fake.watch(watch_page("OK", Some(&chapters), None));
    let collected = run(&mut fake, true).0.unwrap();
    assert!(absent(&collected) && !collected.high);
    assert!(seen(&collected).is_empty());
}

#[test]
fn a_failed_chapter_read_proves_nothing() {
    let mut fake = Fake::default();
    // The page lacks the watch results, so it cannot show that chapters are gone.
    fake.watch(html(
        &json!({ "playabilityStatus": { "status": "OK" } }),
        &json!({}),
    ));
    let collected = run(&mut fake, true).0.unwrap();
    assert!(collected.observations.is_empty());
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, None));
    assert!(absent(&run(&mut fake, true).0.unwrap()));
}

#[test]
fn a_chapter_that_fails_to_parse_proves_nothing() {
    let song = |ms: u64, title: &str| json!({ "chapterRenderer": { "title": { "simpleText": title }, "timeRangeStartMillis": ms }});
    let no_renderer = json!({ "otherRenderer": { "title": { "simpleText": "Song C" } } });
    let no_time = json!({ "chapterRenderer": { "title": { "simpleText": "Song C" } } });
    for broken in [no_renderer, no_time] {
        let mut data = json!({
            "contents": { "twoColumnWatchNextResults": { "results": { "results": {
                "contents": [{ "videoPrimaryInfoRenderer": {} }],
            }}}},
        });
        data["playerOverlays"] = markers(vec![
            song(60_000, "Song A"),
            song(240_000, "Song B"),
            broken,
        ]);
        let mut fake = Fake::default();
        fake.watch(html(
            &json!({ "playabilityStatus": { "status": "OK" } }),
            &data,
        ));
        let collected = run(&mut fake, true).0.unwrap();
        assert!(collected.observations.is_empty(), "{data}");
    }
    // A marker without its list is incomplete too.
    let mut data = json!({
        "contents": { "twoColumnWatchNextResults": { "results": { "results": {
            "contents": [{ "videoPrimaryInfoRenderer": {} }],
        }}}},
    });
    data["playerOverlays"] = markers(Vec::new());
    data["playerOverlays"]["playerOverlayRenderer"]["decoratedPlayerBarRenderer"]["decoratedPlayerBarRenderer"]
        ["playerBar"]["multiMarkersPlayerBarRenderer"]["markersMap"][0]["value"] = json!({});
    let mut fake = Fake::default();
    fake.watch(html(
        &json!({ "playabilityStatus": { "status": "OK" } }),
        &data,
    ));
    assert!(run(&mut fake, true).0.unwrap().observations.is_empty());
}

#[test]
fn the_first_collection_reads_at_most_four_more_pages() {
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, Some("p1")));
    let ids = ["a", "b", "c", "d", "e", "f"];
    for (n, id) in ids.iter().enumerate() {
        let next = format!("p{}", n + 2);
        fake.next(
            &format!("p{}", n + 1),
            comment_page(&[posted(id, list(1, 4))], Some(&next)),
        );
    }
    let (result, stats) = run(&mut fake, true);
    let collected = result.unwrap();
    assert_eq!(seen(&collected).len(), 5);
    assert_eq!(
        (stats.pages, stats.extra_pages, stats.extra_found),
        (5, 4, false)
    );
    assert_eq!(stats.requests, 6);
    // A recheck stops at page one.
    let (result, stats) = run(&mut fake, false);
    assert_eq!(seen(&result.unwrap()).len(), 1);
    assert_eq!((stats.pages, stats.extra_pages), (1, 0));
}

#[test]
fn extra_pages_stop_after_the_first_that_qualifies() {
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, Some("p1")));
    fake.next("p1", comment_page(&[posted("a", list(1, 4))], Some("p2")));
    fake.next("p2", comment_page(&[posted("b", list(1, 5))], Some("p3")));
    let (result, stats) = run(&mut fake, true);
    assert_eq!(seen(&result.unwrap()).len(), 2);
    assert_eq!(
        (stats.pages, stats.extra_pages, stats.extra_found),
        (2, 1, true)
    );
    // An uploader's list is high confidence too.
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, Some("p1")));
    let mut own = posted("own", list(1, 3));
    own.uploader = true;
    fake.next("p1", comment_page(&[own], Some("p2")));
    let (result, stats) = run(&mut fake, true);
    assert!(result.unwrap().high);
    assert_eq!(stats.pages, 1);
}

#[test]
fn only_the_authors_replies_continue_a_list() {
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, Some("p1")));
    let mut top = posted("top", list(1, 3));
    top.channel = "UCauthor";
    top.replies = Some("r1");
    let mut chatter = posted("chat", "nice".into());
    chatter.replies = Some("never");
    fake.next("p1", comment_page(&[top, chatter], None));
    let mut first = posted("r-a", format!(":_hello:{}", list(4, 2)));
    first.channel = "UCauthor";
    first.runs = vec![(0, 8)];
    let other = posted("r-b", list(10, 3));
    let mut last = posted("r-c", "0:07:00 Song 7 ‼".into());
    last.channel = "UCauthor";
    last.runs = vec![(15, 1)];
    fake.next("r1", reply_page(&[first, other], Some("r2")));
    fake.next("r2", reply_page(&[last], None));
    let (result, stats) = run(&mut fake, true);
    let collected = result.unwrap();
    let snapshot = first_comment(&collected);
    let top = list(1, 3);
    assert_eq!(
        snapshot.text,
        format!("{top}\n:_hello:{}\n0:07:00 Song 7 ‼", list(4, 2))
    );
    let offset = top.encode_utf16().count() + 1;
    let later = offset + format!(":_hello:{}\n", list(4, 2)).encode_utf16().count() + 15;
    assert_eq!(
        snapshot.stamps,
        [
            Stamp {
                start: offset,
                end: offset + 8
            },
            Stamp {
                start: later,
                end: later + 1
            }
        ]
    );
    assert_eq!(stats.reply_pages, 2);
    assert!(!fake.sent.iter().any(|(request, _)| {
        *request
            == Request::Next {
                continuation: "never".into(),
            }
    }));
}

#[test]
fn a_repeated_reply_continuation_fails_the_check() {
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, Some("p1")));
    let mut top = posted("top", list(1, 3));
    top.replies = Some("r1");
    fake.next("p1", comment_page(&[top], None));
    fake.next("r1", reply_page(&[], Some("r1")));
    let (result, _) = run(&mut fake, true);
    assert!(matches!(result, Err(Failed::Unreadable(_))));
}

#[test]
fn a_restricted_video_uses_the_account_only_when_required() {
    let restricted = html(
        &json!({ "playabilityStatus": { "status": "LOGIN_REQUIRED",
            "errorScreen": { "playerLegacyDesktopYpcOfferRenderer": {} } } }),
        &json!({}),
    );
    let mut fake = Fake::default();
    fake.watch(restricted.clone());
    assert_eq!(run(&mut fake, true).0.err(), Some(Failed::SignInRequired));
    let mut fake = Fake {
        signed_in: true,
        ..Fake::default()
    };
    fake.watch(restricted);
    fake.answer(
        Request::Watch {
            video: VIDEO.into(),
        },
        Context::SignedIn,
        Ok(watch_page("OK", None, Some("p1"))),
    );
    fake.next("p1", comment_page(&[posted("a", list(1, 5))], None));
    let (result, stats) = run(&mut fake, true);
    assert!(result.is_ok());
    assert!(stats.signed_in);
    let contexts: Vec<Context> = fake.sent.iter().map(|(_, context)| *context).collect();
    assert_eq!(
        contexts,
        [Context::Anonymous, Context::SignedIn, Context::SignedIn]
    );
    // A failure after the switch still reports the context it ended in.
    fake.answer(
        Request::Next {
            continuation: "p1".into(),
        },
        Context::SignedIn,
        Err(Refused::Limited(None)),
    );
    let (result, stats) = run(&mut fake, true);
    assert_eq!(result.err(), Some(Failed::Limited(None)));
    assert!(stats.signed_in);
    assert_eq!(stats.requests, 2, "a backed-off context sends nothing");
}

#[test]
fn expired_cookies_tell_the_account_and_retry_once() {
    let logged_out = html(
        &json!({ "playabilityStatus": { "status": "OK" } }),
        &json!({ "responseContext": { "mainAppWebResponseContext": { "loggedOut": true } } }),
    );
    for renews in [false, true] {
        let mut fake = Fake {
            signed_in: true,
            renews,
            ..Fake::default()
        };
        fake.watch(logged_out.clone());
        let mut stats = Stats::default();
        let result = collect(
            VIDEO,
            false,
            Context::SignedIn,
            &mut fake,
            at(0),
            &mut stats,
        );
        assert_eq!(result.err(), Some(Failed::Expired));
        assert_eq!(fake.expired, 1);
        assert_eq!(stats.requests, if renews { 2 } else { 1 });
    }
    let mut fake = Fake {
        signed_in: true,
        renews: true,
        ..Fake::default()
    };
    fake.watch(watch_page("OK", None, None));
    fake.answer(
        Request::Watch {
            video: VIDEO.into(),
        },
        Context::SignedIn,
        Err(Refused::Status(401)),
    );
    let mut stats = Stats::default();
    let result = collect(
        VIDEO,
        false,
        Context::SignedIn,
        &mut fake,
        at(0),
        &mut stats,
    );
    assert_eq!(result.err(), Some(Failed::Expired));
    assert_eq!((fake.expired, stats.requests), (1, 2));
}

#[test]
fn a_bot_check_backs_off_the_context_and_a_signed_out_comment_page_expires() {
    let bot = html(
        &json!({ "playabilityStatus": { "status": "LOGIN_REQUIRED",
            "reason": "Sign in to confirm you're not a bot" } }),
        &json!({}),
    );
    let mut fake = Fake::default();
    fake.watch(bot);
    assert_eq!(run(&mut fake, true).0.err(), Some(Failed::Limited(None)));
    assert_eq!(fake.limited, [Context::Anonymous]);

    let mut fake = Fake {
        signed_in: true,
        ..Fake::default()
    };
    fake.watch(watch_page("OK", None, Some("p1")));
    let mut page: Value =
        serde_json::from_str(&comment_page(&[posted("a", list(1, 5))], None)).unwrap();
    page["responseContext"] = json!({ "mainAppWebResponseContext": { "loggedOut": true } });
    fake.answer(
        Request::Next {
            continuation: "p1".into(),
        },
        Context::SignedIn,
        Ok(page.to_string()),
    );
    let mut stats = Stats::default();
    let result = collect(
        VIDEO,
        false,
        Context::SignedIn,
        &mut fake,
        at(0),
        &mut stats,
    );
    assert_eq!(result.err(), Some(Failed::Expired));
    assert_eq!(fake.expired, 1);
}

#[test]
fn a_private_video_is_unavailable_and_a_limit_stops_the_check() {
    let mut fake = Fake::default();
    fake.watch(watch_page("ERROR", None, None));
    assert_eq!(run(&mut fake, true).0.err(), Some(Failed::Unavailable));
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, Some("p1")));
    fake.answer(
        Request::Next {
            continuation: "p1".into(),
        },
        Context::Anonymous,
        Err(Refused::Limited(Some(429))),
    );
    let (result, stats) = run(&mut fake, true);
    assert_eq!(result.err(), Some(Failed::Limited(Some(429))));
    assert_eq!(stats.requests, 2);
}

#[test]
fn stamps_keep_every_span_and_parsing_keeps_marks() {
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, Some("p1")));
    let text = format!("{}\n0:05:00 Song 5 ‼ :_wave:", list(1, 3));
    let units = text.encode_utf16().count();
    let mut comment = posted("a", text);
    comment.runs = vec![(units - 7, 7), (units - 9, 1)];
    fake.next("p1", comment_page(&[comment], None));
    let collected = run(&mut fake, true).0.unwrap();
    let snapshot = first_comment(&collected);
    assert_eq!(
        snapshot.stamps,
        [
            Stamp {
                start: units - 9,
                end: units - 8
            },
            Stamp {
                start: units - 7,
                end: units
            }
        ]
    );
    let last = parse(&snapshot.text, &snapshot.stamps, SourceKind::Comment)
        .pop()
        .unwrap();
    assert_eq!(last.body.trim(), "Song 5 ‼");
}

struct Saved {
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
    item: ItemId,
    /// Last, so the open Archive and Workspace close before the folder is removed.
    _dir: tempfile::TempDir,
}

fn saved() -> Saved {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let channel = Channel::new("Channel", vec![]);
    let _ = archive.create_channel(&channel, &mut workspace).unwrap();
    let item = Item::new("【歌枠】", Some(SourceId::youtube(VIDEO)));
    let _ = archive
        .create_item(channel.id(), &item, None, &[], &mut workspace)
        .unwrap();
    Saved {
        archive: Mutex::new(archive),
        workspace: Mutex::new(workspace),
        item: item.id(),
        _dir: dir,
    }
}

impl Saved {
    fn check(&self, fake: &mut Fake, minutes: i64) -> Outcome {
        let mut stats = Stats::default();
        let (outcome, _) = read_and_save(
            &self.archive,
            &self.workspace,
            self.item,
            false,
            Context::Anonymous,
            fake,
            at(minutes),
            &mut stats,
        );
        outcome
    }

    /// Each source's latest text and whether it is still listed as present.
    fn sources(&self) -> Vec<(String, String, bool)> {
        let archive = self.archive.lock().unwrap();
        let Some(sources) = archive.catalog().music.sources.get(&self.item) else {
            return Vec::new();
        };
        sources
            .sources()
            .iter()
            .map(|SourceState { latest, absent, .. }| {
                let snapshot = &sources.snapshots()[latest];
                (snapshot.id.clone(), snapshot.text.clone(), !absent)
            })
            .collect()
    }

    fn snapshots(&self) -> usize {
        let archive = self.archive.lock().unwrap();
        archive.catalog().music.sources[&self.item]
            .snapshots()
            .len()
    }
}

#[test]
fn a_displaced_comment_stays_and_a_changed_pinned_list_keeps_its_old_text() {
    let saved = saved();
    let mut pinned = posted("pinned", list(1, 3));
    pinned.pinned = true;
    let mut fake = Fake::default();
    fake.watch(watch_page(
        "OK",
        Some(&[(0, "A"), (60_000, "B"), (120_000, "C")]),
        Some("p1"),
    ));
    fake.next(
        "p1",
        comment_page(&[pinned.clone(), posted("viewer", list(1, 4))], None),
    );
    assert_eq!(saved.check(&mut fake, 10), Outcome::Done { high: true });
    // Newer popular comments push the viewer's list off the page, the pinned list changes, and
    // a chapter read fails.
    pinned.text = list(1, 6);
    let mut fake = Fake::default();
    fake.watch(html(
        &json!({ "playabilityStatus": { "status": "OK" } }),
        &json!({}),
    ));
    let mut fake_comments = Fake::default();
    fake_comments.watch(watch_page("OK", None, Some("p1")));
    fake_comments.next(
        "p1",
        comment_page(&[pinned, posted("other", "great".into())], None),
    );
    assert_eq!(saved.check(&mut fake, 30), Outcome::Done { high: false });
    assert!(
        saved.sources()[0].2,
        "a failed read keeps the chapters present"
    );
    assert_eq!(
        saved.check(&mut fake_comments, 60),
        Outcome::Done { high: true }
    );
    assert_eq!(
        saved.sources(),
        [
            (
                "chapters".into(),
                "0:00:00 A\n0:01:00 B\n0:02:00 C".into(),
                false
            ),
            ("pinned".into(), list(1, 6), true),
            ("viewer".into(), list(1, 4), true),
        ]
    );
    assert_eq!(saved.snapshots(), 4);
}

#[test]
fn a_throttled_check_saves_nothing() {
    let saved = saved();
    let mut fake = Fake::default();
    fake.watch(watch_page("OK", None, Some("p1")));
    fake.answer(
        Request::Next {
            continuation: "p1".into(),
        },
        Context::Anonymous,
        Err(Refused::Limited(Some(403))),
    );
    assert_eq!(
        saved.check(&mut fake, 10),
        Outcome::Failed(Failed::Limited(Some(403)))
    );
    assert!(saved.sources().is_empty());
}
