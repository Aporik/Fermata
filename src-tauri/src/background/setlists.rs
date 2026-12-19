//! The setlist thread: records each tagged broadcast's end and runs due setlist checks one at a
//! time, through free slots of the InnerTube pacer. Scheduled checks run only while automation
//! is on, and checks by hand run whether or not it is.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use fermata_core::archive::ItemId;
use fermata_core::diagnostics::{Event, Poll, PollOutcome, Setlist, SetlistOutcome, Source};
use fermata_core::monitor::Mode;
use fermata_core::queue;
use fermata_core::queue::setlists::{self, Next, Outcome};
use fermata_core::youtube::account::Account as SaveAccount;
use fermata_core::youtube::catalog::members::SignedIn;
use fermata_core::youtube::setlists::{Failed, Paced, Refused, Sent, Stats};
use jiff::{SignedDuration, Timestamp};

use super::{Background, RECONNECT, RETRY};
use crate::account::Account;
use crate::diagnostics;
use crate::media::{Library, lock};

/// How long the thread waits at most before it reads broadcasts and tags again.
const RESYNC: SignedDuration = SignedDuration::from_mins(1);

/// What the check that just ran did, for its log line.
struct Ran {
    item: ItemId,
    manual: bool,
    first: bool,
    start: Timestamp,
    took_ms: u64,
    outcome: Outcome,
    stats: Stats,
    sources: usize,
}

impl Background {
    pub(super) fn run_setlists(
        self: &Arc<Self>,
        account: &Arc<Account>,
        signing: &Arc<dyn SaveAccount + Send>,
        signed_in: &Arc<SignedIn>,
    ) {
        let mut session = None;
        while !self.is_stopping() {
            let (state, generation) = self.snapshot();
            let library = state.library.clone();
            let automatic = state.automation;
            drop(state);
            let Some(library) = library else {
                self.wait(generation, None);
                continue;
            };
            if !library.refresh_connection() {
                self.wait(generation, Some(Timestamp::now() + RECONNECT));
                continue;
            }
            let synced = {
                let archive = lock(&library.archive);
                let mut workspace = lock(&library.workspace);
                let current = queue::Account::session(&**account);
                setlists::sync(&archive, &mut workspace, Timestamp::now())
                    .and_then(|()| {
                        if session == Some(current) {
                            return Ok(());
                        }
                        setlists::account_changed(&mut workspace, &**account, Timestamp::now())
                    })
                    // A failed sync looks at the session again next time.
                    .inspect(|()| session = Some(current))
            };
            if let Err(error) = synced {
                eprintln!("setlists: {error}");
                self.wait(generation, Some(Timestamp::now() + RETRY));
                continue;
            }
            let mut ran = None;
            let next = setlists::run_next(
                &library.workspace,
                &self.backoff,
                signed_in.backoff(),
                &**account,
                automatic,
                Timestamp::now,
                |check, first, context| {
                    let stopping = self.clone();
                    let mut fetch = Paced::new(
                        self.pacer.clone(),
                        self.backoff.clone(),
                        signing.clone(),
                        Box::new(move || stopping.is_stopping()),
                    );
                    let mut stats = Stats::default();
                    let start = Timestamp::now();
                    let began = Instant::now();
                    let (outcome, context) = setlists::read_and_save(
                        &library.archive,
                        &library.workspace,
                        check.item,
                        first,
                        context,
                        &mut fetch,
                        start,
                        &mut stats,
                    );
                    let outcome = match outcome {
                        // Saving into a vanished Archive fails like any other write.
                        Outcome::Failed(Failed::Storage(_)) if !library.refresh_connection() => {
                            Outcome::Interrupted
                        }
                        outcome => outcome,
                    };
                    self.requests
                        .fetch_add(fetch.sent.len() as u64, Ordering::Relaxed);
                    log_requests(&library, check.item, self.mode(), &fetch.sent);
                    ran = Some(Ran {
                        item: check.item,
                        manual: check.manual.is_some_and(|manual| manual <= start),
                        first,
                        start,
                        took_ms: u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
                        outcome: outcome.clone(),
                        stats,
                        sources: sources(&library, check.item),
                    });
                    (outcome, context)
                },
            );
            match next {
                Ok(Next::Ran(check)) => {
                    if let Some(ran) = ran {
                        log_check(ran, &check, automatic);
                    }
                }
                // A tag change or a check by hand wakes this thread, but nothing does when a
                // broadcast ends, so it syncs again at least every `RESYNC`.
                Ok(Next::At(at)) => {
                    self.wait(generation, Some(at.min(Timestamp::now() + RESYNC)));
                }
                Ok(Next::Idle) => self.wait(generation, Some(Timestamp::now() + RESYNC)),
                Err(error) => {
                    eprintln!("setlists: {error}");
                    self.wait(generation, Some(Timestamp::now() + RETRY));
                }
            }
        }
    }
}

