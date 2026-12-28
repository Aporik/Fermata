//! The monitor against a fake YouTube, a fake signed-in session, and a fake clock.

use std::sync::Arc;

use jiff::SignedDuration;
use serde_json::{Value, json};

use super::*;
use crate::channels::{self, HomeList};
use crate::discovery::Class;
use crate::youtube::account::{Answer, Innertube};
use crate::youtube::catalog::{NotFound, Request, Throttled, TransportError};

/// A channel whose listings the test changes between steps.
#[derive(Default)]
struct FakeYoutube {
    /// Video IDs with exact times, newest first.
    feed: Vec<(&'static str, &'static str)>,
    /// The members feed, like `feed`. `None` answers HTTP 404, as for a channel without a
    /// membership program.
    members: Option<Vec<(&'static str, &'static str)>>,
    /// Video IDs with relative dates.
    videos: Vec<(&'static str, &'static str)>,
    /// Video IDs with a badge and a metadata line.
    live: Vec<(&'static str, &'static str, &'static str)>,
    /// InnerTube requests to refuse with HTTP 429.
    throttle: usize,
    /// Feed requests to refuse with HTTP 429.
    throttle_rss: usize,
    /// Refuses the InnerTube request after the next Videos tab, such as a sweep's next page.
    throttle_after_videos: bool,
    /// Members feed requests to fail with HTTP 503.
    members_unavailable: usize,
    /// Watch pages by video ID. Another video answers HTTP 404.
    watch: std::collections::HashMap<String, String>,
    /// Anonymous Posts tab pages: page 0 is first page, page 1.. are continuations.
    posts_pages: Vec<Vec<(&'static str, &'static str)>>,
    /// Optional image URL attached to anonymous fake posts.
    posts_image_url: Option<&'static str>,
    /// Post image fetches to refuse with HTTP 429.
    throttle_images: usize,
    sent: Vec<Request>,
}

impl Transport for FakeYoutube {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        self.sent.push(request.clone());
        let throttle = match request {
            Request::Rss { .. } => &mut self.throttle_rss,
            _ => &mut self.throttle,
        };
        if *throttle > 0 {
            *throttle -= 1;
            return Err(Throttled(429).into());
        }
        if matches!(
            request,
            Request::BrowseFirst {
                tab: Tab::Videos,
                ..
            }
        ) && mem::take(&mut self.throttle_after_videos)
        {
            self.throttle = 1;
        }
        Ok(match request {
            Request::Rss {
                feed: Feed::Uploads,
                ..
            } => feed(&self.feed),
            Request::Rss {
                feed: Feed::Members,
                ..
            } if self.members_unavailable > 0 => {
                self.members_unavailable -= 1;
                return Err(ureq::Error::StatusCode(503).into());
            }
            Request::Rss {
                feed: Feed::Members,
                ..
            } => match &self.members {
                Some(members) => feed(members),
                None => return Err(NotFound.into()),
            },
            Request::BrowseFirst { tab, .. } => {
                let items: Vec<Value> = match tab {
                    Tab::Videos => self
                        .videos
                        .iter()
                        .map(|(id, ago)| lockup(id, "10:00", ago))
                        .collect(),
                    Tab::Shorts => Vec::new(),
                    Tab::Live => self
                        .live
                        .iter()
                        .map(|(id, badge, meta)| lockup(id, badge, meta))
                        .collect(),
                };
                let path = match tab {
                    Tab::Videos => "videos",
                    Tab::Shorts => "shorts",
                    Tab::Live => "streams",
                };
                json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {
                    "selected": true,
                    "endpoint": {"commandMetadata": {"webCommandMetadata": {"url": format!("/@fake/{path}")}}},
                    "content": {"richGridRenderer": {"contents": items}}
                }}]}}})
                .to_string()
            }
            Request::BrowseNext { .. } => return Err("the fake lists one page".into()),
            Request::Playlist { .. } | Request::Members { .. } | Request::MembersNext { .. } => {
                return Err("the members listing is signed in".into());
            }
            Request::Watch { video } => match self.watch.get(video) {
                Some(page) => page.clone(),
                None => return Err(NotFound.into()),
            },
            Request::PostsFirst { .. } => {
                posts_page_json(&self.posts_pages, 0, false, self.posts_image_url)
            }
            Request::PostsNext { token } => {
                let page: usize = token
                    .strip_prefix("posts-")
                    .expect("fake posts token")
                    .parse()
                    .unwrap();
                posts_page_json(&self.posts_pages, page, false, self.posts_image_url)
            }
        })
    }

    fn fetch_image(&mut self, _url: &str) -> Result<Vec<u8>, ImageError> {
        if self.throttle_images > 0 {
            self.throttle_images -= 1;
            return Err(ImageError::Limited(429));
        }
        Ok(b"\xff\xd8\xff\xe0fake-jpeg".to_vec())
    }
}

/// The signed-in account, and the members-only playlist that YouTube shows it.
#[derive(Default)]
struct FakeSession {
    signed_in: bool,
    /// The account cannot see the playlist, as when it has no membership.
    refused: bool,
    /// Pages of video IDs with relative dates, newest first.
    pages: Vec<Vec<(&'static str, &'static str)>>,
    /// Signed-in Posts tab pages: `(post_id, body, members_only)`.
    posts_pages: Vec<Vec<(&'static str, &'static str, bool)>>,
    /// The page whose next request to refuse, and the HTTP status to refuse it with.
    refuse_page: Option<(usize, u16)>,
    /// Signed-in Posts requests to refuse with HTTP 429.
    throttle_posts: usize,
    /// Specific signed-in Posts page index to refuse once with HTTP 429.
    throttle_posts_page: Option<usize>,
    /// Each request's body.
    sent: Vec<Value>,
}

impl Innertube for Mutex<FakeSession> {
    fn signed_in(&self) -> bool {
        lock(self).signed_in
    }

    fn browse(&self, body: Value) -> Answer {
        let mut session = lock(self);
        if !session.signed_in {
            return Answer::SignedOut;
        }
        session.sent.push(body.clone());
        let is_posts_first =
            body.get("params").and_then(Value::as_str) == Some(crate::youtube::posts::PARAMS);
        let posts_next = body
            .get("continuation")
            .and_then(Value::as_str)
            .and_then(|t| t.strip_prefix("sposts-"))
            .and_then(|n| n.parse::<usize>().ok());
        if is_posts_first || posts_next.is_some() {
            let page = posts_next.unwrap_or(0);
            if session.throttle_posts_page == Some(page) {
                session.throttle_posts_page = None;
                return Answer::Http(429, String::new());
            }
            if session.throttle_posts > 0 {
                session.throttle_posts -= 1;
                return Answer::Http(429, String::new());
            }
            return Answer::Http(200, signed_posts_page_json(&session.posts_pages, page));
        }
        if session.refused {
            let alert = json!({"alerts": [{"alertRenderer": {"type": "ERROR",
                "text": {"runs": [{"text": "This playlist does not exist."}]}}}]});
            return Answer::Http(200, alert.to_string());
        }
        let page = match body["continuation"].as_str() {
            None => {
                assert_eq!(body["browseId"], "VLUUMOfakefakefakefakefake00");
                0
            }
            Some(token) => token.strip_prefix("members-").unwrap().parse().unwrap(),
        };
        if let Some((_, status)) = session.refuse_page.filter(|(refused, _)| *refused == page) {
            session.refuse_page = None;
            return Answer::Http(status, String::new());
        }
        // The lockup layout that YouTube shows a member.
        let mut items: Vec<Value> = session.pages[page]
            .iter()
            .map(|(id, ago)| {
                lockup(id, "10:00", &format!("5 views • {ago}"))["richItemRenderer"]["content"]
                    .clone()
            })
            .collect();
        if page + 1 < session.pages.len() {
            items.push(
                json!({"continuationItemRenderer": {"continuationEndpoint": {
                    "continuationCommand": {"token": format!("members-{}", page + 1)}
                }}}),
            );
        }
        let response = if page == 0 {
            json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {
                "content": {"sectionListRenderer": {"contents": [{"itemSectionRenderer": {
                    "contents": items
                }}]}}
            }}]}}})
        } else {
            json!({"onResponseReceivedActions": [{"appendContinuationItemsAction": {
                "continuationItems": items
            }}]})
        };
        Answer::Http(200, response.to_string())
    }
}

fn lockup(id: &str, badge: &str, meta: &str) -> Value {
    json!({"richItemRenderer": {"content": {"lockupViewModel": {
        "contentId": id,
        "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
        "contentImage": {"thumbnailViewModel": {"overlays": [{"thumbnailBottomOverlayViewModel": {
            "badges": [{"thumbnailBadgeViewModel": {"text": badge}}]
        }}]}},
        "metadata": {"lockupMetadataViewModel": {
            "title": {"content": id},
            "metadata": {"contentMetadataViewModel": {"metadataRows": [
                {"metadataParts": [{"text": {"content": meta}}]}
            ]}}
        }}
    }}}})
}

fn feed(entries: &[(&str, &str)]) -> String {
    let entries: String = entries
        .iter()
        .map(|(id, at)| {
            format!(
                "<entry><yt:videoId>{id}</yt:videoId><title>{id}</title>\
                 <published>{at}</published></entry>"
            )
        })
        .collect();
    format!(
        r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:yt="http://www.youtube.com/xml/schemas/2015">{entries}</feed>"#
    )
}

fn start() -> Timestamp {
    "2030-01-01T00:00:00Z".parse().unwrap()
}

fn hours(n: i64) -> SignedDuration {
    SignedDuration::from_hours(n)
}

struct Harness {
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
    backoff: Mutex<Backoff>,
    youtube: FakeYoutube,
    session: Arc<Mutex<FakeSession>>,
    signed: SignedIn,
    monitor: Monitor,
    now: Timestamp,
    /// When each request was sent, and its category.
    sent: Vec<(Timestamp, &'static str)>,
    /// Each batch of new items, and whether a recent scan of its source ended in that step.
    found: Vec<(Vec<ItemId>, bool)>,
    /// The channel of each item whose date or broadcast state a watch page changed.
    dated: Vec<ChannelId>,
    /// Each failed request or Workspace write.
    errors: Vec<String>,
    /// Each step of a members listing: its requests, and the backoff it left.
    listed: Vec<(u32, Option<Timestamp>)>,
    /// Last, so the files inside close before it goes.
    _dir: tempfile::TempDir,
}

impl Harness {
    /// A channel subscribed at [`start`], whose first full scan has not run.
    fn new(youtube: FakeYoutube) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        channels::register_youtube_channel(
            &mut archive,
            &mut workspace,
            SourceId::youtube("UCfakefakefakefakefake00"),
            "Fake",
            start(),
        )
        .unwrap();
        let session = Arc::new(Mutex::new(FakeSession::default()));
        Self {
            _dir: dir,
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            backoff: Mutex::default(),
            youtube,
            signed: SignedIn::new(session.clone()),
            session,
            monitor: Monitor::new(Mode::Foreground),
            now: start(),
            sent: Vec::new(),
            found: Vec::new(),
            dated: Vec::new(),
            errors: Vec::new(),
            listed: Vec::new(),
        }
    }

