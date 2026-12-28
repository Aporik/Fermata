//! Events built from what the monitor and the queue decided.

use std::time::Duration;

use fermata_core::archive::{ChannelId, ItemId, Published, SourceId};
use fermata_core::diagnostics::{
    Event, Item, Job, JobEvent, Live, Mode, Poll, PollOutcome, Promotion, Run, Source,
};
use fermata_core::live::{Status, Unknown};
use fermata_core::monitor::{self, Asked, Probed, Ran, Sweep, Task};
use fermata_core::queue;
use fermata_core::youtube::catalog::members::Listed;
use fermata_core::youtube::catalog::{Broadcast, Error, Feed};
use jiff::Timestamp;

use super::emit;
use crate::live::Stream;

/// Logs one monitor request that started at `start`, and every item it listed first or changed.
pub fn polled(ran: &Ran, error: Option<&Error>, mode: monitor::Mode, start: Timestamp) {
    for event in poll_events(ran, error, mode, start) {
        emit(event);
    }
}

/// Logs one page of a members listing that a manual scan or a batch asked for. Both start from
/// the window, so they log as foreground. A listing that sent nothing because no one is signed in
/// is no attempt and logs nothing.
pub fn listed(
    channel: ChannelId,
    source: &SourceId,
    start: Timestamp,
    took: Duration,
    requests: u32,
    listed: Result<&Listed, &Error>,
    backoff_until: Option<Timestamp>,
) {
    let (page, error) = match listed {
        Ok(Listed::Done(None)) if requests == 0 => return,
        Ok(Listed::More(page)) => (Some(page.clone()), None),
        Ok(Listed::Done(page)) => (page.clone(), None),
        Ok(Listed::Stopped(error)) => (None, error.as_ref()),
        Err(error) => (None, Some(error)),
    };
    let ran = Ran {
        channel,
        task: Task::Members {
            source: source.clone(),
        },
        due: start,
        took,
        requests,
        backoff_until,
        page,
    };
    polled(&ran, error, monitor::Mode::Foreground, start);
}

