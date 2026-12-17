//! Events built from what the monitor and the queue decided.

use fermata_core::archive::Published;
use fermata_core::diagnostics::{
    Event, Item, Job, JobEvent, Live, Mode, Poll, PollOutcome, Run, Source,
};
use fermata_core::monitor::{self, Ran, Sweep, Task};
use fermata_core::queue;
use fermata_core::youtube::catalog::{Broadcast, Error, Feed};
use jiff::Timestamp;

use super::emit;

/// Logs one monitor request that started at `start`, and every item it listed first or changed.
pub fn polled(ran: &Ran, error: Option<&Error>, mode: monitor::Mode, start: Timestamp) {
    for event in poll_events(ran, error, mode, start) {
        emit(event);
    }
}

pub(super) fn poll_events(
    ran: &Ran,
    error: Option<&Error>,
    mode: monitor::Mode,
    start: Timestamp,
) -> Vec<Event> {
    let source = match ran.task {
        Task::Poll {
            poll: monitor::Poll::Live,
            ..
        } => Source::LiveTab,
        Task::Poll {
            poll: monitor::Poll::Feed(Feed::Uploads),
            ..
        } => Source::Rss,
        Task::Poll {
            poll: monitor::Poll::Feed(Feed::Members),
            ..
        } => Source::RssMembers,
        Task::Sweep {
            sweep: Sweep::Recent,
            ..
        } => Source::RecentScan,
        Task::Sweep {
            sweep: Sweep::Full, ..
        } => Source::FullScan,
        Task::Members { .. } => Source::MembersScan,
    };
    let (outcome, status) = match (error, &ran.page) {
        (Some(error), _) => (
            match error {
                _ if error.is_throttled() => PollOutcome::Throttled,
                Error::Transport { .. } => PollOutcome::Network,
                Error::Response { .. } => PollOutcome::Parse,
                Error::Archive(_) | Error::Workspace(_) => PollOutcome::Storage,
            },
            error.status(),
        ),
        // A sweep goes on with the tabs after its feed failed.
        (None, Some(page)) if page.feed_error.is_some() => (PollOutcome::Network, None),
        (None, Some(page)) if page.absent => (PollOutcome::Absent, Some(404)),
        // The poll took a missing members feed for its answer.
        (None, None) if source == Source::RssMembers && ran.requests > 0 => {
            (PollOutcome::Absent, Some(404))
        }
        (None, Some(page)) if page.observed > 0 => (PollOutcome::Ok, Some(200)),
        (None, Some(_)) => (PollOutcome::Empty, Some(200)),
        (None, None) => (PollOutcome::Empty, None),
    };
    let sightings = ran.page.iter().flat_map(|page| &page.sightings);
    let mut events = vec![Event::Poll(Poll {
        channel: ran.channel,
        youtube: ran.task.source().id.clone(),
        source,
        mode: match mode {
            monitor::Mode::Foreground => Mode::Foreground,
            monitor::Mode::Tray => Mode::Tray,
        },
        due: ran.due,
        start,
        duration_ms: u64::try_from(ran.took.as_millis()).unwrap_or(u64::MAX),
        requests: ran.requests,
        status,
        outcome,
        listed: ran.page.as_ref().map_or(0, |page| page.observed),
        new: sightings
            .clone()
            .filter(|seen| seen.recorded.before.is_none())
            .map(|seen| seen.item)
            .collect(),
        backoff_until: ran.backoff_until,
    })];
    // The members listing shows no broadcast state either.
    let tabs =
        source != Source::MembersScan && ran.page.as_ref().is_some_and(|page| page.feed.is_none());
    events.extend(sightings.map(|seen| {
        let recorded = seen.recorded;
        let was_airing = recorded
            .before
            .is_some_and(|(_, broadcast)| broadcast.is_some());
        Event::Item(Item {
            item: seen.item,
            channel: ran.channel,
            title: seen.title.clone(),
            source,
            first: recorded.before.is_none(),
            class: recorded.class.into(),
            live: tabs.then_some(match recorded.broadcast {
                Some(Broadcast::Live) => Live::Live,
                Some(Broadcast::Upcoming { .. }) => Live::Upcoming,
                None if was_airing => Live::Ended,
                None => Live::None,
            }),
            scheduled: match recorded.broadcast {
                Some(Broadcast::Upcoming { scheduled }) => scheduled,
                _ => None,
            },
            published: match &seen.published {
                Some(Published::Exact { at }) => Some(*at),
                _ => None,
            },
        })
    }));
    events
}

/// Logs a job that was queued, or queued again.
pub fn queued(job: &queue::Job) {
    emit(Event::Job(Job::new(JobEvent::Queued, job, None)));
}

/// Logs the end of one attempt of `job`, which the queue has recorded.
pub fn ran(job: &queue::Job, run: Run) {
    emit(Event::Job(Job::new(JobEvent::Ran, job, Some(run))));
}