    fn run(&mut self, until: Timestamp) {
        while self.now < until {
            let before = self.youtube.sent.len();
            let signed = lock(&self.session).sent.len();
            let next = self.monitor.step(
                self.now,
                &mut self.youtube,
                &self.archive,
                &self.workspace,
                &self.backoff,
                &self.signed,
                |_| Some(()),
            );
            for request in &self.youtube.sent[before..] {
                self.sent.push((self.now, request.category()));
            }
            for req in &lock(&self.session).sent[signed..] {
                let is_posts = req.get("params").and_then(Value::as_str)
                    == Some(crate::youtube::posts::PARAMS)
                    || req
                        .get("continuation")
                        .and_then(Value::as_str)
                        .is_some_and(|t| t.starts_with("sposts-"));
                self.sent.push((
                    self.now,
                    if is_posts {
                        "posts_members"
                    } else {
                        "members_scan"
                    },
                ));
            }
            self.dated.extend(next.dated);
            if let Some(error) = next.error {
                self.errors.push(error.to_string());
            }
            if let Some(ran) = next
                .ran
                .as_ref()
                .filter(|ran| matches!(ran.task, Task::Members { .. }))
            {
                self.listed.push((ran.requests, ran.backoff_until));
            }
            if !next.found.is_empty() {
                let recent = next.ran.and_then(|ran| {
                    let source = ran.task.source().unwrap();
                    lock(&self.workspace).source_recent_at(source).unwrap()
                });
                self.found.push((next.found, recent == Some(self.now)));
            }
            match next.wake {
                Some(at) => self.now = self.now.max(at),
                None => break,
            }
        }
    }

    fn class(&self, video: &str) -> Option<Class> {
        let archive = lock(&self.archive);
        let item = archive
            .catalog()
            .item_by_source(&SourceId::youtube(video))?;
        lock(&self.workspace)
            .discovery(item)
            .unwrap()
            .map(|discovery| discovery.class)
    }

    fn item(&self, video: &str) -> ItemId {
        lock(&self.archive)
            .catalog()
            .item_by_source(&SourceId::youtube(video))
            .unwrap()
    }

    /// How many requests of `category` were sent since the `from`th request.
    fn sent(&self, from: usize, category: &str) -> usize {
        self.youtube.sent[from..]
            .iter()
            .filter(|request| request.category() == category)
            .count()
    }

    fn browsed(&self, from: usize) -> usize {
        self.youtube.sent[from..]
            .iter()
            .filter(|request| {
                matches!(
                    request,
                    Request::BrowseFirst {
                        tab: Tab::Videos,
                        ..
                    }
                )
            })
            .count()
    }
}

fn subscribed_channel() -> FakeYoutube {
    FakeYoutube {
        feed: vec![("old1", "2029-06-01T00:00:00Z")],
        videos: vec![("old1", "7 months ago")],
        live: vec![("frame1", "Upcoming", "Scheduled for 3/14/30, 10:00 PM")],
        ..FakeYoutube::default()
    }
}

#[test]
fn items_are_new_by_publication_and_airing_never_by_late_discovery() {
    let mut harness = Harness::new(subscribed_channel());
    // An upload lands while the first full scan runs.
    harness
        .youtube
        .feed
        .insert(0, ("during", "2030-01-01T00:00:10Z"));
    harness.run(start() + hours(1));
    assert!(
        lock(&harness.workspace)
            .is_source_scanned(&SourceId::youtube("UCfakefakefakefakefake00"))
            .unwrap()
    );
    assert_eq!(harness.class("old1"), Some(Class::Baseline));
    assert_eq!(harness.class("frame1"), Some(Class::Baseline));
    assert_eq!(harness.class("during"), Some(Class::New));

    harness
        .youtube
        .feed
        .insert(0, ("upload", "2030-01-01T01:30:00Z"));
    harness
        .youtube
        .live
        .insert(0, ("surprise", "LIVE", "120 watching"));
    harness.youtube.videos.push(("older", "3 years ago"));
    harness.run(start() + hours(26));
    assert_eq!(harness.class("upload"), Some(Class::New));
    assert_eq!(harness.class("surprise"), Some(Class::New));
    // The daily recent scan finds an old video, which stays old.
    assert_eq!(harness.class("older"), Some(Class::Seen));
    assert_eq!(harness.class("frame1"), Some(Class::Baseline));
}

#[test]
fn a_day_of_polling_stays_within_the_foreground_budget() {
    // Each hour, 12 Live polls count against the InnerTube cap, and 4 polls of each feed, even a
    // missing one, do not. The daily recent scan lists the three tabs.
    for members in [None, Some(Vec::new())] {
        let mut harness = Harness::new(FakeYoutube {
            members,
            ..subscribed_channel()
        });
        harness.run(start() + hours(25));
        let day = |category: &str| {
            harness
                .sent
                .iter()
                .filter(|(at, sent)| *at >= start() + hours(1) && *sent == category)
                .count()
        };
        assert!((96..=97).contains(&day("rss")), "{}", day("rss"));
        assert!(
            (96..=97).contains(&day("rss_members")),
            "{}",
            day("rss_members")
        );
        let innertube = day("browse-first");
        assert!((288..=292).contains(&innertube), "{innertube}");
        for hour in 0..25 {
            let from = start() + hours(hour);
            let count = harness
                .sent
                .iter()
                .filter(|(at, sent)| {
                    *at >= from && *at < from + hours(1) && !sent.starts_with("rss")
                })
                .count();
            assert!(count <= 120, "hour {hour}: {count}");
        }
    }
}

#[test]
fn in_the_tray_a_live_probe_goes_30_seconds_after_the_monitor_which_goes_60_after_it() {
    let after = |seconds| start() + SignedDuration::from_secs(seconds);
    let pacer = Arc::new(Pacer::new(Mode::Tray));
    let mut harness = Harness::new(subscribed_channel());
    harness.monitor = Monitor::with_pacer(pacer.clone());
    harness.run(after(30));
    let looked = std::cell::Cell::new(false);
    assert!(pacer.take(&|| after(30), &|| looked.replace(true)));
    harness.run(after(91));
    let innertube: Vec<_> = (harness.sent.iter())
        .filter(|(_, category)| !category.starts_with("rss"))
        .map(|(at, _)| *at)
        .collect();
    assert_eq!(innertube, [after(0), after(90)]);
}

#[test]
fn rss_and_innertube_back_off_alone() {
    let mut harness = Harness::new(FakeYoutube {
        members: Some(vec![("member1", "2029-12-01T00:00:00Z")]),
        ..subscribed_channel()
    });
    harness.run(start() + hours(1));
    for limited in ["innertube", "rss"] {
        if limited == "rss" {
            harness.youtube.throttle_rss = 2;
        } else {
            harness.youtube.throttle = 2;
        }
        let from = harness.sent.len();
        let until = harness.now + hours(2);
        harness.run(until);
        let times = |feeds: bool| -> Vec<Timestamp> {
            harness.sent[from..]
                .iter()
                .filter(|(_, sent)| sent.starts_with("rss") == feeds)
                .map(|(at, _)| *at)
                .collect()
        };
        let (refused, other, every) = if limited == "rss" {
            (times(true), times(false), Mode::Foreground.live_every())
        } else {
            (times(false), times(true), SignedDuration::from_mins(15))
        };
        // Refused, then refused again after 15 minutes, then sent 30 minutes later.
        assert_eq!(
            refused[1],
            refused[0] + SignedDuration::from_mins(15),
            "{limited}"
        );
        assert_eq!(
            refused[2],
            refused[0] + SignedDuration::from_mins(45),
            "{limited}"
        );
        // The other context kept its rate.
        let gap = other
            .windows(2)
            .map(|pair| pair[0].duration_until(pair[1]))
            .max()
            .unwrap();
        assert!(
            gap <= every + SignedDuration::from_mins(1),
            "{limited} {gap:?}"
        );
    }
    assert_eq!(*lock(&harness.backoff), Backoff::default());
    assert_eq!(harness.monitor.rss, Backoff::default());
}

#[test]
fn a_restart_polls_once_and_sweeps_only_when_the_feed_has_a_gap() {
    let mut harness = Harness::new(subscribed_channel());
    harness.run(start() + hours(1));

    // Two days later, a fresh monitor polls each source once and the feed still overlaps.
    harness.monitor = Monitor::new(Mode::Foreground);
    harness.now = start() + hours(49);
    let from = harness.youtube.sent.len();
    harness.run(start() + hours(49) + SignedDuration::from_mins(2));
    // The Live tab and both feeds.
    assert_eq!(harness.youtube.sent.len() - from, 3);
    assert_eq!(harness.browsed(from), 0);

    // Twenty uploads while closed push every known ID out of the feed.
    harness.youtube.feed = (0..20)
        .map(|n| {
            let id: &'static str = Box::leak(format!("gap{n}").into_boxed_str());
            (id, "2030-01-03T00:00:00Z")
        })
        .collect();
    harness.monitor = Monitor::new(Mode::Foreground);
    harness.now = start() + hours(60);
    let from = harness.youtube.sent.len();
    harness.run(start() + hours(60) + SignedDuration::from_mins(5));
    assert_eq!(harness.browsed(from), 1);
    assert_eq!(harness.class("gap0"), Some(Class::New));
}

#[test]
fn a_rule_registered_during_the_first_scan_runs_one_new_item_once() {
    use crate::queue::{self, NoAccount, Origin, Purpose};
    use crate::rules::{Action, Condition, Rule, RuleId};
    use crate::youtube::download::Quality;

    let mut harness = Harness::new(subscribed_channel());
    let channel = lock(&harness.workspace).subscribed_channels().unwrap();
    let channel = *channel.first().unwrap();
    harness.run(start() + SignedDuration::from_secs(40));
    assert!(
        !lock(&harness.workspace)
            .is_source_scanned(&SourceId::youtube("UCfakefakefakefakefake00"))
            .unwrap()
    );

    let mut rules = vec![
        Rule {
            id: RuleId(0),
            condition: Condition {
                words: vec!["upload".into()],
                ..Condition::default()
            },
            action: Action::Save(Quality::Audio),
        },
        Rule {
            id: RuleId(0),
            condition: Condition::default(),
            action: Action::Save(Quality::Best),
        },
    ];
    lock(&harness.workspace)
        .set_rules(channel, &mut rules)
        .unwrap();
    harness
        .youtube
        .feed
        .insert(0, ("upload", "2030-01-01T00:01:00Z"));
    harness.run(start() + hours(26));

    let job = |harness: &Harness, video: &str| {
        let item = lock(&harness.archive)
            .catalog()
            .item_by_source(&SourceId::youtube(video))
            .unwrap();
        lock(&harness.workspace).job(item, Purpose::Media).unwrap()
    };
    assert_eq!(job(&harness, "old1"), None);
    assert_eq!(job(&harness, "frame1"), None);
    let queued = job(&harness, "upload").unwrap();
    assert_eq!(queued.origin, Origin::Rule(rules[0].id));
    assert_eq!(queued.quality, Quality::Audio);

    let backoff = Mutex::new(Backoff::default());
    let mut runs = 0;
    let mut run = |workspace: &Mutex<Workspace>, now: Timestamp| {
        queue::run_next(
            workspace,
            &backoff,
            &backoff,
            &NoAccount,
            &[],
            || now,
            |_| {
                runs += 1;
                Some((queue::Outcome::Done, queue::Context::Anonymous))
            },
        )
        .unwrap()
    };
    assert!(matches!(
        run(&harness.workspace, harness.now),
        queue::Next::Ran(_)
    ));

    // After a restart the item is found again and stays done.
    harness.monitor = Monitor::new(Mode::Foreground);
    harness.now = start() + hours(50);
    harness.run(start() + hours(51));
    assert!(matches!(
        run(&harness.workspace, harness.now),
        queue::Next::Idle
    ));
    assert_eq!(runs, 1);
    assert_eq!(job(&harness, "upload").unwrap().round, 1);
}

