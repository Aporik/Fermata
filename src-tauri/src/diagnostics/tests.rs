use std::cell::RefCell;
use std::time::Duration;

use fermata_core::archive::{ChannelId, ItemId, Published, SourceId};
use fermata_core::diagnostics::{Item, Live, Mode, PollOutcome, Source};
use fermata_core::discovery::{Class, Recorded};
use fermata_core::monitor::{self, Ran, Sweep, Task};
use fermata_core::youtube::catalog::{Broadcast, Error, Feed, Page, Request, Sighted, Throttled};

use super::*;

thread_local! {
    static CAPTURED: RefCell<Option<Vec<Event>>> = const { RefCell::new(None) };
}

/// Keeps `event` when this thread captures, and otherwise hands it back.
pub(super) fn captured(event: Event) -> Option<Event> {
    CAPTURED.with_borrow_mut(|captured| match captured {
        Some(events) => {
            events.push(event);
            None
        }
        None => Some(event),
    })
}

/// The events that `run` emits on this thread.
pub fn capture(run: impl FnOnce()) -> Vec<Event> {
    CAPTURED.set(Some(Vec::new()));
    run();
    CAPTURED.take().unwrap_or_default()
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn line(text: &str) -> Line {
    Line {
        at: at(text),
        event: Event::Notify(fermata_core::diagnostics::Notify { items: 1 }),
    }
}

fn archive_id() -> ArchiveId {
    "00000000-0000-4000-8000-0000000000aa".parse().unwrap()
}

fn read(folder: &Path, day: &str) -> Vec<Line> {
    fs::read_to_string(folder.join(format!("events-{day}.jsonl")))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn lines_wait_for_the_archive_and_go_to_one_file_per_utc_day() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = Writer::new(root.path().to_owned());
    writer.write(line("2026-12-01T23:59:59Z"));
    assert!(fs::read_dir(root.path()).unwrap().next().is_none());
    writer.set_archive(archive_id());
    // Midnight in UTC, though not in Seoul.
    writer.write(line("2026-12-02T00:00:00Z"));
    writer.write(line("2026-12-02T08:00:00Z"));
    let folder = root.path().join(archive_id().to_string());
    assert_eq!(read(&folder, "2026-12-01"), [line("2026-12-01T23:59:59Z")]);
    assert_eq!(
        read(&folder, "2026-12-02"),
        [line("2026-12-02T00:00:00Z"), line("2026-12-02T08:00:00Z")]
    );
}

#[test]
fn a_failed_write_drops_the_line_and_the_next_one_tries_again() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = Writer::new(root.path().to_owned());
    writer.set_archive(archive_id());
    let folder = root.path().join(archive_id().to_string());
    // A file where the Archive's folder belongs.
    fs::write(&folder, "").unwrap();
    writer.write(line("2026-12-01T00:00:00Z"));
    fs::remove_file(&folder).unwrap();
    writer.write(line("2026-12-01T00:00:01Z"));
    assert_eq!(read(&folder, "2026-12-01"), [line("2026-12-01T00:00:01Z")]);
}

#[test]
fn launch_deletes_only_day_files_older_than_90_days() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join(archive_id().to_string());
    fs::create_dir_all(&folder).unwrap();
    for name in [
        "events-2026-09-17.jsonl",
        "events-2026-09-18.jsonl",
        "events-2026-12-17.jsonl",
        "notes.txt",
        "events-damaged.jsonl",
    ] {
        fs::write(folder.join(name), "").unwrap();
    }
    prune(root.path(), at("2026-12-17T12:00:00Z"));
    let mut left: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "events-2026-09-18.jsonl",
            "events-2026-12-17.jsonl",
            "events-damaged.jsonl",
            "notes.txt",
        ]
    );
}

fn channel() -> ChannelId {
    "00000000-0000-4000-8000-000000000001".parse().unwrap()
}

fn item(n: u32) -> ItemId {
    format!("00000000-0000-4000-8000-{n:012}").parse().unwrap()
}

fn sighted(
    n: u32,
    before: Option<(Class, Option<Broadcast>)>,
    after: (Class, Option<Broadcast>),
) -> Sighted {
    Sighted {
        item: item(n),
        title: format!("Synthetic {n}"),
        published: None,
        recorded: Recorded {
            before,
            class: after.0,
            broadcast: after.1,
        },
    }
}

fn ran(poll: monitor::Poll, page: Option<Page>) -> Ran {
    Ran {
        channel: channel(),
        task: Task::Poll {
            source: SourceId::youtube("UC0000000000000000000001"),
            poll,
        },
        due: at("2026-12-01T00:00:00Z"),
        took: Duration::from_millis(250),
        requests: 1,
        backoff_until: None,
        page,
    }
}

fn items(events: &[Event]) -> Vec<&Item> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Item(item) => Some(item),
            _ => None,
        })
        .collect()
}

