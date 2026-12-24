//! Setlist checks of the `Setlists` row: a plain list of due times from the broadcast end, run
//! one at a time under the retry limits of the `Retries` row.
//!
//! [`sync`] records each tagged broadcast's end and tag from the Archive and the Workspace.
//! [`run_next`] claims the check due first and records how it ended. A check by hand runs at
//! once through [`refresh`] and consumes the checks already due. A success clears the failure
//! streak, so a round's attempts limit the retries of one failing check.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use super::{Account, Context, Failure, Purpose, Result, State, next_retry};
use crate::archive::order::{self, Dates};
use crate::archive::{Archive, Item, ItemId, Tab};
use crate::index::Workspace;
use crate::lock;
use crate::promotion;
use crate::youtube::Backoff;
use crate::youtube::setlists::{Failed, Fetch, Stats, collect, suggests_singing};

/// Checks after the broadcast end.
pub const POINTS: [SignedDuration; 7] = [
    SignedDuration::from_mins(10),
    SignedDuration::from_mins(30),
    SignedDuration::from_hours(1),
    SignedDuration::from_hours(2),
    SignedDuration::from_hours(10),
    SignedDuration::from_hours(24),
    SignedDuration::from_hours(48),
];
/// A high-confidence source found this long after the end ends the schedule.
const SECURED_AFTER: SignedDuration = SignedDuration::from_hours(1);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub item: ItemId,
    /// The schedule from the broadcast end was set. Until then `due` is empty.
    pub scheduled: bool,
    /// The broadcast still airs, so its end will start the schedule.
    pub airing: bool,
    /// When the broadcast ended. `None` before it ended, or when it was found too late to know.
    pub ended: Option<Timestamp>,
    /// Scheduled checks that have not run, earliest first.
    pub due: Vec<Timestamp>,
    /// The `singing` tag is on, so due checks run while automation is on.
    pub on: bool,
    /// When the person asked for a check that has not run yet.
    pub manual: Option<Timestamp>,
    /// A check completed. Later checks read only the first comment page.
    pub collected: bool,
    pub retry: Retry,
}

/// The retry state of the current round.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retry {
    /// Attempts spent since the round began or the last success.
    pub attempts: u32,
    pub first_failure: Option<Timestamp>,
    /// When a failed check runs again.
    pub at: Option<Timestamp>,
    pub failure: Option<Failure>,
    pub detail: Option<String>,
    /// The session that a check blocked on a sign-in waits to change from.
    pub session: Option<u64>,
    /// The context the last attempt ended in. The next starts in it while someone is signed in.
    pub context: Context,
    /// The [`Account::sign_in`] that the last attempt started under.
    pub sign_in: Option<u64>,
    /// The round failed for good. Only a check by hand starts another.
    pub ended: bool,
}

impl Default for Retry {
    fn default() -> Self {
        Self {
            attempts: 0,
            first_failure: None,
            at: None,
            failure: None,
            detail: None,
            session: None,
            context: Context::Anonymous,
            sign_in: None,
            ended: false,
        }
    }
}

impl Check {
    fn new(item: ItemId) -> Self {
        Self {
            item,
            scheduled: false,
            airing: false,
            ended: None,
            due: Vec::new(),
            on: false,
            manual: None,
            collected: false,
            retry: Retry::default(),
        }
    }

    /// When the next check may run. Due checks wait while `automatic` is false or the tag is off.
    pub fn next(&self, automatic: bool) -> Option<Timestamp> {
        if self.retry.session.is_some() {
            return None;
        }
        let scheduled = (automatic && self.on && !self.retry.ended)
            .then(|| self.retry.at.or(self.due.first().copied()))
            .flatten();
        // A failed check by hand retries whether or not automatic checks run.
        let manual = (self.manual).map(|manual| self.retry.at.map_or(manual, |at| at.max(manual)));
        match (manual, scheduled) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Where a check by hand stands: waiting or failed while one is asked for, else the failure
    /// that ended the round, which an automatic round shows too, else idle.
    pub fn manual_state(&self) -> Manual {
        match (self.manual, self.retry.failure) {
            (Some(_), Some(failure)) => Manual::Failed {
                failure,
                retrying: true,
            },
            (Some(_), None) => Manual::Waiting,
            (None, Some(failure)) if self.retry.ended => Manual::Failed {
                failure,
                retrying: false,
            },
            (None, _) => Manual::Idle,
        }
    }

    /// Asks for a check by hand at `at`. It runs now instead of a pending retry, under the same
    /// budget, and a round that failed for good starts again. Until it fails, no failure shows,
    /// except the sign-in it still waits for.
    fn ask(&mut self, at: Timestamp) {
        self.manual = Some(at);
        self.retry.at = None;
        if self.retry.session.is_none() {
            self.retry.failure = None;
            self.retry.detail = None;
        }
        if self.retry.ended {
            self.retry = Retry {
                context: self.retry.context,
                ..Retry::default()
            };
        }
    }

    /// The checks from `ended` that are still to run at `now`. Overdue ones combine into one now,
    /// and a broadcast found more than 48 hours after its end gets that one check only.
    fn schedule(&mut self, ended: Timestamp, now: Timestamp) {
        self.scheduled = true;
        self.airing = false;
        self.ended = Some(ended);
        let points = POINTS.map(|point| ended + point);
        let overdue = points.iter().any(|point| *point <= now);
        self.due = overdue
            .then_some(now)
            .into_iter()
            .chain(points.into_iter().filter(|point| *point > now))
            .collect();
    }
}

/// What a check by hand shows while the person follows it. See [`Check::manual_state`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Manual {
    /// None is asked for, and no round ended failing.
    Idle,
    /// One waits for its turn or runs.
    Waiting,
    /// Its last attempt failed. While `retrying`, it runs again by itself. Otherwise the round
    /// ended, until the next check by hand.
    Failed { failure: Failure, retrying: bool },
}