#[test]
fn a_broadcast_that_starts_is_recorded_however_long_ago_its_item_was_listed() {
    use crate::queue::{self, Failure, Origin, Purpose, State};
    use crate::rules::{Action, BatchId, Condition, Rule, RuleId};
    use crate::youtube::download::Quality;

    // The feed lists a waiting room without a schedule, and no tab does until it airs.
    let mut harness = Harness::new(FakeYoutube {
        feed: ["old room", "batched", "aired"]
            .map(|room| (room, "2029-12-20T00:00:00Z"))
            .to_vec(),
        live: vec![
            ("on air", "LIVE", "120 watching"),
            ("planned", "Upcoming", "Scheduled for 1/1/30, 3:00 AM"),
            ("over", "1:00:00", "Streamed 2 days ago"),
        ],
        ..subscribed_channel()
    });
    let channel = *lock(&harness.workspace)
        .subscribed_channels()
        .unwrap()
        .first()
        .unwrap();
    let mut rules = vec![Rule {
        id: RuleId(0),
        condition: Condition::default(),
        action: Action::Save(Quality::Best),
    }];
    lock(&harness.workspace)
        .set_rules(channel, &mut rules)
        .unwrap();
    harness.run(start() + hours(1));
    for room in ["given up", "cancelled", "hidden"] {
        harness
            .youtube
            .feed
            .insert(0, (room, "2030-01-01T01:01:00Z"));
    }
    harness.run(start() + hours(2));

    let job = |harness: &Harness, video: &str, purpose| {
        lock(&harness.workspace)
            .job(harness.item(video), purpose)
            .unwrap()
    };
    for video in ["old room", "on air", "planned", "over"] {
        assert_eq!(harness.class(video), Some(Class::Baseline), "{video}");
        assert_eq!(job(&harness, video, Purpose::Media), None, "{video}");
    }
    {
        // The save that waited for the stream ran out of its 7 days.
        let mut given_up = job(&harness, "given up", Purpose::Media).unwrap();
        given_up.state = State::Ended;
        given_up.failure = Some(Failure::NotReady);
        let [cancelled, hidden, batched, aired] =
            ["cancelled", "hidden", "batched", "aired"].map(|video| harness.item(video));
        let mut archive = lock(&harness.archive);
        let mut workspace = lock(&harness.workspace);
        workspace.put_job(&mut given_up).unwrap();
        queue::cancel(&mut workspace, cancelled, Purpose::Media).unwrap();
        let (quality, origin) = (Quality::Best, Origin::Batch(BatchId(1)));
        let (now, media) = (harness.now, Purpose::Media);
        queue::enqueue(&mut workspace, batched, media, quality, origin, now).unwrap();
        archive.keep_started(aired, now, &mut workspace).unwrap();
        let _saved = archive
            .edit_user_work(hidden, harness.now, &mut workspace, |work| {
                work.hidden = true;
            })
            .unwrap();
    }

    harness.found.clear();
    harness.youtube.live = vec![
        ("on air", "LIVE", "120 watching"),
        ("planned", "LIVE", "120 watching"),
        // YouTube can list a stream as live after it ended.
        ("over", "LIVE", "120 watching"),
        ("aired", "LIVE", "120 watching"),
        ("batched", "LIVE", "120 watching"),
        ("old room", "LIVE", "120 watching"),
        ("given up", "LIVE", "120 watching"),
        ("cancelled", "LIVE", "120 watching"),
        ("hidden", "LIVE", "120 watching"),
    ];
    harness.run(start() + hours(4));

    for video in ["planned", "old room", "given up", "hidden", "batched"] {
        let record = job(&harness, video, Purpose::Record).expect(video);
        assert_eq!(record.origin, Origin::Rule(rules[0].id), "{video}");
        assert_eq!(record.state, State::Waiting, "{video}");
        assert_eq!(harness.class(video), Some(Class::New), "{video}");
        let held = record.is_held(&lock(&harness.workspace).hidden().unwrap());
        assert_eq!(held, video == "hidden", "{video}");
    }
    for video in ["on air", "over", "aired", "cancelled"] {
        assert_eq!(job(&harness, video, Purpose::Record), None, "{video}");
    }
    // The recording replaces the save that gave up, and a batch keeps its own.
    assert_eq!(job(&harness, "given up", Purpose::Media), None);
    let batched = job(&harness, "batched", Purpose::Media).unwrap();
    assert_eq!(batched.state, State::Waiting);
    assert_eq!(harness.class("on air"), Some(Class::Baseline));
    assert_eq!(harness.class("over"), Some(Class::Baseline));
    assert_eq!(harness.class("aired"), Some(Class::Baseline));
    // Each is announced once, and those that were new before are not announced again.
    let mut found: Vec<_> = harness.found.iter().flat_map(|(items, _)| items).collect();
    found.sort();
    let mut started = ["planned", "old room", "batched"].map(|video| harness.item(video));
    started.sort();
    assert_eq!(found, started.iter().collect::<Vec<_>>());
}

#[test]
fn a_step_that_queues_a_job_returns_before_it_sends_a_request() {
    use crate::queue::Purpose;
    use crate::rules::{Action, Condition, Rule, RuleId};
    use crate::youtube::download::Quality;

    let mut harness = Harness::new(subscribed_channel());
    let channel = lock(&harness.workspace).subscribed_channels().unwrap();
    let mut rules = vec![Rule {
        id: RuleId(0),
        condition: Condition::default(),
        action: Action::Save(Quality::Best),
    }];
    lock(&harness.workspace)
        .set_rules(*channel.first().unwrap(), &mut rules)
        .unwrap();
    harness.run(start() + hours(1));
    (harness.youtube.live).insert(0, ("stream", "LIVE", "12 watching"));
    let mut queued = Vec::new();
    for _ in 0..200 {
        let before = harness.youtube.sent.len();
        let stepped = harness.monitor.step(
            harness.now,
            &mut harness.youtube,
            &harness.archive,
            &harness.workspace,
            &harness.backoff,
            &harness.signed,
            |_| Some(()),
        );
        if !stepped.queued.is_empty() {
            assert_eq!(harness.youtube.sent.len(), before);
            assert_eq!(stepped.wake, Some(harness.now));
            queued = stepped.queued;
            break;
        }
        harness.now = harness.now.max(stepped.wake.unwrap());
    }
    let queued: Vec<_> = queued.iter().map(|job| (job.item, job.purpose)).collect();
    assert_eq!(queued, [(harness.item("stream"), Purpose::Record)]);
    // The next step goes on with what was due.
    let before = harness.youtube.sent.len();
    harness.run(harness.now + SignedDuration::from_mins(15));
    assert!(harness.youtube.sent.len() > before);
}

#[test]
fn each_poll_and_each_whole_sweep_announces_its_new_items_once() {
    let mut harness = Harness::new(subscribed_channel());
    harness
        .youtube
        .feed
        .insert(0, ("during", "2030-01-01T00:00:10Z"));
    harness.run(start() + hours(1));
    assert_eq!(harness.found, [(vec![harness.item("during")], false)]);

    harness.found.clear();
    harness.youtube.feed.splice(
        0..0,
        [
            ("second", "2030-01-01T01:20:00Z"),
            ("first", "2030-01-01T01:10:00Z"),
        ],
    );
    harness.run(start() + hours(2));
    let (second, first) = (harness.item("second"), harness.item("first"));
    assert_eq!(harness.found, [(vec![second, first], false)]);

    // Only the daily recent scan lists this one. It announces after its last tab, not its first.
    harness.found.clear();
    harness.youtube.videos.insert(0, ("fresh", "1 hour ago"));
    harness.run(start() + hours(26));
    assert_eq!(harness.found, [(vec![harness.item("fresh")], true)]);

    // A sweep that YouTube limits after its first page resumes later, and still announces once.
    harness.found.clear();
    harness.youtube.videos.insert(0, ("limited", "1 hour ago"));
    harness.youtube.throttle_after_videos = true;
    harness.run(start() + hours(52));
    assert!(!harness.youtube.throttle_after_videos);
    assert_eq!(harness.found, [(vec![harness.item("limited")], true)]);
}

#[test]
fn the_feed_lists_new_items_newest_first_across_their_dates() {
    let mut harness = Harness::new(subscribed_channel());
    harness
        .youtube
        .feed
        .insert(0, ("during", "2030-01-01T00:00:10Z"));
    harness.run(start() + hours(1));
    harness
        .youtube
        .feed
        .insert(0, ("upload", "2030-01-01T03:00:00Z"));
    harness
        .youtube
        .live
        .insert(0, ("surprise", "LIVE", "120 watching"));
    harness
        .youtube
        .live
        .push(("past", "1:02:03", "Streamed 2 days ago"));
    harness.youtube.videos.push(("older", "3 years ago"));
    harness.run(start() + hours(26));

    let feed = channels::home_list(
        &lock(&harness.archive),
        &lock(&harness.workspace),
        HomeList::New,
    )
    .unwrap();
    let rows: Vec<_> = feed
        .iter()
        .map(|row| (row.item.title.as_str(), row.item.airing))
        .collect();
    // The undated live stream counts from when a poll first listed it, just after the first hour.
    assert_eq!(
        rows,
        [
            ("upload", None),
            ("surprise", Some(channels::Airing::Live)),
            ("during", None),
        ]
    );
    assert!(feed.iter().all(|row| row.channel_name == "Fake"));

    // The channel shows the same state as the feed.
    let detail = channels::channel_detail(
        &lock(&harness.archive),
        &lock(&harness.workspace),
        feed[0].channel,
    )
    .unwrap();
    let airing = |title: &str| {
        (detail.items.iter())
            .find(|item| item.title == title)
            .map(|item| item.airing)
    };
    assert_eq!(airing("surprise"), Some(Some(channels::Airing::Live)));
    assert_eq!(airing("older"), Some(None));

    // Only a stream, live or past, can have a chat replay to save.
    let broadcast = |title: &str| {
        (detail.items.iter())
            .find(|item| item.title == title)
            .map(|item| item.tab == Tab::Live)
    };
    assert_eq!(broadcast("surprise"), Some(true));
    assert_eq!(broadcast("past"), Some(true));
    assert_eq!(broadcast("older"), Some(false));
    let upload = feed.iter().find(|row| row.item.title == "upload").unwrap();
    assert_eq!(upload.item.tab, Tab::Videos);
}