#[test]
fn a_live_tab_poll_logs_first_sightings_and_live_changes() {
    let scheduled = at("2026-12-01T12:00:00Z");
    let upcoming = Some(Broadcast::Upcoming {
        scheduled: Some(scheduled),
    });
    let page = Page {
        observed: 3,
        sightings: vec![
            sighted(1, None, (Class::New, upcoming)),
            sighted(
                2,
                Some((Class::New, upcoming)),
                (Class::New, Some(Broadcast::Live)),
            ),
            sighted(
                3,
                Some((Class::New, Some(Broadcast::Live))),
                (Class::New, None),
            ),
        ],
        tab: true,
        ..Page::default()
    };
    let start = at("2026-12-01T00:00:05Z");
    let events = events::poll_events(
        &ran(monitor::Poll::Live, Some(page)),
        None,
        monitor::Mode::Tray,
        start,
    );
    let Event::Poll(poll) = &events[0] else {
        panic!("{events:?}");
    };
    assert_eq!(
        (
            poll.source,
            poll.outcome,
            poll.status,
            poll.listed,
            poll.start
        ),
        (Source::LiveTab, PollOutcome::Ok, Some(200), 3, start)
    );
    assert_eq!(poll.new, [item(1)]);
    let logged: Vec<_> = items(&events)
        .iter()
        .map(|item| (item.first, item.live, item.scheduled))
        .collect();
    assert_eq!(
        logged,
        [
            (true, Some(Live::Upcoming), Some(scheduled)),
            (false, Some(Live::Live), None),
            (false, Some(Live::Ended), None),
        ]
    );
}

#[test]
fn a_feed_poll_logs_publication_times_and_no_live_state() {
    let published = at("2026-12-01T09:00:00Z");
    let mut seen = sighted(1, Some((Class::Baseline, None)), (Class::New, None));
    seen.published = Some(Published::Exact { at: published });
    let page = Page {
        observed: 15,
        sightings: vec![seen],
        feed: Some(Feed::Uploads),
        ..Page::default()
    };
    let events = events::poll_events(
        &ran(monitor::Poll::Feed(Feed::Uploads), Some(page)),
        None,
        monitor::Mode::Foreground,
        at("2026-12-01T00:00:00Z"),
    );
    let item = items(&events)[0];
    assert_eq!(
        (item.source, item.first, item.live, item.published),
        (Source::Rss, false, None, Some(published))
    );
}

#[test]
fn a_limited_poll_logs_its_status_and_backoff() {
    let until = at("2026-12-01T00:15:00Z");
    let error = Error::Transport {
        request: Request::Rss {
            channel: "UC0000000000000000000001".into(),
            feed: Feed::Uploads,
        },
        source: Box::new(Throttled(429)),
    };
    let limited = Ran {
        backoff_until: Some(until),
        ..ran(monitor::Poll::Feed(Feed::Uploads), None)
    };
    let events = events::poll_events(
        &limited,
        Some(&error),
        monitor::Mode::Foreground,
        at("2026-12-01T00:00:00Z"),
    );
    let Event::Poll(poll) = &events[0] else {
        panic!("{events:?}");
    };
    assert_eq!(
        (poll.outcome, poll.status, poll.backoff_until),
        (PollOutcome::Throttled, Some(429), Some(until))
    );
    assert_eq!(events.len(), 1);
}

#[test]
fn a_missing_members_feed_logs_as_absent_and_not_as_a_failure() {
    let start = at("2026-12-01T00:00:00Z");
    let poll = |ran: &Ran| {
        let events = events::poll_events(ran, None, monitor::Mode::Tray, start);
        let Event::Poll(poll) = &events[0] else {
            panic!("{events:?}");
        };
        (poll.source, poll.outcome, poll.status)
    };
    let polled = ran(monitor::Poll::Feed(Feed::Members), None);
    assert_eq!(
        poll(&polled),
        (Source::RssMembers, PollOutcome::Absent, Some(404))
    );
    let swept = Ran {
        task: Task::Sweep {
            source: polled.source().clone(),
            sweep: Sweep::Recent,
        },
        page: Some(Page {
            feed: Some(Feed::Members),
            absent: true,
            ..Page::default()
        }),
        ..polled
    };
    assert_eq!(
        poll(&swept),
        (Source::RecentScan, PollOutcome::Absent, Some(404))
    );
}