/// What the Archive and the Workspace say of a broadcast.
struct Seen {
    airing: bool,
    /// When its recording ended.
    recorded: Option<Timestamp>,
}

/// Records each broadcast's end and effective `singing` tag, and forgets checks of items that
/// left the Archive. Uploads and Shorts get no automatic check. A broadcast is checked
/// automatically when the person turned its tag on, or when it was found new or has saved
/// media, and its title suggests the tag.
pub fn sync(archive: &Archive, workspace: &mut Workspace, now: Timestamp) -> Result<()> {
    workspace.atomically(|workspace| observe_all(archive, workspace, now))
}

fn observe_all(archive: &Archive, workspace: &mut Workspace, now: Timestamp) -> Result<()> {
    let catalog = archive.catalog();
    let checks: HashMap<ItemId, Check> = workspace
        .setlist_checks()?
        .into_iter()
        .map(|check| (check.item, check))
        .collect();
    for item in checks.keys() {
        if !catalog.items.contains_key(item) {
            workspace.delete_setlist_check(*item)?;
        }
    }
    let live: HashSet<&str> = (catalog.channels.values())
        .flat_map(|channel| channel.record.orders())
        .filter(|order| order.tab == Tab::Live)
        .flat_map(|order| order.videos.iter().map(String::as_str))
        .collect();
    let mut dates = None;
    for (id, entry) in &catalog.items {
        let item = &entry.record;
        let Some(video) = item.youtube_source() else {
            continue;
        };
        if item.live.is_none() && !live.contains(video.id.as_str()) {
            continue;
        }
        let explicit = catalog.music.setlists.get(id).and_then(|s| s.singing);
        let singing = explicit.unwrap_or_else(|| suggests_singing(&item.title));
        let existing = checks.get(id);
        if !singing && existing.is_none() {
            continue;
        }
        let on = singing
            && (explicit == Some(true) || !item.versions().is_empty() || workspace.is_new(*id)?);
        let look = |workspace: &Workspace| look(workspace, item);
        let listed_end = |workspace: &Workspace| listed_end(workspace, item, &mut dates);
        observe(workspace, *id, existing, on, look, listed_end, now)?;
    }
    Ok(())
}

fn look(workspace: &Workspace, item: &Item) -> Result<Seen> {
    let progress = workspace.promotion(item.id())?;
    let recorded = progress.as_ref().map(|progress| progress.ended);
    let recording = (workspace.job(item.id(), Purpose::Record)?)
        .is_some_and(|record| record.state == State::Running);
    // A capture holds checks until it is ready for analysis. A recording ended its broadcast
    // even when no listing showed that.
    let airing = recording
        || !promotion::ready(item, progress.as_ref())
        || (recorded.is_none()
            && (workspace.discovery(item.id())?).is_some_and(|d| d.broadcast.is_some()));
    Ok(Seen { airing, recorded })
}

/// The end that `item`'s start, else its publication date, and its length imply. Reads `dates`
/// once for all items.
fn listed_end(
    workspace: &Workspace,
    item: &Item,
    dates: &mut Option<Dates>,
) -> Result<Option<Timestamp>> {
    let Some(seconds) = item.duration else {
        return Ok(None);
    };
    let dates = match dates {
        Some(dates) => dates,
        None => dates.insert(workspace.dates()?),
    };
    Ok((dates.of(item))
        .and_then(|date| order::earliest(&date))
        .map(|start| start + SignedDuration::from_secs(i64::from(seconds))))
}