#[test]
fn a_stream_goes_by_its_schedule_then_its_start_over_its_feed_time() {
    use crate::archive::Published;
    use crate::live::{Airing, BroadcastTime, Status};

    let at = |text: &str| -> Timestamp { text.parse().unwrap() };
    let mut harness = Harness::new(subscribed_channel());
    harness.run(start() + hours(1));
    // The feed dates a stream by when it was set up, hours before it airs.
    harness
        .youtube
        .feed
        .insert(0, ("upload", "2030-01-01T03:00:00Z"));
    harness
        .youtube
        .feed
        .insert(0, ("stream", "2030-01-01T01:30:00Z"));
    harness
        .youtube
        .live
        .insert(0, ("stream", "Upcoming", "Scheduled for 1/1/30, 6:00 AM"));
    harness.run(start() + hours(2));
    let dated = |harness: &Harness| {
        let archive = lock(&harness.archive);
        let workspace = lock(&harness.workspace);
        let feed: Vec<_> = (channels::home_list(&archive, &workspace, HomeList::New)
            .unwrap()
            .into_iter())
        .map(|row| (row.item.title, row.item.published))
        .collect();
        let channel = archive
            .catalog()
            .channel_by_source(&SourceId::youtube("UCfakefakefakefakefake00"));
        let grid: Vec<_> = (channels::channel_detail(&archive, &workspace, channel.unwrap())
            .unwrap()
            .items
            .into_iter())
        .map(|item| (item.title, item.published))
        .filter(|(title, _)| feed.iter().any(|(listed, _)| listed == title))
        .collect();
        assert_eq!(grid, feed, "the channel dates and orders as the feed does");
        feed
    };
    let exact = |text| Some(Published::Exact { at: at(text) });
    assert_eq!(
        dated(&harness),
        [
            ("stream".to_owned(), exact("2030-01-01T06:00:00Z")),
            ("upload".to_owned(), exact("2030-01-01T03:00:00Z")),
        ]
    );

    // It goes live late, after another upload.
    harness
        .youtube
        .feed
        .insert(0, ("later", "2030-01-01T06:10:00Z"));
    harness.youtube.live[0] = ("stream", "LIVE", "12 watching");
    harness.run(start() + hours(7));
    assert_eq!(
        dated(&harness),
        [
            ("later".to_owned(), exact("2030-01-01T06:10:00Z")),
            ("stream".to_owned(), exact("2030-01-01T06:00:00Z")),
            ("upload".to_owned(), exact("2030-01-01T03:00:00Z")),
        ]
    );
    // A probe of its watch page gives its start, which outranks its schedule.
    let live = Status::Live(Airing {
        start: Some(at("2030-01-01T06:14:31Z")),
        ..Airing::default()
    });
    let item = harness.item("stream");
    let started = |harness: &Harness, at: Timestamp| {
        let mut archive = lock(&harness.archive);
        archive.keep_started(item, at, &mut lock(&harness.workspace))
    };
    let Some(BroadcastTime::Started(first)) = live.broadcast_time() else {
        panic!("a live probe gives a start");
    };
    assert_eq!(started(&harness, first).unwrap(), first);
    harness.run(start() + hours(8));
    let by_start = [
        ("stream".to_owned(), exact("2030-01-01T06:14:31Z")),
        ("later".to_owned(), exact("2030-01-01T06:10:00Z")),
        ("upload".to_owned(), exact("2030-01-01T03:00:00Z")),
    ];
    assert_eq!(dated(&harness), by_start);
    // A later probe that disagrees leaves the start the record keeps.
    let later = at("2030-01-01T06:20:00Z");
    assert_eq!(started(&harness, later).unwrap(), first);
    assert_eq!(
        lock(&harness.archive).catalog().items[&item]
            .record
            .started(),
        Some(first)
    );
    assert_eq!(dated(&harness), by_start);

    // A new Workspace on the restored Archive dates the stream by its start, offline.
    let Harness {
        archive,
        workspace,
        _dir: dir,
        ..
    } = harness;
    // Close both before the folder is removed at the end of the test.
    drop((archive, workspace));
    let mut archive = Archive::open(dir.path().join("archive")).unwrap();
    let mut workspace = Workspace::open(dir.path().join("restored.db")).unwrap();
    archive.reindex(&mut workspace).unwrap();
    let channel = (archive.catalog())
        .channel_by_source(&SourceId::youtube("UCfakefakefakefakefake00"))
        .unwrap();
    let grid: Vec<_> = (channels::channel_detail(&archive, &workspace, channel)
        .unwrap()
        .items
        .into_iter())
    .map(|item| (item.title, item.published))
    .filter(|(title, _)| by_start.iter().any(|(listed, _)| listed == title))
    .collect();
    assert_eq!(grid, by_start);
}

#[test]
fn members_only_uploads_are_found_at_registration_and_by_polls() {
    let mut harness = Harness::new(FakeYoutube {
        members: Some(vec![("member1", "2029-12-01T00:00:00Z")]),
        ..subscribed_channel()
    });
    harness.run(start() + hours(1));
    assert_eq!(harness.class("member1"), Some(Class::Baseline));

    let from = harness.youtube.sent.len();
    harness
        .youtube
        .members
        .as_mut()
        .unwrap()
        .insert(0, ("member2", "2030-01-01T01:10:00Z"));
    harness.run(start() + hours(2));
    assert_eq!(harness.class("member2"), Some(Class::New));
    assert_eq!(harness.found, [(vec![harness.item("member2")], false)]);
    // The members feed overlapped its checkpoint, so nothing else was listed.
    assert_eq!(harness.browsed(from), 0);
    assert!(harness.errors.is_empty(), "{:?}", harness.errors);
}

#[test]
fn a_channel_without_a_members_feed_neither_fails_nor_sweeps_and_polls_it_as_usual() {
    let mut harness = Harness::new(subscribed_channel());
    harness.run(start() + hours(1));
    // Only the first full scan listed the tabs.
    assert_eq!(harness.browsed(0), 1);
    assert!(harness.errors.is_empty(), "{:?}", harness.errors);

    let from = harness.youtube.sent.len();
    harness.run(start() + hours(25));
    // Every 15 minutes, and the daily recent scan lists the tabs once.
    assert!((96..=97).contains(&harness.sent(from, "rss_members")));
    assert!((96..=97).contains(&harness.sent(from, "rss")));
    assert_eq!(harness.browsed(from), 1);
    assert!(harness.errors.is_empty(), "{:?}", harness.errors);
}

#[test]
fn a_gap_in_the_members_feed_sweeps_and_a_vanished_feed_sweeps_once() {
    let mut harness = Harness::new(FakeYoutube {
        members: Some(vec![("member1", "2029-12-01T00:00:00Z")]),
        ..subscribed_channel()
    });
    harness.run(start() + hours(1));

    // Twenty members-only uploads push every known ID out of the members feed.
    harness.youtube.members = Some(
        (0..20)
            .map(|n| {
                let id: &'static str = Box::leak(format!("mgap{n}").into_boxed_str());
                (id, "2030-01-01T01:00:00Z")
            })
            .collect(),
    );
    let from = harness.youtube.sent.len();
    harness.run(start() + hours(2));
    assert_eq!(harness.browsed(from), 1);
    assert_eq!(harness.class("mgap0"), Some(Class::New));

    // The channel ends its membership program. Its known feed is gone, so the tabs are listed
    // once, and after that the missing feed is normal.
    harness.youtube.members = None;
    let from = harness.youtube.sent.len();
    harness.run(start() + hours(4));
    assert_eq!(harness.browsed(from), 1);
    assert!(harness.errors.is_empty(), "{:?}", harness.errors);
}

impl Harness {
    /// Steps until a poll of the Live tab runs, and returns it with the time it started.
    fn next_live_poll(&mut self) -> (Timestamp, Ran) {
        loop {
            let stepped = self.monitor.step(
                self.now,
                &mut self.youtube,
                &self.archive,
                &self.workspace,
                &self.backoff,
                &self.signed,
                |_| Some(()),
            );
            let started = self.now;
            self.now = self.now.max(stepped.wake.expect("a source is watched"));
            if let Some(ran) = stepped.ran
                && matches!(
                    ran.task,
                    Task::Poll {
                        poll: Poll::Live,
                        ..
                    }
                )
            {
                return (started, ran);
            }
        }
    }
}

/// A subscribed channel with a members feed, and a signed-in member whose playlist has `pages`.
fn signed_in_member(pages: Vec<Vec<(&'static str, &'static str)>>) -> Harness {
    let harness = Harness::new(FakeYoutube {
        members: Some(vec![("member1", "2029-12-01T00:00:00Z")]),
        ..subscribed_channel()
    });
    {
        let mut session = lock(&harness.session);
        session.signed_in = true;
        session.pages = pages;
    }
    harness
}

#[test]
fn a_full_scan_lists_every_members_only_upload_and_only_a_batch_queues_old_ones() {
    use crate::queue::Purpose;
    use crate::rules::{self, Action, Condition, Rule, RuleId};
    use crate::youtube::download::Quality;

    let mut harness = signed_in_member(vec![
        vec![("member1", "1 month ago"), ("member0", "3 months ago")],
        vec![("archived", "2 years ago")],
    ]);
    let channel = *lock(&harness.workspace)
        .subscribed_channels()
        .unwrap()
        .first()
        .unwrap();
    let mut save_all = vec![Rule {
        id: RuleId(0),
        condition: Condition::default(),
        action: Action::Save(Quality::Best),
    }];
    lock(&harness.workspace)
        .set_rules(channel, &mut save_all)
        .unwrap();
    harness.run(start() + hours(1));

    // The full scan of the tabs, then both pages of the playlist.
    assert_eq!(lock(&harness.session).sent.len(), 2);
    assert!(harness.errors.is_empty(), "{:?}", harness.errors);
    assert_eq!(harness.class("member1"), Some(Class::Baseline));
    assert_eq!(harness.class("member0"), Some(Class::Seen));
    assert_eq!(harness.class("archived"), Some(Class::Seen));
    let job = |harness: &Harness, video| {
        lock(&harness.workspace)
            .job(harness.item(video), Purpose::Media)
            .unwrap()
    };
    for video in ["member1", "member0", "archived"] {
        assert_eq!(job(&harness, video), None, "{video}");
    }
    // Polls never list the playlist.
    harness.run(start() + hours(5));
    assert_eq!(lock(&harness.session).sent.len(), 2);

    let (batch, _) = rules::start_batch(
        &lock(&harness.archive),
        &mut lock(&harness.workspace),
        channel,
        Condition::default(),
        Quality::Best,
        None,
        harness.now,
    )
    .unwrap()
    .unwrap();
    for video in ["member0", "archived"] {
        assert!(batch.items.contains(&harness.item(video)), "{video}");
    }
}

