//! The monitor against a fake YouTube and a fake clock.

use jiff::SignedDuration;
use serde_json::{Value, json};

use super::*;
use crate::channels;
use crate::discovery::Class;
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
    /// Requests to refuse with HTTP 429.
    throttle: usize,
    /// Refuses the request after the next Videos tab, such as a sweep's next page.
    throttle_after_videos: bool,
    sent: Vec<Request>,
}

impl Transport for FakeYoutube {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        self.sent.push(request.clone());
        if self.throttle > 0 {
            self.throttle -= 1;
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
        })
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
    monitor: Monitor,
    now: Timestamp,
    /// When each request was sent.
    sent: Vec<Timestamp>,
    /// Each batch of new items, and whether a recent scan of its source ended in that step.
    found: Vec<(Vec<ItemId>, bool)>,
    /// Each failed request or Workspace write.
    errors: Vec<String>,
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
        Self {
            _dir: dir,
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            backoff: Mutex::default(),
            youtube,
            monitor: Monitor::new(Mode::Foreground),
            now: start(),
            sent: Vec::new(),
            found: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn run(&mut self, until: Timestamp) {
        while self.now < until {
            let before = self.youtube.sent.len();
            let next = self.monitor.step(
                self.now,
                &mut self.youtube,
                &self.archive,
                &self.workspace,
                &self.backoff,
                |_| Some(()),
            );
            if self.youtube.sent.len() > before {
                self.sent.push(self.now);
            }
            if let Some(error) = next.error {
                self.errors.push(error.to_string());
            }
            if let Some(ran) = next.ran.filter(|ran| !ran.found.is_empty()) {
                let recent = lock(&self.workspace)
                    .source_recent_at(ran.task.source())
                    .unwrap();
                self.found.push((ran.found, recent == Some(self.now)));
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
    // 12 Live polls and 4 feeds an hour, a daily poll of the missing members feed, and one
    // recent scan of about 5 pages. A members feed adds 4 polls an hour.
    for (members, expected) in [(None, 380..=392), (Some(Vec::new()), 476..=488)] {
        let mut harness = Harness::new(FakeYoutube {
            members,
            ..subscribed_channel()
        });
        harness.run(start() + hours(25));
        let day: Vec<_> = harness
            .sent
            .iter()
            .filter(|at| **at >= start() + hours(1))
            .collect();
        assert!(expected.contains(&day.len()), "{}", day.len());
        for hour in 0..25 {
            let from = start() + hours(hour);
            let count = harness
                .sent
                .iter()
                .filter(|at| **at >= from && **at < from + hours(1))
                .count();
            assert!(count <= 120, "hour {hour}: {count}");
        }
    }
}

#[test]
fn throttling_sends_nothing_until_the_backoff_ends() {
    let mut harness = Harness::new(subscribed_channel());
    harness.run(start() + hours(1));
    harness.youtube.throttle = 2;
    let from = harness.sent.len();
    harness.run(start() + hours(3));
    let after = &harness.sent[from..];
    let first = after[0];
    assert_eq!(after[1], first + SignedDuration::from_mins(15));
    assert_eq!(after[2], first + SignedDuration::from_mins(45));
    assert_eq!(*lock(&harness.backoff), Backoff::default());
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
    lock(&harness.workspace).set_automation(true).unwrap();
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
            &NoAccount,
            || now,
            |_| {
                runs += 1;
                Some(queue::Outcome::Done)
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
    harness.youtube.videos.push(("older", "3 years ago"));
    harness.run(start() + hours(26));

    let feed = channels::feed(&lock(&harness.archive), &lock(&harness.workspace)).unwrap();
    let rows: Vec<_> = feed
        .iter()
        .map(|row| (row.item.title.as_str(), row.airing))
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
fn a_channel_without_a_members_feed_neither_fails_nor_sweeps_and_polls_it_daily() {
    let mut harness = Harness::new(subscribed_channel());
    harness.run(start() + hours(1));
    // Only the first full scan listed the tabs.
    assert_eq!(harness.browsed(0), 1);
    assert!(harness.errors.is_empty(), "{:?}", harness.errors);

    let from = harness.youtube.sent.len();
    harness.run(start() + hours(25));
    // The daily poll, and the daily recent scan, which lists the tabs once.
    assert_eq!(harness.sent(from, "rss_members"), 2);
    assert_eq!(harness.sent(from, "rss"), 4 * 24 + 1);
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