/// Logs a feed that a scan from the window failed to read and went on without, as the monitor
/// logs a failed poll of that feed.
pub fn skipped_feed(
    channel: ChannelId,
    source: &SourceId,
    feed: Feed,
    start: Timestamp,
    took: Duration,
    error: &Error,
) {
    let ran = Ran {
        channel,
        task: Task::Poll {
            source: source.clone(),
            poll: monitor::Poll::Feed(feed),
        },
        due: start,
        took,
        requests: 1,
        backoff_until: None,
        page: None,
    };
    polled(&ran, Some(error), monitor::Mode::Foreground, start);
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
        Task::Poll {
            poll: monitor::Poll::Posts,
            ..
        }
        | Task::Sweep {
            sweep: Sweep::Posts,
            ..
        } => Source::PostsTab,
        Task::Poll {
            poll: monitor::Poll::PostsMembers,
            ..
        }
        | Task::Sweep {
            sweep: Sweep::PostsMembers,
            ..
        } => Source::PostsMembers,
        Task::Sweep {
            sweep: Sweep::Recent,
            ..
        } => Source::RecentScan,
        Task::Sweep {
            sweep: Sweep::Full, ..
        } => Source::FullScan,
        Task::Members { .. } => Source::MembersScan,
        Task::Probe { .. } | Task::Start { .. } => {
            unreachable!("a watch page logs through `probed` or `asked`")
        }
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
        (None, Some(page)) if page.skipped_error.is_some() => (PollOutcome::Network, None),
        // A members listing is absent on HTTP 404 or on an error alert with HTTP 200.
        (None, Some(page)) if page.absent => (
            PollOutcome::Absent,
            (source != Source::MembersScan).then_some(404),
        ),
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
        youtube: ran.source().id.clone(),
        source,
        mode: log_mode(mode),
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
        item: None,
    })];
    let tab = ran.page.as_ref().is_some_and(|page| page.tab);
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
            live: tab.then_some(match recorded.broadcast {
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

/// Logs one read of an ended stream's watch page that started at `start`.
pub fn probed(probed: &Probed, error: Option<&Error>, start: Timestamp) {
    let (outcome, status) = page_outcome(probed.probe.is_some(), error);
    emit(Event::Promotion(Promotion::Probe {
        item: probed.item,
        due: probed.due,
        start,
        duration_ms: u64::try_from(probed.took.as_millis()).unwrap_or(u64::MAX),
        status,
        outcome,
        watch: probed.probe.map(|probe| probe.watch),
        chat_replay: probed.probe.is_some_and(|probe| probe.chat_replay),
        height: probed.probe.and_then(|probe| probe.height),
        next: probed.next,
        backoff_until: probed.backoff_until,
    }));
}

/// Logs one read, which started at `start`, of the watch page of a stream on air or of a new item
/// that may be an empty waiting room.
pub fn asked(
    asked: &Asked,
    stream: &Stream,
    error: Option<&Error>,
    mode: monitor::Mode,
    start: Timestamp,
) {
    let (read, http) = page_outcome(asked.status.is_some(), error);
    emit(
        LiveProbe {
            item: asked.item,
            stream,
            mode,
            due: asked.due,
            start,
            took: asked.took,
            http,
            outcome: asked.status.as_ref().map_or(read, status_outcome),
            backoff_until: asked.backoff_until,
        }
        .event(),
    );
}

/// One request for the watch page of a stream, by the monitor or the recorder.
pub struct LiveProbe<'a> {
    pub item: ItemId,
    pub stream: &'a Stream,
    pub mode: monitor::Mode,
    pub due: Timestamp,
    pub start: Timestamp,
    pub took: Duration,
    pub http: Option<u16>,
    pub outcome: PollOutcome,
    pub backoff_until: Option<Timestamp>,
}

impl LiveProbe<'_> {
    /// A `live_probe` poll, which counts in the InnerTube budget.
    pub fn event(self) -> Event {
        Event::Poll(Poll {
            channel: self.stream.channel,
            youtube: self.stream.youtube.clone(),
            source: Source::LiveProbe,
            mode: log_mode(self.mode),
            due: self.due,
            start: self.start,
            duration_ms: u64::try_from(self.took.as_millis()).unwrap_or(u64::MAX),
            requests: 1,
            status: self.http,
            outcome: self.outcome,
            listed: usize::from(self.outcome == PollOutcome::Ok),
            new: Vec::new(),
            backoff_until: self.backoff_until,
            item: Some(self.item),
        })
    }
}

/// How a request went whose watch page said `status`.
pub fn status_outcome(status: &Status) -> PollOutcome {
    match status {
        Status::Unknown(Unknown::Limited) => PollOutcome::Throttled,
        Status::Unknown(Unknown::Network) => PollOutcome::Network,
        Status::Unknown(Unknown::Unreadable) => PollOutcome::Parse,
        Status::Gone { .. } => PollOutcome::Absent,
        Status::Unknown(Unknown::SignIn)
        | Status::Live(_)
        | Status::Upcoming { .. }
        | Status::Station
        | Status::Ended { .. } => PollOutcome::Ok,
    }
}

/// How the read of a watch page went, and its HTTP status.
fn page_outcome(read: bool, error: Option<&Error>) -> (PollOutcome, Option<u16>) {
    match error {
        _ if read => (PollOutcome::Ok, Some(200)),
        Some(error) if error.is_throttled() => (PollOutcome::Throttled, error.status()),
        Some(Error::Response { .. }) => (PollOutcome::Parse, Some(200)),
        Some(error) if error.status().is_some() => (PollOutcome::Network, error.status()),
        Some(Error::Transport { .. }) => (PollOutcome::Network, None),
        _ => (PollOutcome::Storage, None),
    }
}

pub fn log_mode(mode: monitor::Mode) -> Mode {
    match mode {
        monitor::Mode::Foreground => Mode::Foreground,
        monitor::Mode::Tray => Mode::Tray,
    }
}

/// Logs a job that was queued, or queued again.
pub fn queued(job: &queue::Job) {
    emit(Event::Job(Job::new(JobEvent::Queued, job, None)));
}

/// Logs the end of one attempt of `job`, which the queue has recorded.
pub fn ran(job: &queue::Job, run: Run) {
    emit(Event::Job(Job::new(JobEvent::Ran, job, Some(run))));
}