#[test]
fn a_poll_reports_its_request_and_the_items_it_saw_first_or_changed() {
    use crate::youtube::catalog::Broadcast;

    let mut harness = Harness::new(subscribed_channel());
    harness.run(start() + hours(1));
    harness.youtube.live = vec![
        ("next", "Upcoming", "Scheduled for 3/15/30, 10:00 PM"),
        ("frame1", "LIVE", "12 watching"),
    ];
    let (started, ran) = harness.next_live_poll();
    assert_eq!(ran.requests, 1);
    assert!(ran.due <= started);
    let seen: Vec<_> = ran
        .page
        .unwrap()
        .sightings
        .into_iter()
        .map(|seen| (seen.title, seen.recorded.before, seen.recorded.broadcast))
        .collect();
    let upcoming = |at: &str| Broadcast::Upcoming {
        scheduled: Some(at.parse().unwrap()),
    };
    assert_eq!(
        seen,
        [
            (
                "next".to_owned(),
                None,
                Some(upcoming("2030-03-15T22:00:00Z"))
            ),
            (
                "frame1".to_owned(),
                Some((Class::Baseline, Some(upcoming("2030-03-14T22:00:00Z")))),
                Some(Broadcast::Live)
            ),
        ]
    );
    // Nothing changed since.
    let (_, ran) = harness.next_live_poll();
    assert!(ran.page.unwrap().sightings.is_empty());
}

#[test]
fn a_failing_members_feed_lists_members_signed_in() {
    let mut harness = signed_in_member(vec![vec![("member1", "1 month ago")]]);
    harness.run(start() + hours(1));
    assert_eq!(lock(&harness.session).sent.len(), 1);

    lock(&harness.session).pages[0].insert(0, ("hidden", "1 day ago"));
    harness.youtube.members_unavailable = 1;
    harness.run(start() + hours(2));
    assert_eq!(lock(&harness.session).sent.len(), 2);
    assert!(harness.class("hidden").is_some());
}

#[test]
fn signed_out_or_without_membership_the_listing_is_skipped_silently() {
    for (signed_in, refused) in [(false, false), (true, true)] {
        let mut harness = signed_in_member(vec![vec![("hidden", "1 day ago")]]);
        {
            let mut session = lock(&harness.session);
            session.signed_in = signed_in;
            session.refused = refused;
        }
        harness.run(start() + hours(2));
        assert_eq!(
            lock(&harness.session).sent.len(),
            usize::from(signed_in),
            "{signed_in}"
        );
        assert_eq!(harness.class("hidden"), None);
        assert!(harness.errors.is_empty(), "{:?}", harness.errors);
        assert_eq!(harness.signed.until(harness.now), None);
    }
}

#[test]
fn a_limited_listing_backs_off_alone_and_resumes_at_its_page_in_the_next_scan() {
    let mut harness = signed_in_member(vec![
        vec![("page1", "1 year ago")],
        vec![("page2", "2 years ago")],
        vec![("page3", "3 years ago")],
    ]);
    lock(&harness.session).refuse_page = Some((1, 429));
    harness.run(start() + hours(1));
    assert_eq!(harness.class("page1"), Some(Class::Seen));
    assert_eq!(harness.class("page2"), None);
    let limited = (harness.sent.iter())
        .rfind(|(_, sent)| *sent == "members_scan")
        .unwrap()
        .0;
    let until = limited + SignedDuration::from_mins(15);
    assert_eq!(harness.signed.until(limited), Some(until));
    // Each step reports its one request, and the limited one the backoff it left.
    assert_eq!(harness.listed, [(1, None), (1, Some(until))]);
    assert_eq!(harness.errors.len(), 1);
    assert!(
        harness.errors[0].contains("HTTP 429"),
        "{:?}",
        harness.errors
    );

    // Anonymous polls go on, and the listing waits for the next scan that lists members.
    let from = harness.sent.len();
    harness.run(start() + hours(3));
    assert_eq!(lock(&harness.session).sent.len(), 2);
    assert_eq!(*lock(&harness.backoff), Backoff::default());
    let live = harness.sent[from..]
        .iter()
        .filter(|(_, sent)| *sent == "browse-first")
        .count();
    assert!(live >= 23, "{live}");

    // Twenty members-only uploads leave a gap in the members feed. Its listing resumes.
    harness.youtube.members = Some(
        (0..20)
            .map(|n| {
                let id: &'static str = Box::leak(format!("mgap{n}").into_boxed_str());
                (id, "2030-01-01T03:30:00Z")
            })
            .collect(),
    );
    harness.run(start() + hours(4));
    let sent = lock(&harness.session).sent.clone();
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[2]["continuation"], "members-1");
    assert_eq!(harness.class("page2"), Some(Class::Seen));
    assert_eq!(harness.class("page3"), Some(Class::Seen));
    assert_eq!(harness.signed.until(harness.now), None);
    assert_eq!(harness.errors.len(), 1, "{:?}", harness.errors);
}

#[test]
fn a_page_that_youtube_rejects_ends_the_listing_without_backing_off_and_the_next_starts_over() {
    let mut harness = signed_in_member(vec![
        vec![("page1", "1 year ago")],
        vec![("page2", "2 years ago")],
    ]);
    lock(&harness.session).refuse_page = Some((1, 400));
    harness.run(start() + hours(1));
    assert_eq!(harness.class("page2"), None);
    assert_eq!(harness.signed.until(harness.now), None);
    assert_eq!(harness.listed, [(1, None), (1, None)]);
    assert_eq!(harness.errors.len(), 1);
    assert!(harness.errors[0].contains("400"), "{:?}", harness.errors);

    // A gap in the members feed lists from the first page again.
    harness.youtube.members = Some(
        (0..20)
            .map(|n| {
                let id: &'static str = Box::leak(format!("mgap{n}").into_boxed_str());
                (id, "2030-01-01T00:30:00Z")
            })
            .collect(),
    );
    harness.run(start() + hours(2));
    let sent = lock(&harness.session).sent.clone();
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[2]["browseId"], "VLUUMOfakefakefakefakefake00");
    assert_eq!(harness.class("page2"), Some(Class::Seen));
    assert_eq!(harness.errors.len(), 1, "{:?}", harness.errors);
}

/// When the stream of [`airing_page`] started.
const AIRED: &str = "2030-01-01T00:30:00Z";

/// The watch page of a stream on air.
fn airing_page() -> String {
    use crate::live::probe::tests::{live, page};

    page(&live(AIRED, true, 2.0))
}

impl Harness {
    fn started(&self, item: ItemId) -> Option<Timestamp> {
        lock(&self.archive).catalog().items[&item].record.started()
    }

    /// When each watch page was read.
    fn watch_reads(&self) -> Vec<Timestamp> {
        (self.sent.iter())
            .filter(|(_, category)| *category == "watch")
            .map(|(at, _)| *at)
            .collect()
    }
}

#[test]
fn a_live_stream_whose_start_is_unknown_has_its_watch_page_read_once() {
    let mut harness = Harness::new(subscribed_channel());
    harness.run(start() + hours(1));
    assert!(harness.watch_reads().is_empty());
    (harness.youtube.live).insert(0, ("stream", "LIVE", "12 watching"));
    (harness.youtube.watch).insert("stream".into(), airing_page());
    harness.run(start() + hours(4));
    assert_eq!(
        harness.started(harness.item("stream")),
        Some(AIRED.parse().unwrap())
    );
    assert_eq!(harness.watch_reads().len(), 1);
}

#[test]
fn a_start_that_could_not_be_read_is_asked_again_after_15_minutes() {
    let mut harness = Harness::new(subscribed_channel());
    (harness.youtube.live).insert(0, ("stream", "LIVE", "12 watching"));
    harness.run(start() + hours(1));
    let reads = harness.watch_reads();
    assert!((3..=4).contains(&reads.len()), "{reads:?}");
    let quarter = SignedDuration::from_mins(15);
    assert!((reads.windows(2)).all(|pair| pair[1] - pair[0] >= quarter));

    (harness.youtube.watch).insert("stream".into(), airing_page());
    harness.run(start() + hours(2));
    assert_eq!(
        harness.started(harness.item("stream")),
        Some(AIRED.parse().unwrap())
    );
    assert_eq!(harness.watch_reads().len(), reads.len() + 1);
}

#[test]
fn a_page_that_ends_a_stream_or_never_gives_its_start_is_read_once() {
    use crate::live::probe::tests::{live, page};

    let post_live = json!({
        "playabilityStatus": {"status": "OK"},
        "videoDetails": {"isPostLiveDvr": true},
    });
    let refused = |status: &str| json!({"playabilityStatus": {"status": status}});
    let station = json!({"playerOverlays": {"playerOverlayRenderer": {
        "liveIndicatorText": {"simpleText": "Station"},
    }}});
    let station = format!(
        "{}<script>var ytInitialData = {station};</script>",
        page(&live(AIRED, true, 2.0))
    );
    for (name, watch, ends) in [
        ("ended", page(&post_live), true),
        ("gone", page(&refused("ERROR")), true),
        ("station", station, false),
        ("sign-in", page(&refused("LOGIN_REQUIRED")), false),
    ] {
        let mut harness = Harness::new(subscribed_channel());
        (harness.youtube.live).insert(0, ("stream", "LIVE", "12 watching"));
        harness.run(start() + hours(1));
        let item = harness.item("stream");
        let broadcast = |harness: &Harness| {
            let discovery = lock(&harness.workspace).discovery(item).unwrap();
            discovery.unwrap().broadcast
        };
        assert_eq!(broadcast(&harness), Some(Broadcast::Live), "{name}");
        assert_eq!(harness.dated, [], "{name}");

        // No Live tab lists the stream again.
        harness.youtube.live.remove(0);
        (harness.youtube.watch).insert("stream".into(), watch);
        let before = harness.watch_reads().len();
        harness.run(start() + hours(3));
        assert_eq!(harness.watch_reads().len() - before, 1, "{name}");
        assert_eq!(broadcast(&harness).is_none(), ends, "{name}");
        let channel = lock(&harness.archive).catalog().items[&item].owner;
        assert_eq!(
            harness.dated,
            Vec::from_iter(ends.then_some(channel)),
            "{name}"
        );
        assert_eq!(harness.started(item), None, "{name}");
    }
}