/// Records whether the tag is `on`. Calls `look` only while the check waits for its broadcast's
/// end, and `listed_end` only for a broadcast found after its end without a recording.
fn observe(
    workspace: &mut Workspace,
    item: ItemId,
    existing: Option<&Check>,
    on: bool,
    look: impl FnOnce(&Workspace) -> Result<Seen>,
    listed_end: impl FnOnce(&Workspace) -> Result<Option<Timestamp>>,
    now: Timestamp,
) -> Result<()> {
    if existing.is_none() && !on {
        return Ok(());
    }
    let mut check = existing.cloned().unwrap_or_else(|| Check::new(item));
    // A check by hand records nothing until the tag turns on. A scheduled one never restarts.
    if !check.scheduled && (on || check.airing) {
        let seen = look(workspace)?;
        if seen.airing {
            check.airing = true;
        } else if check.airing {
            // The stream left Live, or its recording ended.
            let ended = seen.recorded.filter(|ended| *ended <= now);
            check.schedule(ended.unwrap_or(now), now);
        } else {
            // Found after the end.
            let ended = match seen.recorded {
                Some(ended) => Some(ended),
                None => listed_end(workspace)?,
            };
            match ended {
                Some(ended) => check.schedule(ended, now),
                None => {
                    check.scheduled = true;
                    check.due = vec![now];
                }
            }
        }
    }
    check.on = on;
    if existing != Some(&check) {
        workspace.put_setlist_check(&check)?;
    }
    Ok(())
}

/// Runs a check of `item` now, as the person asked. It consumes the checks already due, and
/// starts a new round once the last one failed for good. A check blocked on a sign-in stays so.
pub fn refresh(workspace: &mut Workspace, item: ItemId, now: Timestamp) -> Result<Check> {
    let mut check = workspace
        .setlist_check(item)?
        .unwrap_or_else(|| Check::new(item));
    check.ask(now);
    workspace.put_setlist_check(&check)?;
    Ok(check)
}

/// How a check ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The sources were saved. `high` when a high-confidence source was present.
    Done {
        high: bool,
    },
    Failed(Failed),
    /// The item has no YouTube video, so the round ends.
    Unsupported,
    /// The app stopped or the Archive went away. Runs again and spends nothing.
    Interrupted,
}

/// Reads `item`'s sources through `fetch` without a lock, then saves them. Locks `archive`
/// before `workspace`.
#[expect(clippy::too_many_arguments, reason = "one per lock and collaborator")]
pub fn read_and_save(
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    item: ItemId,
    first: bool,
    start: Context,
    fetch: &mut dyn Fetch,
    now: Timestamp,
    stats: &mut Stats,
) -> (Outcome, Context) {
    let video = lock(archive)
        .catalog()
        .items
        .get(&item)
        .and_then(|entry| entry.record.youtube_source())
        .map(|source| source.id.clone());
    let Some(video) = video else {
        return (Outcome::Unsupported, start);
    };
    let collected = collect(&video, first, start, fetch, now, stats);
    let ended = if stats.signed_in {
        Context::SignedIn
    } else {
        Context::Anonymous
    };
    let outcome = match collected {
        Ok(collected) => {
            let mut archive = lock(archive);
            let mut workspace = lock(workspace);
            match archive.save_setlist_sources(item, collected.observations, &mut workspace) {
                Ok(_) => Outcome::Done {
                    high: collected.high,
                },
                Err(error) => Outcome::Failed(Failed::Storage(error.to_string())),
            }
        }
        Err(Failed::Stopped) => Outcome::Interrupted,
        Err(failed) => Outcome::Failed(failed),
    };
    (outcome, ended)
}

/// What [`run_next`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Ran(Check),
    At(Timestamp),
    Idle,
}