fn sources(library: &Library, item: ItemId) -> usize {
    let archive = lock(&library.archive);
    archive
        .catalog()
        .music
        .sources
        .get(&item)
        .map_or(0, |sources| sources.sources().len())
}

/// Logs each request of a check as a `setlist` poll, which counts in the InnerTube budget.
fn log_requests(library: &Library, item: ItemId, mode: Mode, sent: &[Sent]) {
    let Some((channel, youtube)) = owner(library, item) else {
        return;
    };
    for sent in sent {
        let outcome = match &sent.result {
            Ok(_) => PollOutcome::Ok,
            Err(Refused::Limited(_)) => PollOutcome::Throttled,
            Err(Refused::Network(_) | Refused::Status(_)) => PollOutcome::Network,
            Err(Refused::SignedOut | Refused::Stopped) => continue,
        };
        diagnostics::emit(Event::Poll(Poll {
            channel,
            youtube: youtube.clone(),
            source: Source::Setlist,
            mode: match mode {
                Mode::Foreground => fermata_core::diagnostics::Mode::Foreground,
                Mode::Tray => fermata_core::diagnostics::Mode::Tray,
            },
            due: sent.start,
            start: sent.start,
            duration_ms: u64::try_from(sent.took.as_millis()).unwrap_or(u64::MAX),
            requests: 1,
            status: sent.status,
            outcome,
            listed: 0,
            new: Vec::new(),
            backoff_until: sent.backoff_until,
            item: Some(item),
        }));
    }
}

fn owner(library: &Library, item: ItemId) -> Option<(fermata_core::archive::ChannelId, String)> {
    let archive = lock(&library.archive);
    let catalog = archive.catalog();
    let owner = catalog.items.get(&item)?.owner;
    let youtube = (catalog.channels.get(&owner))
        .and_then(|channel| {
            (channel.record.sources().iter())
                .find(|source| source.provider == fermata_core::archive::Provider::Youtube)
        })
        .map(|source| source.id.clone())
        .unwrap_or_default();
    Some((owner, youtube))
}

fn log_check(ran: Ran, check: &setlists::Check, automatic: bool) {
    let (outcome, high) = match &ran.outcome {
        Outcome::Done { high } => (SetlistOutcome::Done, *high),
        Outcome::Failed(failed) => (
            match failed {
                Failed::Limited(_) => SetlistOutcome::Throttled,
                Failed::Unavailable => SetlistOutcome::Unavailable,
                Failed::SignInRequired | Failed::Expired => SetlistOutcome::SignIn,
                Failed::NotEntitled => SetlistOutcome::NotEntitled,
                Failed::Status(_) | Failed::Network(_) => SetlistOutcome::Network,
                Failed::Unreadable(_) => SetlistOutcome::Parse,
                Failed::Storage(_) => SetlistOutcome::Storage,
                Failed::Stopped => SetlistOutcome::Interrupted,
            },
            false,
        ),
        Outcome::Unsupported => (SetlistOutcome::Unsupported, false),
        Outcome::Interrupted => (SetlistOutcome::Interrupted, false),
    };
    diagnostics::emit(Event::Setlist(Setlist {
        item: ran.item,
        manual: ran.manual,
        first: ran.first,
        start: ran.start,
        duration_ms: ran.took_ms,
        outcome,
        high,
        requests: ran.stats.requests,
        bytes: ran.stats.bytes,
        pages: ran.stats.pages,
        extra_pages: ran.stats.extra_pages,
        extra_found: ran.stats.extra_found,
        reply_pages: ran.stats.reply_pages,
        sources: ran.sources,
        signed_in: ran.stats.signed_in,
        attempts: check.retry.attempts,
        next: check.next(automatic),
    }));
}