#[test]
fn a_live_stream_that_is_recorded_or_whose_start_is_known_has_no_watch_page_read() {
    use crate::queue::{self, Origin, Purpose};
    use crate::youtube::download::Quality;

    let mut harness = Harness::new(subscribed_channel());
    for (at, video) in ["recorded", "dated"].into_iter().enumerate() {
        let upcoming = (video, "Upcoming", "Scheduled for 1/1/30, 3:00 AM");
        harness.youtube.live.insert(at, upcoming);
        (harness.youtube.watch).insert(video.into(), airing_page());
    }
    harness.run(start() + hours(1));
    let (recorded, dated) = (harness.item("recorded"), harness.item("dated"));
    queue::enqueue(
        &mut lock(&harness.workspace),
        recorded,
        Purpose::Record,
        Quality::Best,
        Origin::User,
        harness.now,
    )
    .unwrap();
    lock(&harness.archive)
        .keep_started(dated, harness.now, &mut lock(&harness.workspace))
        .unwrap();
    harness.youtube.live[0].1 = "LIVE";
    harness.youtube.live[1].1 = "LIVE";
    harness.run(start() + hours(3));
    assert!(harness.watch_reads().is_empty());
}

#[test]
fn an_ended_streams_watch_page_gives_its_start() {
    use crate::promotion::watch::tests::{page, player};

    let mut harness = Harness::new(FakeYoutube::default());
    let item = harness.ended_stream();
    let mut processed = player("OK", &json!({"lengthSeconds": "600"}), true);
    processed["microformat"] = json!({"playerMicroformatRenderer": {
        "liveBroadcastDetails": {"isLiveNow": false, "startTimestamp": AIRED},
    }});
    (harness.youtube.watch).insert("ended000001".into(), page(&processed, &json!({})));
    harness.run(start() + SignedDuration::from_mins(5));
    assert_eq!(harness.started(item), Some(AIRED.parse().unwrap()));
}

impl Harness {
    /// An item whose recording ended at [`start`] and which promotion watches.
    fn ended_stream(&self) -> ItemId {
        use crate::MediaKind;
        use crate::archive::{Item, Live, Origin, Span};

        let mut archive = lock(&self.archive);
        let mut workspace = lock(&self.workspace);
        let channel = *archive.catalog().channels.keys().next().unwrap();
        let mut record = Item::new("Ended", Some(SourceId::youtube("ended000001")));
        record.live = Some(Live::Provisional);
        let mut staged = archive
            .stage_media(MediaKind::Audio, Origin::Recording)
            .unwrap();
        std::fs::write(staged.path(), "recording").unwrap();
        staged.set_map(vec![Span {
            at: 0.0,
            broadcast: 0.0,
            length: 600.0,
            estimated: false,
        }]);
        let _ = archive
            .create_item(channel, &record, Some(&staged), &[], &mut workspace)
            .unwrap();
        crate::promotion::begin(&archive, &mut workspace, record.id(), start(), start()).unwrap();
        record.id()
    }
}

#[test]
fn an_ended_streams_watch_page_is_read_on_the_innertube_pacer_until_promotion_stops_it() {
    use crate::promotion::watch::tests::{page, player};

    let mut harness = Harness::new(FakeYoutube::default());
    let item = harness.ended_stream();
    let unprocessed = player("OK", &json!({"lengthSeconds": "0"}), false);
    harness
        .youtube
        .watch
        .insert("ended000001".into(), page(&unprocessed, &json!({})));
    harness.run(start() + SignedDuration::from_mins(30));
    let reads: Vec<_> = (harness.sent.iter())
        .filter(|(_, category)| *category == "watch")
        .map(|(at, _)| *at)
        .collect();
    // Every 5 minutes in the first hour, between the channel's own requests.
    assert!((6..=7).contains(&reads.len()), "{reads:?}");
    assert!(
        reads
            .windows(2)
            .all(|pair| pair[1] - pair[0] >= SignedDuration::from_mins(5))
    );
    assert!(harness.errors.is_empty(), "{:?}", harness.errors);

    let processed = player("OK", &json!({"lengthSeconds": "600"}), true);
    harness
        .youtube
        .watch
        .insert("ended000001".into(), page(&processed, &json!({})));
    let before = harness.youtube.sent.len();
    harness.run(start() + SignedDuration::from_mins(60));
    assert_eq!(harness.sent(before, "watch"), 1);
    let progress = lock(&harness.workspace).promotion(item).unwrap().unwrap();
    assert_eq!(progress.save, Some(crate::promotion::Stage::Vod));
    let job = lock(&harness.workspace)
        .job(item, crate::queue::Purpose::Promote)
        .unwrap()
        .unwrap();
    assert_eq!(job.state, crate::queue::State::Waiting);

    // Settled, it is read no more.
    crate::promotion::settle_now(&mut lock(&harness.workspace), item, harness.now).unwrap();
    let before = harness.youtube.sent.len();
    harness.run(start() + hours(3));
    assert_eq!(harness.sent(before, "watch"), 0);
}

fn render_posts_page(
    entries: &[(&str, &str, bool)],
    index: usize,
    next_token: Option<String>,
    image_url: Option<&str>,
) -> String {
    let mut items: Vec<Value> = entries
        .iter()
        .map(|(id, body, members_only)| {
            let mut post = json!({
                "postId": id,
                "contentText": {"runs": [{"text": body}]},
                "publishedTimeText": {"runs": [{"text": "1 hour ago"}]}
            });
            if *members_only {
                post["sponsorsOnlyBadge"] = json!({});
            }
            if let Some(url) = image_url {
                post["backstageAttachment"] =
                    json!({"backstageImageRenderer": {"image": {"thumbnails": [{"url": url}]}}});
            }
            json!({"backstagePostThreadRenderer": {"post": {"backstagePostRenderer": post}}})
        })
        .collect();
    if let Some(token) = next_token {
        items.push(
            json!({"continuationItemRenderer": {"continuationEndpoint": {
                "continuationCommand": {"token": token}
            }}}),
        );
    }
    if index == 0 {
        json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {
            "selected": true,
            "endpoint": {"commandMetadata": {"webCommandMetadata": {"url": "/@fake/posts"}}},
            "content": {"sectionListRenderer": {"contents": [{"itemSectionRenderer": {"contents": items}}]}}
        }}]}}})
        .to_string()
    } else {
        json!({"onResponseReceivedEndpoints": [{"appendContinuationItemsAction": {
            "continuationItems": items
        }}]})
        .to_string()
    }
}

fn posts_page_json(
    pages: &[Vec<(&str, &str)>],
    index: usize,
    signed: bool,
    image_url: Option<&str>,
) -> String {
    let entries: Vec<(&str, &str, bool)> = pages
        .get(index)
        .map(|page| page.iter().map(|(id, body)| (*id, *body, false)).collect())
        .unwrap_or_default();
    let next = (index + 1 < pages.len()).then(|| {
        let prefix = if signed { "sposts" } else { "posts" };
        format!("{prefix}-{}", index + 1)
    });
    render_posts_page(&entries, index, next, image_url)
}

fn signed_posts_page_json(pages: &[Vec<(&str, &str, bool)>], index: usize) -> String {
    let entries = pages.get(index).map(Vec::as_slice).unwrap_or(&[]);
    let next = (index + 1 < pages.len()).then(|| format!("sposts-{}", index + 1));
    render_posts_page(entries, index, next, None)
}

#[test]
fn automatic_post_condition_runs_initial_full_read_6h_polls_and_30d_full_read() {
    use crate::rules::{Action, Condition, Kind, Rule, RuleId};
    use crate::youtube::download::Quality;

    let mut harness = Harness::new(FakeYoutube {
        posts_pages: vec![vec![("p1", "newest")], vec![("p2", "older")]],
        ..subscribed_channel()
    });
    let channel = *lock(&harness.workspace)
        .subscribed_channels()
        .unwrap()
        .first()
        .unwrap();

    // Without a post condition, no Posts requests are sent.
    harness.run(start() + hours(7));
    assert_eq!(harness.sent(0, "posts-first"), 0);
    assert_eq!(harness.sent(0, "posts-next"), 0);

    // Add an automatic Posts rule: initial full read collects both pages right away.
    let mut rules = vec![Rule {
        id: RuleId(0),
        condition: Condition {
            kinds: vec![Kind::Posts],
            ..Condition::default()
        },
        action: Action::Save(Quality::Best),
    }];
    lock(&harness.workspace)
        .set_rules(channel, &mut rules)
        .unwrap();

    let before = harness.youtube.sent.len();
    harness.run(start() + hours(8));
    assert_eq!(harness.sent(before, "posts-first"), 1);
    assert_eq!(harness.sent(before, "posts-next"), 1);
    {
        let archive = lock(&harness.archive);
        assert!(
            archive
                .catalog()
                .post_by_source(&SourceId::youtube("p1"))
                .is_some()
        );
        assert!(
            archive
                .catalog()
                .post_by_source(&SourceId::youtube("p2"))
                .is_some()
        );
    }
    // No members feed -> zero signed-in Posts requests.
    assert!(harness.sent.iter().all(|(_, cat)| *cat != "posts_members"));

    // Over the next 24 hours: ~4 anonymous page-1 polls (every 6 hours), zero continuations.
    let before = harness.youtube.sent.len();
    harness.run(start() + hours(32));
    let polls = harness.sent(before, "posts-first");
    assert!(
        (3..=5).contains(&polls),
        "expected ~4 polls in 24h, got {polls}"
    );
    assert_eq!(harness.sent(before, "posts-next"), 0);

    // Jump to 31 days after the initial full read: a 30-day full sweep runs both pages again.
    harness.now = start() + hours(31 * 24);
    let before = harness.youtube.sent.len();
    harness.run(harness.now + hours(1));
    assert_eq!(harness.sent(before, "posts-first"), 1);
    assert_eq!(harness.sent(before, "posts-next"), 1);

    // Turning the Posts condition off stops Posts reads completely.
    lock(&harness.workspace)
        .set_rules(channel, &mut [])
        .unwrap();
    let before = harness.youtube.sent.len();
    harness.run(harness.now + hours(12));
    assert_eq!(harness.sent(before, "posts-first"), 0);
    assert_eq!(harness.sent(before, "posts-next"), 0);
}

