//! Durable jobs that save YouTube items, with the retry limits of the `Retries` row of the
//! roadmap.
//!
//! The save button calls [`enqueue`] with [`Origin::User`], and [`crate::rules`] calls it with
//! [`Origin::Rule`] and [`Origin::Batch`]. One runner calls [`run_next`] in a loop: it claims the job that is due first,
//! runs it outside every lock, and records how it ended. Chat replays run apart from it, one at a
//! time for each account context, through [`run_chat`]. Jobs live in the Workspace, so a restart
//! resumes them through [`recover`]. One job exists per item and [`Purpose`]. Each save by hand
//! after it ended starts a new round with a fresh attempt budget.
//!
//! An attempt is spent when a job is claimed, before any request. Failures that the `Retries`
//! row says spend nothing give the attempt back.

pub mod setlists;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::Mutex;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::archive::{AttachmentKind, Item, ItemId, order};
use crate::fnv1a;
use crate::index::{self, Workspace};
use crate::lock;
use crate::promotion;
use crate::rules::{BatchId, RuleId};
use crate::youtube::Backoff;
use crate::youtube::catalog::Broadcast;
use crate::youtube::download::{self, DownloadError, FailureReason, Quality};

const UNAVAILABLE: [SignedDuration; 3] = [
    SignedDuration::from_hours(1),
    SignedDuration::from_hours(24),
    SignedDuration::from_hours(72),
];
const OTHER: [SignedDuration; 7] = [
    SignedDuration::from_mins(5),
    SignedDuration::from_mins(15),
    SignedDuration::from_mins(45),
    SignedDuration::from_hours(2),
    SignedDuration::from_hours(6),
    SignedDuration::from_hours(12),
    SignedDuration::from_hours(24),
];
const OTHER_ATTEMPTS: u32 = 8;
const OTHER_WINDOW: SignedDuration = SignedDuration::from_hours(72);
const NOT_READY_EVERY: SignedDuration = SignedDuration::from_hours(1);
const NOT_READY_WINDOW: SignedDuration = SignedDuration::from_hours(7 * 24);
/// When an item without automatic captions is asked for them, after its video ended.
const CAPTIONS: [SignedDuration; 3] = [
    SignedDuration::from_hours(3),
    SignedDuration::from_hours(24),
    SignedDuration::from_hours(48),
];

/// The account that signed-in jobs use.
///
/// A job that fails as sign-in required waits while no account is signed in, and runs again once
/// [`Account::session`] changes and [`account_changed`] is called.
pub trait Account: Send + Sync {
    fn signed_in(&self) -> bool;
    /// Changes whenever the signed-in session changes, a refresh that renewed its cookies
    /// included.
    fn session(&self) -> u64;
    /// The current sign-in, or `None` while [`Account::signed_in`] is false. Changes only when
    /// the person signs in, imports cookies, picks another channel, or signs out, never on a
    /// refresh, and changes with [`Account::session`].
    fn sign_in(&self) -> Option<u64>;
}

/// Stands in for the account in tests.
#[cfg(test)]
pub(crate) struct NoAccount;

#[cfg(test)]
impl Account for NoAccount {
    fn signed_in(&self) -> bool {
        false
    }

    fn session(&self) -> u64 {
        0
    }

    fn sign_in(&self) -> Option<u64> {
        None
    }
}

/// One of the request contexts of the `Monitoring` row, each with its own backoff. A save's
/// request belongs to the signed-in context when it carries the account's cookies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Context {
    Anonymous,
    SignedIn,
}

impl Context {
    /// The context an attempt starts in after one that ended in `self`: signed in only while
    /// someone is.
    pub(crate) fn resume(self, signed_in: bool) -> Self {
        match self {
            Self::SignedIn if signed_in => Self::SignedIn,
            _ => Self::Anonymous,
        }
    }

