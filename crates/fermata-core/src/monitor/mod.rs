//! Background polling of subscribed YouTube channels.
//!
//! [`Monitor::step`] sends at most one request: a poll of a feed or a Live tab, or one page of a
//! sweep. Every listing goes through the catalog, which saves the items and records each one's
//! [`Class`] in the Workspace. P14's rules read those classes. Nothing here queues a job.

mod discovery;
mod schedule;

use std::sync::{Mutex, MutexGuard};

use jiff::Timestamp;

use crate::archive::{Archive, ChannelId, SourceId, Tab};
use crate::index::Workspace;
use crate::youtube::catalog::{Error, Scan, ScanMode, Transport};

pub use discovery::{Class, Discovery, Listing, Sighting, class};
pub use schedule::{Backoff, Mode, Next, Outcome, Poll, Schedule, Sweep, Task};

/// Polls subscribed sources on the [`Schedule`] and runs their sweeps one page at a time.
pub struct Monitor {
    schedule: Schedule,
    /// The sweep at the front of the schedule's line, between its pages.
    sweep: Option<(SourceId, Sweep, Scan)>,
    requests: u64,
}

impl Monitor {
    pub fn new(mode: Mode) -> Self {
        Self {
            schedule: Schedule::new(mode),
            sweep: None,
            requests: 0,
        }
    }

    pub fn mode(&self) -> Mode {
        self.schedule.mode()
    }

    pub fn set_mode(&mut self, mode: Mode, now: Timestamp) {
        self.schedule.set_mode(mode, now);
    }

    /// Polls every source once more, such as after waking from sleep.
    pub fn catch_up(&mut self, now: Timestamp) {
        self.schedule.catch_up(now);
    }

    /// Requests sent since this monitor started.
    pub fn requests(&self) -> u64 {
        self.requests
    }

    /// Sends the next request if one is due, and returns when to call again. `None` means no
    /// source is subscribed. `claim` holds a channel for the request, and `None` from it means a
    /// manual scan holds the channel. Locks `archive` before `workspace`.
    ///
    /// An error is returned after the schedule has recorded it, so the caller only reports it.
    pub fn step<G>(
        &mut self,
        now: Timestamp,
        transport: &mut impl Transport,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        backoff: &Mutex<Backoff>,
        claim: impl FnOnce(ChannelId) -> Option<G>,
    ) -> Result<Option<Timestamp>, Error> {
        self.sync(&lock(archive), &lock(workspace), now)?;
        let blocked = lock(backoff).until(now);
        let task = match self.schedule.next(now, blocked) {
            Next::Idle => return Ok(None),
            Next::At(at) => return Ok(Some(at)),
            Next::Run(task) => task,
        };
        let channel = self
            .schedule
            .channel(task.source())
            .expect("the schedule runs only watched sources");
        let Some(_claim) = claim(channel) else {
            self.schedule.finished(&task, Outcome::Busy, now);
            return Ok(Some(now));
        };
        self.requests += 1;
        let result = self.run(&task, channel, now, transport, archive, workspace);
        let outcome = match &result {
            Ok(outcome) => {
                lock(backoff).succeeded();
                *outcome
            }
            Err(error) if error.is_throttled() => {
                lock(backoff).throttled(now);
                Outcome::Throttled
            }
            Err(_) => match task {
                Task::Poll {
                    poll: Poll::Feed, ..
                } => Outcome::Gap,
                _ => Outcome::Failed,
            },
        };
        if matches!(task, Task::Sweep { .. })
            && !matches!(outcome, Outcome::More | Outcome::Throttled)
        {
            self.sweep = None;
        }
        self.schedule.finished(&task, outcome, now);
        result.map(|_| Some(now))
    }

    fn sync(
        &mut self,
        archive: &Archive,
        workspace: &Workspace,
        now: Timestamp,
    ) -> Result<(), Error> {
        let mut watched = Vec::new();
        for id in workspace.subscribed_channels()? {
            let Some(entry) = archive.catalog().channels.get(&id) else {
                continue;
            };
            for source in entry.record.sources() {
                let live_tab = !entry.record.order(source, Tab::Live).is_empty();
                let last_full = workspace.source_scanned_at(source)?;
                self.schedule.watch(id, source, live_tab, last_full, now);
                watched.push(source);
            }
        }
        self.schedule.retain(&watched);
        Ok(())
    }

    fn run(
        &mut self,
        task: &Task,
        channel: ChannelId,
        now: Timestamp,
        transport: &mut impl Transport,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
    ) -> Result<Outcome, Error> {
        match task {
            Task::Poll { source, poll } => {
                let mode = match poll {
                    Poll::Live => ScanMode::Live,
                    Poll::Feed => ScanMode::Feed,
                };
                let scan = Scan::with_mode(channel, source, mode);
                let (page, _) = page(scan, now, transport, archive, workspace)?;
                let Some(page) = page else {
                    return Ok(Outcome::Done);
                };
                if *poll == Poll::Live {
                    return Ok(Outcome::Done);
                }
                let mut workspace = lock(workspace);
                let previous = workspace.feed_checkpoint(source)?;
                workspace.set_feed_checkpoint(source, &page.videos)?;
                let continuous = previous.is_some_and(|previous| {
                    page.videos.is_empty() || page.videos.iter().any(|id| previous.contains(id))
                });
                Ok(if continuous {
                    Outcome::Done
                } else {
                    Outcome::Gap
                })
            }
            Task::Sweep { source, sweep } => {
                let scan = match self.sweep.take() {
                    Some((current, kind, scan)) if &current == source && kind == *sweep => scan,
                    _ => Scan::with_mode(
                        channel,
                        source,
                        match sweep {
                            Sweep::Recent => ScanMode::Recent,
                            Sweep::Full => ScanMode::Full,
                        },
                    ),
                };
                let (_, next) = page(scan, now, transport, archive, workspace)?;
                match next {
                    Some(scan) => {
                        self.sweep = Some((source.clone(), *sweep, scan));
                        Ok(Outcome::More)
                    }
                    None => {
                        if *sweep == Sweep::Full {
                            lock(workspace).mark_source_scanned(source, now)?;
                        }
                        Ok(Outcome::Done)
                    }
                }
            }
        }
    }
}

/// Fetches and saves one page of `scan` without holding a lock during the request. Returns the
/// page, and the scan when more pages follow.
fn page(
    scan: Scan,
    now: Timestamp,
    transport: &mut impl Transport,
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
) -> Result<(Option<crate::youtube::catalog::Page>, Option<Scan>), Error> {
    let Some(prepared) = scan.prepare(&lock(archive))? else {
        return Ok((None, None));
    };
    let fetched = prepared.fetch_at(transport, now)?;
    let mut archive = lock(archive);
    let (page, next) = fetched.commit(&mut archive, &mut lock(workspace))?;
    Ok((Some(page), (!next.is_done()).then_some(next)))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}

#[cfg(test)]
mod tests;