#[test]
fn channel_with_members_feed_polls_posts_signed_in_every_6h_and_backs_off_alone() {
    use crate::archive::post::Audience;
    use crate::rules::{Action, Condition, Kind, Rule, RuleId};
    use crate::youtube::download::Quality;

    let mut harness = Harness::new(FakeYoutube {
        members: Some(vec![("member1", "2029-12-01T00:00:00Z")]),
        posts_pages: vec![vec![("p-pub", "public post")]],
        ..subscribed_channel()
    });
    {
        let mut session = lock(&harness.session);
        session.signed_in = true;
        session.pages = vec![vec![("member1", "1 month ago")]];
        session.posts_pages = vec![vec![
            ("p-mem", "members post", true),
            ("p-pub", "public post", false),
        ]];
    }
    let channel = *lock(&harness.workspace)
        .subscribed_channels()
        .unwrap()
        .first()
        .unwrap();
    let mut rules = vec![Rule {
        id: RuleId(0),
        condition: Condition {
            kinds: vec![Kind::Posts],
            ..Condition::default()
        },
        action: Action::Save(Quality::Best),
    }];
    lock(&harness.workspace)
        .set_rules(channel, &mut rules)
        .unwrap();

    harness.run(start() + hours(1));
    {
        let archive = lock(&harness.archive);
        let mem_id = archive
            .catalog()
            .post_by_source(&SourceId::youtube("p-mem"))
            .unwrap();
        assert_eq!(
            archive.catalog().posts[&mem_id].record.audience,
            Audience::Members
        );
        assert!(
            archive
                .catalog()
                .post_by_source(&SourceId::youtube("p-pub"))
                .is_some()
        );
    }

    // Over 24 hours, both anonymous and signed-in Posts poll every 6 hours (~4 each).
    let before_sent = harness.sent.len();
    harness.run(start() + hours(25));
    let anon = harness.sent[before_sent..]
        .iter()
        .filter(|(_, cat)| *cat == "posts-first")
        .count();
    let signed = harness.sent[before_sent..]
        .iter()
        .filter(|(_, cat)| *cat == "posts_members")
        .count();
    assert!((3..=5).contains(&anon), "anon={anon}");
    assert!((3..=5).contains(&signed), "signed={signed}");

    // Signed-in 429 backs off only signed-in Posts; anonymous Posts keep running on schedule.
    lock(&harness.session).throttle_posts = 1;
    let before_sent = harness.sent.len();
    harness.run(start() + hours(32));
    let anon_during = harness.sent[before_sent..]
        .iter()
        .filter(|(_, cat)| *cat == "posts-first")
        .count();
    let signed_during = harness.sent[before_sent..]
        .iter()
        .filter(|(_, cat)| *cat == "posts_members")
        .count();
    assert!(anon_during >= 1, "anon={anon_during}");
    assert!(signed_during >= 2, "signed={signed_during}");

    // Signing out stops signed-in Posts reads and never removes saved members-only posts.
    lock(&harness.session).signed_in = false;
    let before_sent = harness.sent.len();
    harness.run(start() + hours(45));
    let signed_after = harness.sent[before_sent..]
        .iter()
        .filter(|(_, cat)| *cat == "posts_members")
        .count();
    assert_eq!(signed_after, 0);
    assert!(
        lock(&harness.archive)
            .catalog()
            .post_by_source(&SourceId::youtube("p-mem"))
            .is_some()
    );
}

#[test]
fn image_429_during_posts_poll_preserves_anonymous_backoff() {
    use crate::rules::{Action, Condition, Kind, Rule, RuleId};
    use crate::youtube::download::Quality;

    let mut harness = Harness::new(FakeYoutube {
        posts_pages: vec![vec![("p-img", "photo")]],
        posts_image_url: Some("https://yt3.ggpht.com/img-429=s288"),
        throttle_images: 1,
        ..subscribed_channel()
    });
    let channel = *lock(&harness.workspace)
        .subscribed_channels()
        .unwrap()
        .first()
        .unwrap();
    let mut rules = vec![Rule {
        id: RuleId(0),
        condition: Condition {
            kinds: vec![Kind::Posts],
            ..Condition::default()
        },
        action: Action::Save(Quality::Best),
    }];
    lock(&harness.workspace)
        .set_rules(channel, &mut rules)
        .unwrap();

    // Step until the initial Posts sweep runs and hits 429 on the post's image.
    let mut posts_ran_at = None;
    let limit = start() + hours(1);
    while harness.now < limit {
        let stepped = harness.monitor.step(
            harness.now,
            &mut harness.youtube,
            &harness.archive,
            &harness.workspace,
            &harness.backoff,
            &harness.signed,
            |_| Some(()),
        );
        if let Some(ran) = &stepped.ran
            && matches!(
                ran.task,
                Task::Sweep {
                    sweep: Sweep::Posts,
                    ..
                }
            )
        {
            posts_ran_at = Some((harness.now, ran.backoff_until));
            break;
        }
        harness.now = harness.now.max(stepped.wake.expect("watched"));
    }
    let (ran_at, backoff_until) = posts_ran_at.expect("posts sweep ran");
    assert_eq!(backoff_until, Some(ran_at + SignedDuration::from_mins(15)));
    assert_eq!(
        lock(&harness.backoff).until(ran_at),
        Some(ran_at + SignedDuration::from_mins(15))
    );
}

#[test]
fn signed_posts_sweep_resumes_at_page_two_after_429_backoff() {
    use crate::rules::{Action, Condition, Kind, Rule, RuleId};
    use crate::youtube::download::Quality;

    let mut harness = Harness::new(FakeYoutube {
        members: Some(vec![("member1", "2029-12-01T00:00:00Z")]),
        posts_pages: vec![vec![("p-pub", "public")]],
        ..subscribed_channel()
    });
    {
        let mut session = lock(&harness.session);
        session.signed_in = true;
        session.pages = vec![vec![("member1", "1 month ago")]];
        session.posts_pages = vec![
            vec![("p-m1", "members page 1", true)],
            vec![("p-m2", "members page 2", true)],
        ];
        session.throttle_posts_page = Some(1);
    }
    let channel = *lock(&harness.workspace)
        .subscribed_channels()
        .unwrap()
        .first()
        .unwrap();
    let mut rules = vec![Rule {
        id: RuleId(0),
        condition: Condition {
            kinds: vec![Kind::Posts],
            ..Condition::default()
        },
        action: Action::Save(Quality::Best),
    }];
    lock(&harness.workspace)
        .set_rules(channel, &mut rules)
        .unwrap();

    harness.run(start() + hours(1));
    // Signed-in Posts sent page 1 once, hit 429 on page 2, then resumed at page 2 without
    // restarting page 1.
    let posts_bodies: Vec<Value> = lock(&harness.session)
        .sent
        .iter()
        .filter(|b| {
            b.get("params").and_then(Value::as_str) == Some(crate::youtube::posts::PARAMS)
                || b.get("continuation")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.starts_with("sposts-"))
        })
        .cloned()
        .collect();
    assert_eq!(posts_bodies.len(), 3, "{posts_bodies:?}");
    assert!(posts_bodies[0].get("continuation").is_none());
    assert_eq!(posts_bodies[1]["continuation"], "sposts-1");
    assert_eq!(posts_bodies[2]["continuation"], "sposts-1");
    let archive = lock(&harness.archive);
    assert!(
        archive
            .catalog()
            .post_by_source(&SourceId::youtube("p-m1"))
            .is_some()
    );
    assert!(
        archive
            .catalog()
            .post_by_source(&SourceId::youtube("p-m2"))
            .is_some()
    );
}

#[test]
fn disabling_posts_condition_mid_sweep_stops_pagination() {
    use crate::rules::{Action, Condition, Kind, Rule, RuleId};
    use crate::youtube::download::Quality;

    let mut harness = Harness::new(FakeYoutube {
        posts_pages: vec![vec![("p1", "page 1")], vec![("p2", "page 2")]],
        ..subscribed_channel()
    });
    let channel = *lock(&harness.workspace)
        .subscribed_channels()
        .unwrap()
        .first()
        .unwrap();
    let mut rules = vec![Rule {
        id: RuleId(0),
        condition: Condition {
            kinds: vec![Kind::Posts],
            ..Condition::default()
        },
        action: Action::Save(Quality::Best),
    }];
    lock(&harness.workspace)
        .set_rules(channel, &mut rules)
        .unwrap();

    // Run until page 1 of the Posts sweep completes.
    let limit = start() + hours(1);
    while harness.now < limit {
        let stepped = harness.monitor.step(
            harness.now,
            &mut harness.youtube,
            &harness.archive,
            &harness.workspace,
            &harness.backoff,
            &harness.signed,
            |_| Some(()),
        );
        harness.now = harness.now.max(stepped.wake.expect("watched"));
        if let Some(ran) = &stepped.ran
            && matches!(
                ran.task,
                Task::Sweep {
                    sweep: Sweep::Posts,
                    ..
                }
            )
        {
            break;
        }
    }
    assert_eq!(harness.sent(0, "posts-first"), 1);
    assert_eq!(harness.sent(0, "posts-next"), 0);

    // Disable Posts rule before page 2 runs: page 2 must never be sent.
    lock(&harness.workspace)
        .set_rules(channel, &mut [])
        .unwrap();
    harness.run(harness.now + hours(2));
    assert_eq!(harness.sent(0, "posts-next"), 0);
}

/// The watch page of a room, scheduled at `start` in Unix seconds.
fn room_page(start: Option<&str>) -> String {
    let mut player = json!({
        "playabilityStatus": {"status": "LIVE_STREAM_OFFLINE"},
        "videoDetails": {"isUpcoming": true, "isLiveContent": true},
    });
    if let Some(start) = start {
        player["playabilityStatus"]["liveStreamability"] = json!({"liveStreamabilityRenderer": {"offlineSlate": {
            "liveStreamOfflineSlateRenderer": {"scheduledStartTime": start},
        }}});
    }
    crate::live::probe::tests::page(&player)
}

/// The watch page of an upload.
fn upload_page() -> String {
    crate::live::probe::tests::page(&json!({
        "playabilityStatus": {"status": "OK"},
        "videoDetails": {"isLiveContent": false},
    }))
}

impl Harness {
    /// A subscribed channel after its first scan, whose one rule saves everything.
    fn saving() -> Self {
        Self::saving_from(subscribed_channel())
    }

    fn saving_from(youtube: FakeYoutube) -> Self {
        use crate::rules::{Action, Condition, Rule, RuleId};

        let mut harness = Self::new(youtube);
        harness.run(start() + hours(1));
        let mut rules = [Rule {
            id: RuleId(0),
            condition: Condition::default(),
            action: Action::Save(crate::youtube::download::Quality::Best),
        }];
        let channel = harness.channel();
        (lock(&harness.workspace).set_rules(channel, &mut rules)).unwrap();
        harness.found.clear();
        harness
    }

    fn channel(&self) -> ChannelId {
        let subscribed = lock(&self.workspace).subscribed_channels().unwrap();
        *subscribed.first().unwrap()
    }

    fn save_of(&self, video: &str, purpose: crate::queue::Purpose) -> Option<Job> {
        lock(&self.workspace)
            .job(self.item(video), purpose)
            .unwrap()
    }

    fn announced(&self) -> Vec<ItemId> {
        let found = self.found.iter().flat_map(|(items, _)| items);
        found.copied().collect()
    }

    /// Whether Home, the channel's page, search, and what rules would save each list `video`.
    fn lists(&self, video: &str) -> [bool; 4] {
        use crate::library::{LibraryQuery, search};

        let (item, channel) = (self.item(video), self.channel());
        let archive = lock(&self.archive);
        let workspace = lock(&self.workspace);
        let home = channels::home(&archive, &workspace).unwrap();
        let page = channels::channel_detail(&archive, &workspace, channel).unwrap();
        let found = search(&workspace, &LibraryQuery::new("")).unwrap();
        let condition = crate::rules::Condition::default();
        let preview = crate::rules::preview(&archive, &workspace, channel, &condition).unwrap();
        [
            (home.new.iter().chain(&home.airing)).any(|row| row.item.id == item),
            page.items.iter().any(|row| row.id == item),
            found.items.iter().any(|row| row.id == item),
            preview.matched.contains(&item),
        ]
    }
}