    /// Until when an attempt that starts in `start`, after one that ended in `self`, waits for
    /// the contexts' backoffs. One that falls back to anonymous waits for both.
    pub(crate) fn backoff(
        self,
        start: Self,
        anonymous: Option<Timestamp>,
        signed_in: Option<Timestamp>,
    ) -> Option<Timestamp> {
        match (start, self) {
            (Self::SignedIn, _) => signed_in,
            (Self::Anonymous, Self::SignedIn) => anonymous.max(signed_in),
            (Self::Anonymous, Self::Anonymous) => anonymous,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub i64);

impl JobId {
    /// A job that the Workspace has not stored yet.
    pub(crate) const NEW: Self = Self(0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// The media with its captions and thumbnail. [`after_media`] then queues its chat replay.
    Media,
    /// Only the captions of an item whose media is saved, and its thumbnail when it holds none.
    Attachments,
    /// Only the full chat replay, added beside the item's earlier chat files. Runs through
    /// [`run_chat`], never in the save runner.
    Chat,
    /// A recording of a live or upcoming stream while it airs, which [`crate::live`] runs.
    Record,
    /// What follows a live capture: the post-live replay, the VOD, their comparison, and
    /// settling. Queued by [`hand_off`] once a capture ends.
    Promote,
}

/// What the save runner of [`run_next`] runs. A promotion runs there too, since it saves through
/// the same tools at the same pace. Recordings and chat replays have runners of their own.
const SAVES: [Purpose; 3] = [Purpose::Media, Purpose::Attachments, Purpose::Promote];

impl Purpose {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Media => "media",
            Self::Attachments => "attachments",
            Self::Chat => "chat",
            Self::Record => "record",
            Self::Promote => "promote",
        }
    }

    /// What saving `item` means: recording it when a channel's Live tab lists it as live or
    /// upcoming, and saving its media otherwise, as for a Premiere.
    pub fn save(workspace: &Workspace, item: ItemId, live_tab: bool) -> Result<Self> {
        let airing = workspace
            .discovery(item)?
            .is_some_and(|discovery| discovery.broadcast.is_some());
        Ok(if airing && live_tab {
            Self::Record
        } else {
            Self::Media
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// The person asked for it.
    User,
    /// A rule queued a new item.
    Rule(RuleId),
    /// A batch queued an old item. It runs only when no other job is due.
    Batch(BatchId),
    /// A live item's promotion queued it.
    Promotion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Runs at [`Job::at`].
    Waiting,
    Running,
    /// Waits for the account to change.
    Blocked,
    Done,
    /// Failed for good, or ran out of attempts. [`Job::failure`] says why.
    Ended,
    Cancelled,
}

impl State {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Ended => "ended",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn is_open(self) -> bool {
        matches!(self, Self::Waiting | Self::Running | Self::Blocked)
    }
}

/// Why an attempt failed, in the kinds the `Retries` row limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Failure {
    /// Private, deleted, or blocked.
    Unavailable,
    SignInRequired,
    /// Members-only, and the signed-in account is not a member.
    NotEntitled,
    /// A rate limit or bot check.
    Limited,
    /// Live, upcoming, or still processing.
    NotReady,
    /// yt-dlp cannot read YouTube any more.
    Outdated,
    /// A bundled program is missing, the item has no YouTube video, or YouTube turned its chat
    /// off.
    Unsupported,
    Other,
}

impl From<FailureReason> for Failure {
    fn from(reason: FailureReason) -> Self {
        match reason {
            FailureReason::MissingTool
            | FailureReason::NotYoutube
            | FailureReason::Station
            | FailureReason::ChatOff => Self::Unsupported,
            FailureReason::NotReady => Self::NotReady,
            FailureReason::Limited | FailureReason::BotCheck | FailureReason::ChatLimited => {
                Self::Limited
            }
            FailureReason::SignInRequired | FailureReason::Expired => Self::SignInRequired,
            FailureReason::Unavailable | FailureReason::NoChatReplay => Self::Unavailable,
            FailureReason::Outdated => Self::Outdated,
            FailureReason::AlreadySaving
            | FailureReason::FormatUnavailable
            | FailureReason::MergeFailed
            | FailureReason::Transient
            | FailureReason::NoMedia
            | FailureReason::Storage
            | FailureReason::MissingAttachments
            | FailureReason::ChatRejected
            | FailureReason::ChatNetwork
            | FailureReason::ChatChanged => Self::Other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Cancelled,
    /// Something outside the job stopped it, such as the Archive disconnecting. It runs again
    /// at once and spends nothing.
    Interrupted,
    Failed {
        reason: FailureReason,
        detail: String,
    },
    /// The item is a stream that is live now. A media save queues its recording at once, unless a
    /// batch owns it, and waits as not ready like any other job.
    Live {
        detail: String,
    },
    /// YouTube limited the signed-in context, which already backs off until `until`. Spends no
    /// attempt, waits for that backoff, and leaves the anonymous context's backoff alone.
    SignedInLimited {
        until: Timestamp,
        reason: FailureReason,
        detail: String,
    },
}

impl From<&DownloadError> for Outcome {
    fn from(error: &DownloadError) -> Self {
        let (reason, detail) = (error.reason(), error.to_string());
        match error {
            DownloadError::HeldBack(until) => Self::SignedInLimited {
                until: *until,
                reason,
                detail,
            },
            DownloadError::YtDlp {
                failure: download::Failure::Live,
                ..
            } => Self::Live { detail },
            _ => Self::Failed { reason, detail },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub item: ItemId,
    pub purpose: Purpose,
    /// Fixed once the job first runs in a round.
    pub quality: Quality,
    pub origin: Origin,
    pub state: State,
    /// When a waiting job runs.
    pub at: Option<Timestamp>,
    pub round: u32,
    /// Attempts spent in this round.
    pub attempts: u32,
    /// The first failure of this round that spent an attempt. Retry limits count from it.
    pub first_failure: Option<Timestamp>,
    /// Since when the item has not been ready: its scheduled start, or the first not-ready
    /// failure. Checks stop 7 days later.
    pub ready_from: Option<Timestamp>,
    pub failure: Option<Failure>,
    /// What the last failure was, precisely.
    pub reason: Option<FailureReason>,
    pub detail: Option<String>,
    /// The session that a blocked job waits to change from.
    pub session: Option<u64>,
    /// The context the running attempt started in, and once it ended, the one it ended in. The
    /// next attempt starts in it while someone is signed in, and anonymous otherwise.
    pub context: Context,
    /// The [`Account::sign_in`] that the last attempt started under. `None` when no one was
    /// signed in.
    pub sign_in: Option<u64>,
    /// This round has used its extra attempt after a yt-dlp update.
    pub extra: bool,
}

impl Job {
    /// Whether the job waits until its item, one of `hidden`, shows again: a save that a rule
    /// queued and that does not run. The rest of a saved item's work goes on.
    pub fn is_held(&self, hidden: &HashSet<ItemId>) -> bool {
        self.waits_while_hidden() && hidden.contains(&self.item)
    }

    /// Whether the job waits for a time that no failure of it set, as [`ask_captions`] plans.
    fn is_planned(&self, now: Timestamp) -> bool {
        self.state == State::Waiting && self.failure.is_none() && self.at.is_some_and(|at| at > now)
    }

    /// Whether [`Self::is_held`] turns on the item alone.
    pub fn waits_while_hidden(&self) -> bool {
        matches!(self.origin, Origin::Rule(_))
            && matches!(self.purpose, Purpose::Media | Purpose::Record)
            && matches!(self.state, State::Waiting | State::Blocked)
    }
}

/// When waiting jobs may start, from the request contexts' backoffs and the sign-in at `now`.
pub struct RetryTimes {
    now: Timestamp,
    sign_in: Option<u64>,
    anonymous: Option<Timestamp>,
    signed_in: Option<Timestamp>,
}

impl RetryTimes {
    pub fn new(
        now: Timestamp,
        account: &dyn Account,
        anonymous: &Mutex<Backoff>,
        signed_in: &Mutex<Backoff>,
    ) -> Self {
        // One statement each, so a caller may pass one backoff for both contexts.
        let anonymous = lock(anonymous).until(now);
        let signed_in = lock(signed_in).until(now);
        Self {
            now,
            sign_in: account.sign_in(),
            anonymous,
            signed_in,
        }
    }

    /// The context `job` starts in: signed in only while someone is.
    fn start(&self, job: &Job) -> Context {
        job.context.resume(self.sign_in.is_some())
    }

    /// Until when `job` waits for the backoff of the context it starts in.
    fn backoff(&self, job: &Job) -> Option<Timestamp> {
        job.context
            .backoff(self.start(job), self.anonymous, self.signed_in)
    }

    /// When `job` runs again, if that is still ahead. A rate-limited job is due at once in the
    /// Workspace, yet waits for its context's backoff.
    pub fn next(&self, job: &Job) -> Option<Timestamp> {
        job.at.max(self.backoff(job)).filter(|at| *at > self.now)
    }
}

pub type Result<T> = std::result::Result<T, index::Error>;

/// Queues `item` for `purpose`, or returns its job.
///
/// A waiting job runs now when the person asks, and becomes theirs. A job that has not run yet
/// takes the new quality. An ended job starts a new round only for [`Origin::User`], so finding
/// an item again never resets a spent budget.
pub fn enqueue(
    workspace: &mut Workspace,
    item: ItemId,
    purpose: Purpose,
    quality: Quality,
    origin: Origin,
    now: Timestamp,
) -> Result<Job> {
    let user = origin == Origin::User;
    let mut job = match workspace.job(item, purpose)? {
        None => fresh(item, purpose, quality, origin, now),
        Some(job) if !user || job.state == State::Running || job.state == State::Blocked => {
            return Ok(job);
        }
        Some(mut job) if job.state == State::Waiting => {
            job.at = Some(now);
            job.origin = Origin::User;
            if job.attempts == 0 {
                job.quality = quality;
            }
            job
        }
        Some(job) => Job {
            id: job.id,
            round: job.round + 1,
            ..fresh(item, purpose, quality, origin, now)
        },
    };
    workspace.put_job(&mut job)?;
    Ok(job)
}

/// Queues `purpose` of `item` for its promotion to run now. A waiting job runs now, a running or
/// blocked one stays as it is, and one that ended starts a new round, since promotion itself
/// decides when its work is over.
pub fn promote(
    workspace: &mut Workspace,
    item: ItemId,
    purpose: Purpose,
    now: Timestamp,
) -> Result<Job> {
    let fresh = || fresh(item, purpose, Quality::Best, Origin::Promotion, now);
    let mut job = match workspace.job(item, purpose)? {
        None => fresh(),
        Some(job) if matches!(job.state, State::Running | State::Blocked) => return Ok(job),
        Some(mut job) if job.state == State::Waiting => {
            if job.at.is_some_and(|at| at <= now) {
                return Ok(job);
            }
            job.at = Some(now);
            job
        }
        Some(job) => Job {
            id: job.id,
            round: job.round + 1,
            ..fresh()
        },
    };
    workspace.put_job(&mut job)?;
    Ok(job)
}

fn fresh(item: ItemId, purpose: Purpose, quality: Quality, origin: Origin, now: Timestamp) -> Job {
    Job {
        id: JobId::NEW,
        item,
        purpose,
        quality,
        origin,
        state: State::Waiting,
        at: Some(now),
        round: 1,
        attempts: 0,
        first_failure: None,
        ready_from: None,
        failure: None,
        reason: None,
        detail: None,
        session: None,
        context: Context::Anonymous,
        sign_in: None,
        extra: false,
    }
}

/// Queues `purpose` of `after`'s item to retry alone after `after`'s attempt saved the item
/// without it, ending in `outcome` in `context`. That attempt counts as the first failed one, so
/// retries follow the limits of its failure. An open job of the item for `purpose` stays as it
/// is, except a later ask for captions, which [`ask_captions`] plans again once this job ends.
pub fn retry_alone(
    workspace: &mut Workspace,
    after: &Job,
    purpose: Purpose,
    outcome: Outcome,
    context: Context,
    account: &dyn Account,
    now: Timestamp,
) -> Result<Job> {
    let item = after.item;
    let fresh = || fresh(item, purpose, Quality::Best, after.origin, now);
    let mut job = match workspace.job(item, purpose)? {
        Some(job) if job.state.is_open() && !job.is_planned(now) => return Ok(job),
        Some(job) => Job {
            id: job.id,
            round: job.round + 1,
            ..fresh()
        },
        None => fresh(),
    };
    job.state = State::Running;
    job.attempts = 1;
    job.sign_in = after.sign_in;
    let mut job = finish(job, outcome, context, account, None, now);
    workspace.put_job(&mut job)?;
    Ok(job)
}

/// Queues `job`, a fresh one that follows another job. An open job of the item for its purpose
/// stays as it is, and an ended one starts a new round.
fn follow(workspace: &mut Workspace, job: Job) -> Result<Job> {
    let mut job = match workspace.job(job.item, job.purpose)? {
        Some(open) if open.state.is_open() => return Ok(open),
        Some(ended) => Job {
            id: ended.id,
            round: ended.round + 1,
            ..job
        },
        None => job,
    };
    workspace.put_job(&mut job)?;
    Ok(job)
}

/// Queues the next ask for the automatic captions of `after`'s item, to start in `context`, at the
/// first of [`CAPTIONS`] still ahead. `None` when none is, or once the item holds such captions.
/// Call it after a save whose info.json listed none. [`run_next`] does after each ask. An open
/// attachments job stays as it is, and leads on to the points that are ahead when it ends.
pub fn ask_captions(
    workspace: &mut Workspace,
    after: &Job,
    context: Context,
    now: Timestamp,
) -> Result<Option<Job>> {
    let items = workspace.items_by_id(&[after.item])?;
    let Some(item) = items.get(&after.item).map(|entry| &entry.record) else {
        return Ok(None);
    };
    let captioned = (item.attachments().iter())
        .any(|attachment| matches!(attachment.kind, AttachmentKind::AutomaticCaptions(_)));
    if captioned {
        return Ok(None);
    }
    let Some(ended) = ended(workspace, item)? else {
        return Ok(None);
    };
    let Some(at) = CAPTIONS
        .map(|point| ended + point)
        .into_iter()
        .find(|at| *at > now)
    else {
        return Ok(None);
    };
    let ask = fresh(
        item.id(),
        Purpose::Attachments,
        Quality::Best,
        after.origin,
        at,
    );
    follow(workspace, Job { context, ..ask }).map(Some)
}

/// When the video of `item`, a saved one, ended: a broadcast's start and length say it best, since
/// a recording can stop early. An upload ends as it is published. Without either, its last save
/// stands in.
fn ended(workspace: &Workspace, item: &Item) -> Result<Option<Timestamp>> {
    if let (Some(started), Some(seconds)) = (item.started(), item.duration) {
        return Ok(Some(
            started + SignedDuration::from_secs(i64::from(seconds)),
        ));
    }
    if let Some(progress) = workspace.promotion(item.id())? {
        return Ok(Some(progress.ended));
    }
    let published = (item.published.as_ref())
        .filter(|_| item.started().is_none() && item.live.is_none())
        .and_then(order::earliest);
    Ok(published.or_else(|| item.downloads().last().map(|download| download.at)))
}

/// Queues the chat replay of `media`'s item after `media`'s attempt saved the item's media in
/// `context`, to start in that context, since a replay of media that needed a sign-in needs one
/// too. An open chat job stays as it is, and an ended one starts a new round.
pub fn after_media(
    workspace: &mut Workspace,
    media: &Job,
    context: Context,
    now: Timestamp,
) -> Result<Job> {
    let chat = fresh(media.item, Purpose::Chat, Quality::Best, media.origin, now);
    follow(workspace, Job { context, ..chat })
}

/// Queues a media save of `record`'s item after `record`, its recording, received nothing, with the
/// same quality and origin, to start in `context`. It waits as not ready while YouTube processes
/// the replay. An open media save stays as it is, and an ended one starts a new round.
pub fn save_missed(
    workspace: &mut Workspace,
    record: &Job,
    context: Context,
    now: Timestamp,
) -> Result<Job> {
    let media = fresh(
        record.item,
        Purpose::Media,
        record.quality,
        record.origin,
        now,
    );
    follow(workspace, Job { context, ..media })
}

/// Drops the waiting or blocked media save of `item`, whose recording or promotion gets it the
/// same media. A batch keeps its saves, which its progress and its stop button track. Returns
/// whether there was one.
pub(crate) fn drop_save(workspace: &mut Workspace, item: ItemId) -> Result<bool> {
    if let Some(save) = workspace.job(item, Purpose::Media)?
        && matches!(save.state, State::Waiting | State::Blocked)
        && !matches!(save.origin, Origin::Batch(_))
    {
        workspace.delete_job(save.id)?;
        return Ok(true);
    }
    Ok(false)
}

/// What [`end_save`] did to a media save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveEnd {
    /// Only a rule wanted it, so it left the queue.
    Dropped,
    /// It ended with the failure of its recording.
    Failed(Job),
}

/// Ends the media save of the item of `record`, a recording that failed in a way its save would
/// too. A save that the person or a batch asked for ends with the same failure, even when only the
/// recording was queued for it, and one of a rule is dropped. A running attempt goes on.
pub(crate) fn end_save(
    workspace: &mut Workspace,
    record: &Job,
    now: Timestamp,
) -> Result<Option<SaveEnd>> {
    let by_rule = |job: &Job| matches!(job.origin, Origin::Rule(_));
    let save = match workspace.job(record.item, Purpose::Media)? {
        Some(save) if save.state == State::Running => return Ok(None),
        Some(save) if save.state.is_open() && !by_rule(&save) => save,
        _ if by_rule(record) => {
            return Ok(drop_save(workspace, record.item)?.then_some(SaveEnd::Dropped));
        }
        earlier => Job {
            id: earlier.as_ref().map_or(JobId::NEW, |job| job.id),
            round: earlier.map_or(1, |job| job.round + 1),
            ..fresh(
                record.item,
                Purpose::Media,
                record.quality,
                record.origin,
                now,
            )
        },
    };
    let mut save = Job {
        state: State::Ended,
        at: None,
        session: None,
        failure: record.failure,
        reason: record.reason,
        detail: record.detail.clone(),
        ..save
    };
    workspace.put_job(&mut save)?;
    Ok(Some(SaveEnd::Failed(save)))
}

/// Queues what follows `item`'s live capture, once the capture ended, for the runner of
/// [`Purpose::Promote`]. An open promotion stays as it is. An ended one starts a new round, since
/// a later capture of the same item, as after the stream came back, may hold more.
pub fn hand_off(
    workspace: &mut Workspace,
    item: ItemId,
    origin: Origin,
    now: Timestamp,
) -> Result<Job> {
    let promote = fresh(item, Purpose::Promote, Quality::Best, origin, now);
    follow(workspace, promote)
}

/// Cancels the open job of `item` for `purpose`. A running job is returned unchanged, so the
/// runner can stop it and report [`Outcome::Cancelled`].
pub fn cancel(workspace: &mut Workspace, item: ItemId, purpose: Purpose) -> Result<Option<Job>> {
    let Some(mut job) = workspace.job(item, purpose)? else {
        return Ok(None);
    };
    if matches!(job.state, State::Waiting | State::Blocked) {
        job.state = State::Cancelled;
        job.at = None;
        workspace.put_job(&mut job)?;
    }
    Ok(Some(job))
}

/// Leaves `item`, which has no open media save, with a finished or cancelled one, so that only the
/// person starts another. One that failed would try again after a yt-dlp update.
pub(crate) fn decline(workspace: &mut Workspace, item: ItemId, now: Timestamp) -> Result<()> {
    let job = workspace.job(item, Purpose::Media)?;
    if job.as_ref().is_some_and(|job| job.state != State::Ended) {
        return Ok(());
    }
    let mut job =
        job.unwrap_or_else(|| fresh(item, Purpose::Media, Quality::Best, Origin::User, now));
    // What a rule queued is forgotten when its channel is registered again.
    job.origin = Origin::User;
    job.state = State::Cancelled;
    job.at = None;
    workspace.put_job(&mut job)
}

/// Cancels the open save of `item` for `purpose`, as [`cancel`] does. When the item has no media
/// save, as after [`record_instead`] turned it into a recording, its open recording job comes back
/// unchanged instead, for the recorder to end.
pub fn cancel_save(
    workspace: &mut Workspace,
    item: ItemId,
    purpose: Purpose,
) -> Result<Option<Job>> {
    let job = cancel(workspace, item, purpose)?;
    if job.is_some() || purpose != Purpose::Media {
        return Ok(job);
    }
    let record = workspace.job(item, Purpose::Record)?;
    Ok(record.filter(|job| job.state.is_open()))
}

/// Turns `job`, a waiting media save of an item that a Live tab now lists as live or upcoming,
/// into a recording with the same quality and origin, due now. `None` when the item already has
/// a recording job.
pub fn record_instead(workspace: &mut Workspace, job: &Job, now: Timestamp) -> Result<Option<Job>> {
    debug_assert!(job.purpose == Purpose::Media && job.state == State::Waiting);
    if workspace.job(job.item, Purpose::Record)?.is_some() {
        return Ok(None);
    }
    workspace.delete_job(job.id)?;
    let mut record = fresh(job.item, Purpose::Record, job.quality, job.origin, now);
    workspace.put_job(&mut record)?;
    Ok(Some(record))
}

/// Queues the recording that a rule wants of `item`, due now, in place of a media save that gave
/// up before the stream started, or beside the open one of a batch, which keeps its saves. `None`
/// when the item already has a recording job or any other media save: [`record_instead`] turns a
/// waiting one, and the person may have cancelled it.
pub(crate) fn record_new(
    workspace: &mut Workspace,
    item: ItemId,
    quality: Quality,
    origin: Origin,
    now: Timestamp,
) -> Result<Option<Job>> {
    if workspace.job(item, Purpose::Record)?.is_some() {
        return Ok(None);
    }
    match workspace.job(item, Purpose::Media)? {
        Some(save) if save.state == State::Ended => workspace.delete_job(save.id)?,
        Some(save) if save.state.is_open() && matches!(save.origin, Origin::Batch(_)) => {}
        Some(_) => return Ok(None),
        None => {}
    }
    let mut record = fresh(item, Purpose::Record, quality, origin, now);
    workspace.put_job(&mut record)?;
    Ok(Some(record))
}

/// Queues a recording of the item of `job`, a media save, with the same quality and origin, due
/// now, or finds its open one. As in [`enqueue`], only a save by hand records an item again whose
/// recording ended. `None` leaves the item to `job`.
fn record_live(workspace: &mut Workspace, job: &Job, now: Timestamp) -> Result<Option<Job>> {
    let record = match workspace.job(job.item, Purpose::Record)? {
        Some(record) if record.state.is_open() => record,
        _ => enqueue(
            workspace,
            job.item,
            Purpose::Record,
            job.quality,
            job.origin,
            now,
        )?,
    };
    Ok(Some(record).filter(|record| record.state.is_open()))
}

/// Puts back every job that a previous run left running. Its attempt stays spent.
pub fn recover(workspace: &mut Workspace, now: Timestamp) -> Result<()> {
    for mut job in workspace.jobs_in(&[State::Running])? {
        job.state = State::Waiting;
        job.at = Some(now);
        workspace.put_job(&mut job)?;
    }
    Ok(())
}

/// Runs every job blocked on another session, without spending an attempt.
pub fn account_changed(
    workspace: &mut Workspace,
    account: &dyn Account,
    now: Timestamp,
) -> Result<()> {
    let session = account.session();
    for mut job in workspace.jobs_in(&[State::Blocked])? {
        if job.session != Some(session) {
            job.state = State::Waiting;
            job.at = Some(now);
            job.session = None;
            workspace.put_job(&mut job)?;
        }
    }
    Ok(())
}

/// Gives each job that last failed as outdated one extra attempt now, once per round.
pub fn tool_updated(workspace: &mut Workspace, now: Timestamp) -> Result<()> {
    for mut job in workspace.jobs_in(&[State::Waiting, State::Ended])? {
        if job.failure == Some(Failure::Outdated) && !job.extra {
            job.extra = true;
            job.state = State::Waiting;
            job.at = Some(now);
            job.attempts = job.attempts.saturating_sub(1);
            workspace.put_job(&mut job)?;
        }
    }
    Ok(())
}

/// Every waiting, running, and blocked job, oldest first.
pub fn open_jobs(workspace: &Workspace) -> Result<Vec<Job>> {
    let mut jobs = workspace.jobs_in(&[State::Waiting, State::Running, State::Blocked])?;
    jobs.sort_by_key(|job| job.id);
    Ok(jobs)
}

/// What the runner should do after [`run_next`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// A job ran and ended in this state. Call again at once. A media save that would have tried
    /// again is gone already when the item's promotion gets it the same media, and an attachments
    /// job may already wait for its next ask.
    Ran(Job),
    /// The media save `save` found its stream live, so the open job `record` records it. The save
    /// waits as not ready until [`crate::live::jobs::running`] drops it, so a stream that ends
    /// first is still saved. It is gone already when `record` runs, which any save that would
    /// have tried again also leaves the item to. Call again at once.
    Recording { save: Job, record: Job },
    /// `work` gave up on the job, which stays running until [`recover`].
    Abandoned(Job),
    /// Nothing is due before this time.
    At(Timestamp),
    /// No job waits for a time. Something else must wake the runner.
    Idle,
}

/// Claims the job that is due first and runs `work` on it without holding a lock. A job starts
/// in its [`Job::context`] while someone is signed in, and anonymous otherwise. It waits for the
/// backoff of the context it starts in, `anonymous` or `signed_in`, and for `signed_in` also
/// while its last attempt ended signed in, since it may need the account again. A rate limit
/// backs off the context that `work` says the attempt ended in. `clock` gives the time before the
/// attempt and again after it, since an attempt can take hours.
///
/// Jobs of a `held` purpose wait without spending an attempt and without waking the runner, until
/// a call that does not hold them. Chat replays never run here.
///
/// `work` returns `None` to leave the job running for [`recover`] at the next launch, such as
/// when the app quits during the attempt.
pub fn run_next(
    workspace: &Mutex<Workspace>,
    anonymous: &Mutex<Backoff>,
    signed_in: &Mutex<Backoff>,
    account: &dyn Account,
    held: &[Purpose],
    clock: impl Fn() -> Timestamp,
    work: impl FnOnce(&Job) -> Option<(Outcome, Context)>,
) -> Result<Next> {
    let waiting = |workspace: &Workspace, _: &RetryTimes| {
        let mut jobs = Vec::new();
        for purpose in SAVES {
            if !held.contains(&purpose) {
                jobs.extend(workspace.jobs_of(purpose, &[State::Waiting])?);
            }
        }
        Ok(jobs)
    };
    run(
        workspace, anonymous, signed_in, account, waiting, clock, work,
    )
}

/// Claims the chat replay that is due first among those that start in `context`, and runs it
/// as [`run_next`] runs a save. One runner for each context runs them apart from the save
/// runner, so a replay never holds up a save, and each context fetches one replay at a time.
pub fn run_chat(
    workspace: &Mutex<Workspace>,
    anonymous: &Mutex<Backoff>,
    signed_in: &Mutex<Backoff>,
    account: &dyn Account,
    context: Context,
    clock: impl Fn() -> Timestamp,
    work: impl FnOnce(&Job) -> Option<(Outcome, Context)>,
) -> Result<Next> {
    let waiting = |workspace: &Workspace, times: &RetryTimes| {
        let mut jobs = workspace.jobs_of(Purpose::Chat, &[State::Waiting])?;
        jobs.retain(|job| times.start(job) == context);
        Ok(jobs)
    };
    run(
        workspace, anonymous, signed_in, account, waiting, clock, work,
    )
}

/// Runs the due job of those that `read_waiting` gives. The jobs of a hidden item that
/// [`Job::is_held`] names are never due. A batch's job runs only when nothing else is due, so a
/// long batch never holds back a new item or a save by hand.
fn run(
    workspace: &Mutex<Workspace>,
    anonymous: &Mutex<Backoff>,
    signed_in: &Mutex<Backoff>,
    account: &dyn Account,
    read_waiting: impl Fn(&Workspace, &RetryTimes) -> Result<Vec<Job>>,
    clock: impl Fn() -> Timestamp,
    work: impl FnOnce(&Job) -> Option<(Outcome, Context)>,
) -> Result<Next> {
    let backoff = |context| match context {
        Context::Anonymous => anonymous,
        Context::SignedIn => signed_in,
    };
    let started = clock();
    let times = RetryTimes::new(started, account, anonymous, signed_in);
    let job = {
        let mut workspace = lock(workspace);
        let read = workspace.read()?;
        let mut waiting = read_waiting(&workspace, &times)?;
        if waiting.iter().any(Job::waits_while_hidden) {
            let hidden = workspace.hidden()?;
            waiting.retain(|job| !job.is_held(&hidden));
        }
        drop(read);
        let due = (waiting.iter())
            .filter(|job| job.at.is_some_and(|at| at <= started) && times.backoff(job).is_none())
            .min_by_key(|job| (matches!(job.origin, Origin::Batch(_)), job.at, job.id));
        let Some(mut job) = due.cloned() else {
            return Ok(waiting
                .iter()
                .filter_map(|job| Some(job.at?.max(times.backoff(job).unwrap_or(started))))
                .min()
                .map_or(Next::Idle, Next::At));
        };
        job.state = State::Running;
        job.attempts += 1;
        job.context = times.start(&job);
        job.sign_in = times.sign_in;
        workspace.put_job(&mut job)?;
        job
    };
    let Some((outcome, context)) = work(&job) else {
        return Ok(Next::Abandoned(job));
    };
    let now = clock();
    match outcome {
        Outcome::Failed {
            reason: FailureReason::Limited | FailureReason::BotCheck | FailureReason::ChatLimited,
            ..
        } => {
            lock(backoff(context)).throttled(now);
        }
        Outcome::Done => lock(backoff(context)).succeeded(started),
        _ => {}
    }
    let mut workspace = lock(workspace);
    let scheduled = match workspace.discovery(job.item)? {
        Some(discovery) => match discovery.broadcast {
            Some(Broadcast::Upcoming { scheduled }) => scheduled,
            _ => None,
        },
        None => None,
    };
    let live = matches!(outcome, Outcome::Live { .. });
    let mut job = finish(job, outcome, context, account, scheduled, now);
    let recordable = job.purpose == Purpose::Media && !matches!(job.origin, Origin::Batch(_));
    workspace.atomically(|workspace| {
        if job.purpose == Purpose::Media && job.state == State::Done {
            workspace.broadcast_ended(job.item)?;
        }
        if job.purpose == Purpose::Media
            && job.state.is_open()
            && let Some(record) = workspace.job(job.item, Purpose::Record)?
            && record.state == State::Ended
            && record.reason == Some(FailureReason::Station)
        {
            if matches!(job.origin, Origin::Rule(_)) {
                workspace.delete_job(job.id)?;
            } else {
                job.state = State::Ended;
                job.at = None;
                job.session = None;
                job.failure = record.failure;
                job.reason = record.reason;
                job.detail = record.detail;
                workspace.put_job(&mut job)?;
            }
            return Ok(Next::Ran(job));
        }
        let record = if recordable && live {
            record_live(workspace, &job, now)?
        } else if recordable && job.state.is_open() {
            // The recording may have started during the attempt, which kept it from dropping the
            // save.
            (workspace.job(job.item, Purpose::Record)?)
                .filter(|record| record.state == State::Running)
        } else {
            None
        };
        let Some(record) = record else {
            workspace.put_job(&mut job)?;
            // Spent retries leave the points still ahead. Any other end is for good, as when the
            // video has gone.
            let goes_on = job.state == State::Done
                || job.state == State::Ended
                    && matches!(job.failure, Some(Failure::Other | Failure::Outdated));
            if job.purpose == Purpose::Attachments && goes_on {
                ask_captions(workspace, &job, context, now)?;
            }
            // A capture that ended during the attempt left the item to its promotion.
            if promotion::gets_media(workspace, job.item)? {
                drop_save(workspace, job.item)?;
            }
            return Ok(Next::Ran(job));
        };
        if record.state == State::Running {
            workspace.delete_job(job.id)?;
        } else {
            workspace.put_job(&mut job)?;
        }
        Ok(Next::Recording { save: job, record })
    })
}

/// The job after one of its attempts, started under [`Job::sign_in`], ended with `outcome` in
/// `context` at `now`. `scheduled` is the item's scheduled start, when it is upcoming.
fn finish(
    mut job: Job,
    outcome: Outcome,
    context: Context,
    account: &dyn Account,
    scheduled: Option<Timestamp>,
    now: Timestamp,
) -> Job {
    job.at = None;
    job.context = context;
    let outcome_reason = match &outcome {
        Outcome::Failed { reason, .. } | Outcome::SignedInLimited { reason, .. } => Some(*reason),
        Outcome::Live { .. } => Some(FailureReason::NotReady),
        Outcome::Done | Outcome::Cancelled | Outcome::Interrupted => None,
    };
    let (failure, detail) = match outcome {
        Outcome::Done => {
            job.state = State::Done;
            job.failure = None;
            job.reason = None;
            job.detail = None;
            return job;
        }
        Outcome::Cancelled => {
            job.state = State::Cancelled;
            return job;
        }
        Outcome::Interrupted => {
            job.attempts = job.attempts.saturating_sub(1);
            job.state = State::Waiting;
            job.at = Some(now);
            return job;
        }
        Outcome::Failed { reason, detail } => (Failure::from(reason), detail),
        Outcome::Live { detail } => (Failure::NotReady, detail),
        Outcome::SignedInLimited {
            until,
            reason,
            detail,
        } => {
            job.attempts = job.attempts.saturating_sub(1);
            job.reason = Some(reason);
            job.failure = Some(Failure::Limited);
            job.detail = Some(detail);
            // A run held back from taking the account's cookies sent nothing signed in, yet
            // needs the account.
            job.context = Context::SignedIn;
            job.state = State::Waiting;
            job.at = Some(until.max(now));
            return job;
        }
    };
    job.reason = outcome_reason;
    job.failure = Some(failure);
    job.detail = Some(detail);
    let refund = |job: &mut Job| job.attempts = job.attempts.saturating_sub(1);
    let retry = match failure {
        Failure::Limited => {
            refund(&mut job);
            Some(now)
        }
        Failure::NotReady => {
            refund(&mut job);
            let start = match scheduled {
                Some(scheduled) => *job.ready_from.insert(scheduled),
                None => *job.ready_from.get_or_insert(now),
            };
            (now < start + NOT_READY_WINDOW).then(|| {
                scheduled
                    .filter(|at| *at > now)
                    .unwrap_or(now + NOT_READY_EVERY)
            })
        }
        Failure::SignInRequired => {
            // Read first, so a sign-in after this read unblocks the job in `account_changed`, and
            // one before it shows in the reads below.
            let session = account.session();
            let sign_in = account.sign_in();
            let signed_in = sign_in.is_some();
            if signed_in && job.sign_in != sign_in {
                // The person signed in during the attempt, or signed in again after its cookies
                // expired, so the sign-in found no blocked job to run.
                refund(&mut job);
                Some(now)
            } else if signed_in && outcome_reason != Some(FailureReason::Expired) {
                job.failure = Some(Failure::NotEntitled);
                None
            } else {
                // Expired cookies wait for a new sign-in even while the account still looks
                // signed in.
                refund(&mut job);
                job.state = State::Blocked;
                job.session = Some(session);
                return job;
            }
        }
        Failure::NotEntitled | Failure::Unsupported => None,
        Failure::Unavailable => {
            let first = *job.first_failure.get_or_insert(now);
            next_retry(failure, job.attempts, first, now, "")
        }
        Failure::Outdated | Failure::Other => {
            let first = *job.first_failure.get_or_insert(now);
            let seed = format!(
                "{}:{}:{}:{}",
                job.item,
                job.purpose.as_str(),
                job.round,
                job.attempts
            );
            next_retry(failure, job.attempts, first, now, &seed)
        }
    };
    match retry {
        Some(at) => {
            job.state = State::Waiting;
            job.at = Some(at);
        }
        None => job.state = State::Ended,
    }
    job
}

/// The next retry time under the `Retries` row for `Unavailable` or `Other`/`Outdated` failures,
/// or `None` once the attempt budget or time window is spent.
pub(crate) fn next_retry(
    failure: Failure,
    attempts: u32,
    first_failure: Timestamp,
    now: Timestamp,
    seed: &str,
) -> Option<Timestamp> {
    match failure {
        Failure::Unavailable => UNAVAILABLE
            .iter()
            .map(|delay| first_failure + *delay)
            .find(|at| *at > now),
        Failure::Outdated | Failure::Other => OTHER
            .get(attempts.saturating_sub(1) as usize)
            .filter(|_| attempts < OTHER_ATTEMPTS)
            .map(|delay| now + jitter_delay(seed, *delay))
            .filter(|at| *at <= first_failure + OTHER_WINDOW),
        _ => None,
    }
}

/// Moves `delay` up to 20% either way, deterministically for `seed`.
fn jitter_delay(seed: &str, delay: SignedDuration) -> SignedDuration {
    let hash = fnv1a(seed.as_bytes());
    // A whole percentage from 80 to 120.
    let percent = 80 + i32::try_from(hash % 41).expect("below 41");
    delay * percent / 100
}