/// Claims the check due first and runs `work` on it without a lock, with whether it is the first
/// collection and the context it starts in. `automatic` lets scheduled checks run. A check waits
/// for the backoff of the context it starts in, and of the signed-in one too while its last
/// attempt ended signed in.
pub fn run_next(
    workspace: &Mutex<Workspace>,
    anonymous: &Mutex<Backoff>,
    signed_in: &Mutex<Backoff>,
    account: &dyn Account,
    automatic: bool,
    clock: impl Fn() -> Timestamp,
    work: impl FnOnce(&Check, bool, Context) -> (Outcome, Context),
) -> Result<Next> {
    let started = clock();
    let anonymous_until = lock(anonymous).until(started);
    let signed_in_until = lock(signed_in).until(started);
    let sign_in = account.sign_in();
    let start = |check: &Check| check.retry.context.resume(sign_in.is_some());
    let at = |check: &Check| {
        let backoff = (check.retry.context).backoff(start(check), anonymous_until, signed_in_until);
        Some(check.next(automatic)?.max(backoff.unwrap_or(started)))
    };
    let mut check = {
        let mut workspace = lock(workspace);
        let checks = workspace.setlist_checks()?;
        // Overdue checks all run at `started`, so the one due first goes first.
        let Some(mut check) = (checks.iter())
            .filter_map(|check| Some((at(check)?, check)))
            .filter(|(at, _)| *at <= started)
            .min_by_key(|(at, check)| (*at, check.next(automatic), check.item))
            .map(|(_, check)| check.clone())
        else {
            return Ok(checks
                .iter()
                .filter_map(at)
                .min()
                .map_or(Next::Idle, Next::At));
        };
        check.retry.attempts += 1;
        check.retry.context = start(&check);
        check.retry.sign_in = sign_in;
        workspace.put_setlist_check(&check)?;
        check
    };
    let (outcome, context) = work(&check, !check.collected, check.retry.context);
    let now = clock();
    let mut workspace = lock(workspace);
    // A check by hand may have arrived meanwhile.
    if let Some(current) = workspace.setlist_check(check.item)? {
        check.manual = current.manual;
        check.on = current.on;
    }
    finish(&mut check, outcome, context, account, started, now);
    // A check by hand asked for during the attempt still runs now, whatever the attempt left.
    if let Some(asked) = check.manual.filter(|manual| *manual > started) {
        check.ask(asked);
    }
    workspace.put_setlist_check(&check)?;
    Ok(Next::Ran(check))
}

fn finish(
    check: &mut Check,
    outcome: Outcome,
    context: Context,
    account: &dyn Account,
    started: Timestamp,
    now: Timestamp,
) {
    let retry = &mut check.retry;
    let failed = match outcome {
        Outcome::Unsupported => {
            check.manual = check.manual.filter(|manual| *manual > started);
            retry.failure = Some(Failure::Unsupported);
            retry.at = None;
            retry.ended = true;
            check.due.clear();
            return;
        }
        Outcome::Interrupted | Outcome::Failed(Failed::Stopped) => {
            retry.attempts = retry.attempts.saturating_sub(1);
            return;
        }
        Outcome::Done { high } => {
            check.due.retain(|due| *due > started);
            check.manual = check.manual.filter(|manual| *manual > started);
            check.collected = true;
            *retry = Retry {
                context,
                sign_in: retry.sign_in,
                ..Retry::default()
            };
            if high
                && check
                    .ended
                    .is_some_and(|ended| started >= ended + SECURED_AFTER)
            {
                check.due.clear();
            }
            return;
        }
        Outcome::Failed(failed) => failed,
    };
    retry.context = context;
    retry.detail = Some(format!("{failed:?}"));
    let failure = match failed {
        Failed::Limited(_) => Failure::Limited,
        Failed::Unavailable => Failure::Unavailable,
        Failed::SignInRequired | Failed::Expired => Failure::SignInRequired,
        Failed::NotEntitled => Failure::NotEntitled,
        Failed::Status(_)
        | Failed::Network(_)
        | Failed::Unreadable(_)
        | Failed::Storage(_)
        | Failed::Stopped => Failure::Other,
    };
    retry.failure = Some(failure);
    let refund = |retry: &mut Retry| retry.attempts = retry.attempts.saturating_sub(1);
    let next = match failure {
        Failure::Limited => {
            refund(retry);
            Some(now)
        }
        Failure::SignInRequired => {
            let session = account.session();
            let sign_in = account.sign_in();
            if sign_in.is_some() && retry.sign_in != sign_in {
                // Someone signed in during the attempt.
                refund(retry);
                retry.context = Context::SignedIn;
                Some(now)
            } else {
                refund(retry);
                retry.session = Some(session);
                retry.at = None;
                return;
            }
        }
        Failure::Unavailable => {
            let first = *retry.first_failure.get_or_insert(now);
            next_retry(failure, retry.attempts, first, now, "")
        }
        Failure::Other => {
            let first = *retry.first_failure.get_or_insert(now);
            let seed = format!("{}:setlist:{}", check.item, retry.attempts);
            next_retry(failure, retry.attempts, first, now, &seed)
        }
        _ => None,
    };
    match next {
        Some(at) => retry.at = Some(at),
        None => {
            check.manual = check.manual.filter(|manual| *manual > started);
            retry.at = None;
            retry.ended = true;
            check.due.clear();
        }
    }
}

/// Runs every check blocked on another session, without spending an attempt.
pub fn account_changed(
    workspace: &mut Workspace,
    account: &dyn Account,
    now: Timestamp,
) -> Result<()> {
    let session = account.session();
    for mut check in workspace.setlist_checks()? {
        if check
            .retry
            .session
            .is_some_and(|blocked| blocked != session)
        {
            check.retry.session = None;
            check.retry.at = Some(now);
            workspace.put_setlist_check(&check)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "setlists_tests.rs"]
mod tests;