#[test]
fn an_empty_waiting_room_shows_and_is_saved_only_once_it_airs() {
    use crate::queue::Purpose;

    let mut harness = Harness::saving();
    for (video, page) in [
        ("room", room_page(None)),
        ("planned", room_page(Some("1893474000"))),
        ("upload", upload_page()),
    ] {
        (harness.youtube.feed).insert(0, (video, "2030-01-01T01:01:00Z"));
        harness.youtube.watch.insert(video.into(), page);
    }
    harness.run(start() + hours(3));

    assert_eq!(harness.watch_reads().len(), 3);
    assert_eq!(harness.lists("room"), [false; 4]);
    assert_eq!(harness.save_of("room", Purpose::Media), None);
    for video in ["planned", "upload"] {
        assert_eq!(harness.lists(video), [true; 4], "{video}");
        assert!(harness.save_of(video, Purpose::Media).is_some(), "{video}");
    }
    let mut announced = harness.announced();
    announced.sort();
    let mut shown = ["planned", "upload"].map(|video| harness.item(video));
    shown.sort();
    assert_eq!(announced, shown);

    harness.found.clear();
    (harness.youtube.live).insert(0, ("room", "LIVE", "12 watching"));
    harness.run(start() + hours(4));
    assert_eq!(harness.lists("room"), [true; 4]);
    assert_eq!(harness.announced(), [harness.item("room")]);
    assert!(harness.save_of("room", Purpose::Record).is_some());
    assert_eq!(harness.save_of("room", Purpose::Media), None);
}

#[test]
fn an_item_whose_page_cannot_be_read_shows_until_a_later_read_says_it_is_an_empty_room() {
    use crate::queue::Purpose;

    let mut harness = Harness::saving();
    (harness.youtube.feed).insert(0, ("room", "2030-01-01T01:01:00Z"));
    harness.run(start() + hours(1) + SignedDuration::from_mins(20));
    assert_eq!(harness.lists("room"), [true; 4]);
    assert_eq!(harness.announced(), [harness.item("room")]);
    assert!(harness.save_of("room", Purpose::Media).is_some());

    (harness.youtube.watch).insert("room".into(), room_page(None));
    harness.run(start() + hours(2));
    assert_eq!(harness.lists("room"), [false; 4]);
    assert_eq!(harness.save_of("room", Purpose::Media), None);
    assert_eq!(harness.dated, [harness.channel()]);
    let reads = harness.watch_reads().len();
    harness.run(start() + hours(4));
    assert_eq!(harness.watch_reads().len(), reads);
}

#[test]
fn new_items_wait_at_most_10_minutes_for_their_pages() {
    let mut harness = Harness::saving();
    let uploads: Vec<&'static str> = (0..14)
        .map(|n| &*Box::leak(format!("upload{n}").into_boxed_str()))
        .collect();
    for upload in &uploads {
        (harness.youtube.feed).insert(0, (upload, "2030-01-01T01:01:00Z"));
        (harness.youtube.watch).insert((*upload).into(), upload_page());
    }
    // Other requests take every slot of the pacer.
    let mut since = None;
    while harness.found.is_empty() {
        harness.monitor.pacer.lock().claim(harness.now);
        harness.run(harness.now + SignedDuration::from_secs(1));
        if harness.class("upload0").is_some() {
            since.get_or_insert(harness.now);
        }
        assert!(harness.now < start() + hours(2));
    }
    assert!(harness.watch_reads().is_empty());
    let held = harness.now - since.unwrap();
    let (least, most) = (SignedDuration::from_mins(9), SignedDuration::from_mins(11));
    assert!(least < held && held < most, "{held}");
    let newest_first: Vec<_> = (uploads.iter().rev())
        .map(|upload| harness.item(upload))
        .collect();
    assert_eq!(harness.announced(), newest_first);
}

#[test]
fn a_gap_in_the_feed_announces_at_once_and_reads_only_the_pages_that_no_tab_tells() {
    let mut harness = Harness::saving();
    harness.youtube.feed = vec![
        ("room", "2030-01-01T01:02:00Z"),
        ("upload", "2030-01-01T01:01:00Z"),
    ];
    harness.youtube.videos.insert(0, ("upload", "1 minute ago"));
    (harness.youtube.watch).insert("room".into(), room_page(None));
    harness.run(start() + hours(1) + SignedDuration::from_mins(20));
    let found = ["room", "upload"].map(|video| harness.item(video));
    assert_eq!(harness.announced(), found);
    assert!(harness.watch_reads().is_empty());

    harness.run(start() + hours(2));
    assert_eq!(harness.lists("room"), [false; 4]);
    assert_eq!(harness.lists("upload"), [true; 4]);
    assert_eq!(harness.announced(), found);
}

#[test]
fn new_items_show_at_once_while_youtube_limits_requests() {
    let mut harness = Harness::saving();
    (harness.youtube.feed).insert(0, ("upload", "2030-01-01T01:01:00Z"));
    lock(&harness.backoff).throttled(harness.now);
    let limited = lock(&harness.backoff).until(harness.now).unwrap();
    harness.run(limited.min(start() + hours(1) + SignedDuration::from_mins(20)));
    assert_eq!(harness.announced(), [harness.item("upload")]);
    assert!(harness.watch_reads().is_empty());
}

#[test]
fn an_empty_room_shows_again_once_a_listing_gives_its_length() {
    use crate::queue::Purpose;

    let mut harness = Harness::saving();
    (harness.youtube.feed).insert(0, ("room", "2030-01-01T01:01:00Z"));
    (harness.youtube.watch).insert("room".into(), room_page(None));
    harness.run(start() + hours(2));
    assert_eq!(harness.lists("room"), [false; 4]);
    (harness.youtube.live).insert(0, ("room", "1:00:00", "Streamed 1 hour ago"));
    harness.run(start() + hours(3));
    assert_eq!(harness.lists("room"), [true; 4]);
    assert_eq!(harness.announced(), [harness.item("room")]);
    assert!(harness.save_of("room", Purpose::Media).is_some());
}

#[test]
fn an_empty_room_of_a_channel_whose_live_tab_is_empty_is_recorded_once_it_airs() {
    use crate::queue::Purpose;

    let mut harness = Harness::saving_from(FakeYoutube {
        live: Vec::new(),
        ..subscribed_channel()
    });
    (harness.youtube.feed).insert(0, ("room", "2030-01-01T01:01:00Z"));
    (harness.youtube.watch).insert("room".into(), room_page(None));
    harness.run(start() + hours(2));
    assert_eq!(harness.lists("room"), [false; 4]);
    (harness.youtube.live).push(("room", "LIVE", "12 watching"));
    harness.run(harness.now + SignedDuration::from_mins(10));
    assert!(harness.save_of("room", Purpose::Record).is_some());
}

#[test]
fn a_room_that_a_scan_by_hand_found_is_hidden_too() {
    let mut harness = Harness::saving();
    (harness.youtube.feed).insert(0, ("room", "2030-01-01T01:00:30Z"));
    (harness.youtube.watch).insert("room".into(), room_page(None));
    let source = SourceId::youtube("UCfakefakefakefakefake00");
    let mut scan = Some(Scan::with_mode(
        harness.channel(),
        &source,
        ScanMode::Recent,
    ));
    while let Some(next) = scan {
        let transport = &mut harness.youtube;
        let (archive, workspace) = (&harness.archive, &harness.workspace);
        (_, scan) = super::page(next, harness.now, transport, archive, workspace).unwrap();
    }
    assert_eq!(harness.class("room"), Some(Class::New));
    harness.run(start() + hours(2));
    assert_eq!(harness.lists("room"), [false; 4]);
}

#[test]
fn an_item_that_waits_for_its_page_is_announced_after_a_relaunch() {
    let mut harness = Harness::saving();
    (harness.youtube.feed).insert(0, ("upload", "2030-01-01T01:01:00Z"));
    (harness.youtube.watch).insert("upload".into(), upload_page());
    while harness.class("upload").is_none() {
        harness.run(harness.now + SignedDuration::from_secs(1));
    }
    assert!(harness.watch_reads().is_empty());
    assert_eq!(harness.announced(), []);
    harness.monitor = Monitor::new(Mode::Foreground);
    harness.run(start() + hours(2));
    assert_eq!(harness.announced(), [harness.item("upload")]);
}

#[test]
fn a_room_that_the_person_saves_before_its_page_is_read_stays() {
    use crate::queue::{Origin, Purpose};
    use crate::youtube::download::Quality;

    // The first read fails, so the room shows and can be saved.
    let mut harness = Harness::saving();
    (harness.youtube.feed).insert(0, ("room", "2030-01-01T01:01:00Z"));
    harness.run(start() + hours(1) + SignedDuration::from_mins(20));
    crate::queue::enqueue(
        &mut lock(&harness.workspace),
        harness.item("room"),
        Purpose::Media,
        Quality::Best,
        Origin::User,
        harness.now,
    )
    .unwrap();
    (harness.youtube.watch).insert("room".into(), room_page(None));
    harness.run(start() + hours(2));
    assert_eq!(harness.lists("room"), [true; 4]);
    let save = harness.save_of("room", Purpose::Media).unwrap();
    assert_eq!(save.origin, Origin::User);
}

#[test]
fn an_empty_room_shows_again_once_the_person_saves_it_or_unfollows_its_channel() {
    use crate::youtube::download::Quality;

    for unfollows in [false, true] {
        let mut harness = Harness::saving();
        (harness.youtube.feed).insert(0, ("room", "2030-01-01T01:01:00Z"));
        (harness.youtube.watch).insert("room".into(), room_page(None));
        harness.run(start() + hours(2));
        assert_eq!(harness.lists("room"), [false; 4]);
        let (room, channel) = (harness.item("room"), harness.channel());
        {
            let archive = lock(&harness.archive);
            let mut workspace = lock(&harness.workspace);
            if unfollows {
                channels::remove_channel(&archive, &mut workspace, channel).unwrap();
            } else {
                crate::rules::save(&archive, &mut workspace, room, Quality::Best, harness.now)
                    .unwrap();
            }
            let page = channels::channel_detail(&archive, &workspace, channel).unwrap();
            assert!(page.items.iter().any(|row| row.id == room), "{unfollows}");
        }
        harness.run(start() + hours(3));
        assert!(lock(&harness.workspace).empty_rooms().unwrap().is_empty());
        if unfollows {
            // Followed again, its page is read again.
            channels::register_youtube_channel(
                &mut lock(&harness.archive),
                &mut lock(&harness.workspace),
                SourceId::youtube("UCfakefakefakefakefake00"),
                "Fake",
                start() + hours(3),
            )
            .unwrap();
            harness.now = start() + hours(3);
            harness.run(start() + hours(4));
            assert_eq!(harness.lists("room"), [false; 4]);
        }
    }
}