#[test]
fn a_members_listing_logs_as_members_scan_with_its_own_backoff_and_no_live_state() {
    let listing = |page, requests| Ran {
        task: Task::Members {
            source: SourceId::youtube("UC0000000000000000000001"),
        },
        requests,
        ..ran(monitor::Poll::Live, page)
    };
    let logged = |ran: &Ran, error: Option<&Error>| {
        let events =
            events::poll_events(ran, error, monitor::Mode::Tray, at("2026-12-01T00:00:00Z"));
        let Event::Poll(poll) = &events[0] else {
            panic!("{events:?}");
        };
        let lives: Vec<_> = items(&events)
            .iter()
            .map(|item| (item.source, item.live))
            .collect();
        (
            poll.source,
            poll.outcome,
            poll.status,
            poll.requests,
            poll.backoff_until,
            lives,
        )
    };
    let page = Page {
        observed: 1,
        sightings: vec![sighted(1, None, (Class::Seen, None))],
        ..Page::default()
    };
    assert_eq!(
        logged(&listing(Some(page), 1), None),
        (
            Source::MembersScan,
            PollOutcome::Ok,
            Some(200),
            1,
            None,
            vec![(Source::MembersScan, None)]
        )
    );
    // Signed out, nothing was sent.
    assert_eq!(
        logged(&listing(None, 0), None),
        (
            Source::MembersScan,
            PollOutcome::Empty,
            None,
            0,
            None,
            vec![]
        )
    );
    // A bot check answers HTTP 200 and backs off the signed-in context.
    let until = at("2026-12-01T00:15:00Z");
    let checked = Ran {
        backoff_until: Some(until),
        ..listing(None, 1)
    };
    let error = Error::Transport {
        request: Request::Members {
            channel: "UC0000000000000000000001".into(),
        },
        source: Box::new(Throttled(200)),
    };
    assert_eq!(
        logged(&checked, Some(&error)),
        (
            Source::MembersScan,
            PollOutcome::Throttled,
            Some(200),
            1,
            Some(until),
            vec![]
        )
    );
}

#[test]
fn a_members_listing_from_a_scan_or_a_batch_logs_each_attempt_but_none_while_signed_out() {
    use fermata_core::youtube::catalog::members::Listed;

    let source = SourceId::youtube("UC0000000000000000000001");
    let logged = |requests, listed: Result<&Listed, &Error>| {
        capture(|| {
            events::listed(
                channel(),
                &source,
                at("2026-12-01T00:00:00Z"),
                Duration::from_millis(250),
                requests,
                listed,
                None,
            );
        })
        .into_iter()
        .map(|event| match event {
            Event::Poll(poll) => (poll.source, poll.mode, poll.outcome, poll.status),
            event => panic!("{event:?}"),
        })
        .collect::<Vec<_>>()
    };
    let foreground =
        |outcome, status| vec![(Source::MembersScan, Mode::Foreground, outcome, status)];
    assert_eq!(logged(0, Ok(&Listed::Done(None))), []);
    let absent = Page {
        absent: true,
        ..Page::default()
    };
    assert_eq!(
        logged(1, Ok(&Listed::Done(Some(absent)))),
        foreground(PollOutcome::Absent, None)
    );
    let listed = Page {
        observed: 2,
        ..Page::default()
    };
    assert_eq!(
        logged(1, Ok(&Listed::More(listed))),
        foreground(PollOutcome::Ok, Some(200))
    );
    let request = Request::Members {
        channel: "UC0000000000000000000001".into(),
    };
    let unreadable = Error::Response {
        request: request.clone(),
        reason: "no playlist".into(),
    };
    assert_eq!(
        logged(1, Err(&unreadable)),
        foreground(PollOutcome::Parse, None)
    );
    let unavailable = Error::Transport {
        request,
        source: Box::new(ureq::Error::StatusCode(503)),
    };
    assert_eq!(
        logged(1, Ok(&Listed::Stopped(Some(unavailable)))),
        foreground(PollOutcome::Network, Some(503))
    );
}

#[test]
fn a_read_for_the_start_of_a_stream_logs_as_a_probe_of_that_stream_by_what_its_page_said() {
    use fermata_core::live::{Airing, Status, Unknown};

    let item: ItemId = "00000000-0000-4000-8000-000000000002".parse().unwrap();
    let stream = crate::live::Stream {
        video: "synthetic01".into(),
        channel: channel(),
        youtube: "UC0000000000000000000001".into(),
    };
    let start = at("2026-12-01T00:00:05Z");
    for (status, outcome, listed) in [
        (Status::Live(Airing::default()), PollOutcome::Ok, 1),
        (Status::Station, PollOutcome::Ok, 1),
        (Status::Gone { private: true }, PollOutcome::Absent, 0),
        (Status::Unknown(Unknown::Unreadable), PollOutcome::Parse, 0),
    ] {
        let asked = monitor::Asked {
            item,
            due: at("2026-12-01T00:00:00Z"),
            took: Duration::from_millis(120),
            status: Some(status),
            dropped: false,
            backoff_until: None,
        };
        let events = capture(|| super::asked(&asked, &stream, None, monitor::Mode::Tray, start));
        let [Event::Poll(poll)] = &events[..] else {
            panic!("{events:?}");
        };
        assert_eq!((poll.source, poll.item), (Source::LiveProbe, Some(item)));
        assert_eq!((poll.mode, poll.requests), (Mode::Tray, 1));
        assert_eq!(poll.status, Some(200));
        assert_eq!((poll.outcome, poll.listed), (outcome, listed));
    }
}
