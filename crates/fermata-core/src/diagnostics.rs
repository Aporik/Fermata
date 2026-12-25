//! The events of the alpha log. The `Diagnostics` row of the roadmap holds the decisions: one
//! JSON object per line, with `at` and `kind`, and never a cookie, token, page ID,
//! `data_sync_id`, or the signed-in account or channel. The desktop app writes them, and
//! `tools/alpha` reads them back with these same types.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::archive::{ChannelId, ItemId};
use crate::discovery;
use crate::live;
use crate::promotion::{Method, Outcome, SettleReason, Stage, Verdict, Watch};
use crate::queue::{self, JobId, Purpose};
use crate::rules::{BatchId, RuleId};
use crate::youtube::download::FailureReason;

/// One line of the log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub at: Timestamp,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    App(App),
    Poll(Poll),
    Item(Item),
    Job(Job),
    Account(Account),
    Tool(Tool),
    Notify(Notify),
    Recording(Recording),
    Promotion(Promotion),
    ChatReplay(ChatReplay),
    Setlist(Setlist),
    Detection(Detection),
    Transcript(Transcript),
    Summary(Summary),
    LanguageRuntime(LanguageRuntime),
    LanguageApi(LanguageApi),
    Translation(Translation),
    MusicDownload(MusicDownload),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum App {
    Start {
        version: String,
        /// The tag of the yt-dlp that saves run, when known.
        yt_dlp: Option<String>,
    },
    Quit,
    /// The window opened, or closed to the tray.
    Window {
        shown: bool,
    },
    /// A periodic tick woke this many seconds later than planned, as after sleep.
    TickGap {
        seconds: u64,
    },
    Archive {
        connected: bool,
    },
    Automation {
        on: bool,
    },
    /// The Archive opened or returned, and Fermata deleted `items` leftovers in `staging/` and
    /// could not delete `kept` others.
    Leftovers {
        items: usize,
        bytes: u64,
        kept: usize,
        /// The first error, or why `staging/` could not be read.
        failure: Option<String>,
    },
}

/// What a poll or a sweep page read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    LiveTab,
    Rss,
    /// The anonymous members-only feed.
    RssMembers,
    RecentScan,
    FullScan,
    /// The members-only listing that needs the signed-in session.
    MembersScan,
    /// The chat of a stream while it runs, polled at YouTube's pace apart from the InnerTube
    /// pacer.
    LiveChat,
    /// The watch page of a stream to record, through the InnerTube pacer.
    LiveProbe,
    /// Anonymous read of a channel's Posts tab, through the InnerTube pacer.
    PostsTab,
    /// Signed-in read of a channel's Posts tab (when the channel has a members feed).
    PostsMembers,
    /// A watch, comment, or reply page of a broadcast's setlist check, through the InnerTube
    /// pacer.
    Setlist,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Foreground,
    Tray,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PollOutcome {
    /// Listed at least one entry.
    Ok,
    /// Answered with no entries.
    Empty,
    /// HTTP 429 or 403, which a bot check also answers.
    Throttled,
    Network,
    /// The response was not what Fermata reads.
    Parse,
    /// The Archive or the Workspace failed to save what it listed.
    Storage,
    /// The members feed answered HTTP 404, as it does for a channel without a membership program,
    /// or the members listing found no playlist that the account can see.
    Absent,
}

/// One background request to a channel: a poll, or one page of a sweep.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Poll {
    pub channel: ChannelId,
    /// The YouTube channel ID.
    pub youtube: String,
    pub source: Source,
    pub mode: Mode,
    pub due: Timestamp,
    pub start: Timestamp,
    pub duration_ms: u64,
    pub requests: u32,
    /// `None` when no response arrived, or for a members listing that found no playlist.
    pub status: Option<u16>,
    pub outcome: PollOutcome,
    /// Entries the response listed.
    pub listed: usize,
    /// Items the Workspace had not recorded before.
    pub new: Vec<ItemId>,
    /// The end of the backoff this request left.
    pub backoff_until: Option<Timestamp>,
    /// The item whose chat a `live_chat` poll read, or whose stream a `live_probe` asked about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Baseline,
    Seen,
    New,
}

impl From<discovery::Class> for Class {
    fn from(class: discovery::Class) -> Self {
        match class {
            discovery::Class::Baseline => Self::Baseline,
            discovery::Class::Seen => Self::Seen,
            discovery::Class::New => Self::New,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Live {
    Upcoming,
    Live,
    /// Was upcoming or live, and a tab now lists it without either.
    Ended,
    /// A tab listed it, and it never was upcoming or live.
    None,
}

/// An item that a listing showed for the first time, or whose class or live state changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub item: ItemId,
    pub channel: ChannelId,
    pub title: String,
    /// What listed it this time.
    pub source: Source,
    /// The Workspace had not recorded it before.
    pub first: bool,
    pub class: Class,
    /// `None` when the listing cannot show it, as the feed cannot.
    pub live: Option<Live>,
    pub scheduled: Option<Timestamp>,
    /// The feed's exact publication time.
    pub published: Option<Timestamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Manual,
    Rule(RuleId),
    Batch(BatchId),
    Promotion,
}

impl From<queue::Origin> for Origin {
    fn from(origin: queue::Origin) -> Self {
        match origin {
            queue::Origin::User => Self::Manual,
            queue::Origin::Rule(id) => Self::Rule(id),
            queue::Origin::Batch(id) => Self::Batch(id),
            queue::Origin::Promotion => Self::Promotion,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobEvent {
    /// Queued, or queued again, to run at `next`.
    Queued,
    /// An attempt ended.
    Ran,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Waiting,
    Running,
    Blocked,
    Done,
    Ended,
    Cancelled,
}

impl From<queue::State> for JobState {
    fn from(state: queue::State) -> Self {
        match state {
            queue::State::Waiting => Self::Waiting,
            queue::State::Running => Self::Running,
            queue::State::Blocked => Self::Blocked,
            queue::State::Done => Self::Done,
            queue::State::Ended => Self::Ended,
            queue::State::Cancelled => Self::Cancelled,
        }
    }
}

/// Why a job waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wait {
    /// For the account to sign in or change.
    SignIn,
    /// For the backoff after a rate limit or bot check.
    Backoff,
    /// For a live, upcoming, or processing item.
    NotReady,
    /// For its next attempt.
    Retry,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub event: JobEvent,
    pub job: JobId,
    pub item: ItemId,
    pub purpose: Purpose,
    pub origin: Origin,
    pub state: JobState,
    pub round: u32,
    /// Attempts spent in this round.
    pub attempts: u32,
    /// When a waiting job runs next.
    pub next: Option<Timestamp>,
    pub failure: Option<queue::Failure>,
    pub reason: Option<FailureReason>,
    pub wait: Option<Wait>,
    /// Set for [`JobEvent::Ran`].
    pub run: Option<Run>,
}

/// One attempt of a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub start: Timestamp,
    pub end: Timestamp,
    /// The tag of the yt-dlp it ran, or `None` without yt-dlp or with a bundled copy whose
    /// version is unknown.
    pub yt_dlp: Option<String>,
    /// The account's cookies went to a run.
    pub cookies: bool,
    /// Bytes received, summed over the parts.
    pub bytes: u64,
    pub outcome: RunOutcome,
}

/// How an attempt ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Done,
    Failed,
    Cancelled,
    /// Something outside the job stopped it, such as the Archive disconnecting.
    Interrupted,
}

impl From<&queue::Outcome> for RunOutcome {
    fn from(outcome: &queue::Outcome) -> Self {
        match outcome {
            queue::Outcome::Done => Self::Done,
            queue::Outcome::Failed { .. }
            | queue::Outcome::Live { .. }
            | queue::Outcome::SignedInLimited { .. } => Self::Failed,
            queue::Outcome::Cancelled => Self::Cancelled,
            queue::Outcome::Interrupted => Self::Interrupted,
        }
    }
}

impl Job {
    /// The event for `job` as the queue holds it now. The failure of an earlier attempt stays on
    /// a job that `run` cancelled or interrupted, so it is left out.
    pub fn new(event: JobEvent, job: &queue::Job, run: Option<Run>) -> Self {
        let failed = run
            .as_ref()
            .is_none_or(|run| run.outcome == RunOutcome::Failed);
        let wait = match (job.state, job.failure) {
            (queue::State::Blocked, _) => Some(Wait::SignIn),
            (queue::State::Waiting, Some(queue::Failure::Limited)) => Some(Wait::Backoff),
            (queue::State::Waiting, Some(queue::Failure::NotReady)) => Some(Wait::NotReady),
            (queue::State::Waiting, Some(_)) => Some(Wait::Retry),
            _ => None,
        };
        Self {
            event,
            job: job.id,
            item: job.item,
            purpose: job.purpose,
            origin: job.origin.into(),
            state: job.state.into(),
            round: job.round,
            attempts: job.attempts,
            next: job.at,
            failure: job.failure.filter(|_| failed),
            reason: job.reason.filter(|_| failed),
            wait,
            run,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// The first refresh after launch.
    Launch,
    KeepAlive,
    /// The system resumed from sleep.
    Resume,
    BeforeSave,
    CheckNow,
    /// yt-dlp said the cookies stopped working.
    ExpirySignal,
    /// The person signed in, imported a cookie file, or signed out.
    SignIn,
    Import,
    SignOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountOutcome {
    SignedIn,
    SignedOut,
    /// YouTube could not be reached, or did not answer clearly.
    Failed,
}

/// A refresh of the session, or a change the person made. Holds nothing that names the account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub trigger: Trigger,
    pub outcome: AccountOutcome,
    /// A YouTube page loaded in the profile, which renews its cookies.
    pub renewed: bool,
    pub duration_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolOutcome {
    UpToDate,
    Updated,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Tool {
    Check {
        manual: bool,
        /// `nightly` or `stable` for yt-dlp, or `songdb`.
        channel: String,
        outcome: ToolOutcome,
        /// The tag installed, or the active one.
        tag: Option<String>,
        /// What failed, such as `network` or `signature`.
        failure: Option<String>,
    },
    Rollback {
        from: String,
        to: String,
    },
    Channel {
        channel: String,
    },
}

/// One notification of new items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notify {
    pub items: usize,
}

/// What a chat job's fetch of a full replay did. Holds counts only, never chat text, authors, or
/// IDs from the chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatReplay {
    pub item: ItemId,
    #[serde(flatten)]
    pub event: ChatReplayEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ChatReplayEvent {
    /// A fetch began from the watch page.
    Start { signed_in: bool },
    /// A fetch continued after the pages that an earlier attempt kept.
    Resume {
        signed_in: bool,
        pages: u32,
        actions: u64,
        reached_ms: u64,
    },
    /// The kept position no longer led on after `pages`, so the fetch started over.
    Restart { pages: u32 },
    /// An attempt ended, with what the replay held by then. A stopped attempt keeps it for the
    /// next.
    End {
        outcome: RunOutcome,
        reason: Option<FailureReason>,
        pages: u32,
        actions: u64,
        bytes: u64,
        reached_ms: u64,
        duration_ms: u64,
    },
}

/// What a recording did. Parts and spans count seconds on the broadcast clock.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recording {
    pub item: ItemId,
    #[serde(flatten)]
    pub event: RecordingEvent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum RecordingEvent {
    /// The item became a live item whose versions may still change.
    Provisional,
    /// A probe of a stream to record said something else than the one before.
    Probe {
        verdict: LiveVerdict,
    },
    /// A probe found the stream live and the recording started, `seconds` after the stream's
    /// actual start when known.
    Start {
        dvr: Option<bool>,
        seconds: Option<i64>,
        signed_in: bool,
    },
    /// A part started from playlist index `index`. A part after the first is a reconnect.
    Part {
        part: u32,
        index: i64,
    },
    /// A part ended, starting at `broadcast` when known.
    PartEnd {
        part: u32,
        bytes: u64,
        how: PartStop,
        broadcast: Option<f64>,
    },
    /// Broadcast seconds that no part holds.
    Gap {
        from: f64,
        to: f64,
    },
    /// A part's media sequence or ffmpeg's `start:` put it `at` broadcast seconds where it cannot
    /// have aired, as after the sequence restarted. The wall clock places it, estimated.
    Unplaced {
        part: u32,
        measured: f64,
    },
    End {
        ended: RecordingEnd,
        parts: u32,
    },
    /// Parts became versions, and some could not.
    Finalized {
        versions: u32,
        unfinalized: u32,
    },
    /// The stream ended, or its watch ran out, before anything was received.
    Missed,
    /// The job that follows was queued: the `promote` job that compares the recording with the
    /// replay and the VOD, or the media save that waits for a missed stream's replay.
    HandOff {
        job: JobId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum LiveVerdict {
    Live,
    Station,
    Upcoming,
    Ended,
    PostLive,
    Private,
    Deleted,
    SignIn,
    Limited,
    Network,
    Unreadable,
}

impl From<&live::Status> for LiveVerdict {
    fn from(status: &live::Status) -> Self {
        match status {
            live::Status::Live(_) => Self::Live,
            live::Status::Station => Self::Station,
            live::Status::Upcoming { .. } => Self::Upcoming,
            live::Status::Ended {
                replay: live::Replay::PostLive,
                ..
            } => Self::PostLive,
            live::Status::Ended { .. } => Self::Ended,
            live::Status::Gone { private: true } => Self::Private,
            live::Status::Gone { private: false } => Self::Deleted,
            live::Status::Unknown(live::Unknown::SignIn) => Self::SignIn,
            live::Status::Unknown(live::Unknown::Limited) => Self::Limited,
            live::Status::Unknown(live::Unknown::Network) => Self::Network,
            live::Status::Unknown(live::Unknown::Unreadable) => Self::Unreadable,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartStop {
    Exited,
    NoOutput,
    Stalled,
    Stopped,
    Failed,
}

impl From<live::PartEnd> for PartStop {
    fn from(end: live::PartEnd) -> Self {
        match end {
            live::PartEnd::Exited => Self::Exited,
            live::PartEnd::NoOutput => Self::NoOutput,
            live::PartEnd::Stalled => Self::Stalled,
            live::PartEnd::Stopped => Self::Stopped,
            live::PartEnd::Failed => Self::Failed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum RecordingEnd {
    Ended,
    PostLive,
    Private,
    Deleted,
    /// The person finished it.
    Finished,
    /// The app quit, and the next run resumes it.
    Stopped,
    /// The capture broke, as when yt-dlp is missing.
    Failed,
    /// Nothing new arrived for half an hour, and no probe said live.
    Quiet,
    /// YouTube calls the stream a Station, which Fermata does not record.
    Station,
}

impl From<live::Ended> for RecordingEnd {
    fn from(ended: live::Ended) -> Self {
        match ended {
            live::Ended::Stream(live::Replay::PostLive) => Self::PostLive,
            live::Ended::Stream(live::Replay::None | live::Replay::Processed) => Self::Ended,
            live::Ended::Gone { private: true } => Self::Private,
            live::Ended::Gone { private: false } => Self::Deleted,
            live::Ended::Finished => Self::Finished,
            live::Ended::Stopped => Self::Stopped,
            live::Ended::Quiet => Self::Quiet,
            live::Ended::Station => Self::Station,
        }
    }
}

impl RecordingEnd {
    /// The name that a `record` job's detail keeps.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ended => "ended",
            Self::PostLive => "post_live",
            Self::Private => "private",
            Self::Deleted => "deleted",
            Self::Finished => "finished",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Quiet => "quiet",
            Self::Station => "station",
        }
    }
}

#[cfg(test)]
mod tests;

/// How a step of promotion ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    Done,
    Cancelled,
    Failed,
}

/// One step of a live item's promotion, from the end of its broadcast until it settles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Promotion {
    /// The item started watching for its later versions.
    Begin {
        item: ItemId,
        ended: Timestamp,
    },
    /// One read of the watch page.
    Probe {
        item: ItemId,
        due: Timestamp,
        start: Timestamp,
        duration_ms: u64,
        status: Option<u16>,
        outcome: PollOutcome,
        /// What the page said, when it was read.
        watch: Option<Watch>,
        chat_replay: bool,
        /// The shorter side of the largest video format it listed.
        height: Option<u32>,
        /// When the page is read next.
        next: Option<Timestamp>,
        backoff_until: Option<Timestamp>,
    },
    /// A save of a later version.
    Save {
        item: ItemId,
        stage: Stage,
        outcome: StepOutcome,
        reason: Option<FailureReason>,
        /// What yt-dlp, Windows or Fermata said about a failed save.
        detail: Option<String>,
        duration_ms: u64,
    },
    /// A post-live replay's save stopped after `duration_ms` because the watch page showed
    /// `reason`, so the VOD is saved instead and what the replay received is discarded.
    Switch {
        item: ItemId,
        reason: Watch,
        duration_ms: u64,
    },
    /// A comparison with the representative.
    Check {
        item: ItemId,
        stage: Stage,
        method: Method,
        verdict: Verdict,
        /// The kinds of the reasons, without paths or messages.
        reasons: Vec<String>,
        defects: usize,
        match_rate: Option<f64>,
        decoding_ms: u64,
        elapsed_ms: u64,
    },
    /// The outcome of a check, once the Archive holds it: what was discarded and excerpted.
    Applied {
        item: ItemId,
        stage: Stage,
        outcome: Outcome,
        duration_ms: u64,
    },
    Settle {
        item: ItemId,
        reason: SettleReason,
    },
    /// A sweep of the trash for versions discarded 7 days ago.
    Trash {
        outcome: StepOutcome,
        items: usize,
    },
}

/// How a setlist check ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetlistOutcome {
    Done,
    Throttled,
    Unavailable,
    /// The item needs a sign-in that no one gave, or the session expired.
    SignIn,
    /// Signed in, and the account still cannot watch it.
    NotEntitled,
    Network,
    /// A response was not what Fermata reads.
    Parse,
    Storage,
    /// The item has no YouTube video.
    Unsupported,
    Interrupted,
}

/// One setlist check of a broadcast. Holds counts only, never comment text or continuations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setlist {
    pub item: ItemId,
    pub manual: bool,
    /// The first collection, which may read extra comment pages.
    pub first: bool,
    pub start: Timestamp,
    pub duration_ms: u64,
    pub outcome: SetlistOutcome,
    /// A high-confidence source was present.
    pub high: bool,
    pub requests: u32,
    pub bytes: u64,
    /// Comment pages read, extra pages included.
    pub pages: u32,
    pub extra_pages: u32,
    /// An extra page held a high-confidence source or a comment with five song lines.
    pub extra_found: bool,
    pub reply_pages: u32,
    /// Sources seen.
    pub sources: usize,
    pub signed_in: bool,
    /// Attempts spent in the current round.
    pub attempts: u32,
    /// When the next check runs, as far as automation allows.
    pub next: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub item: ItemId,
    pub manual: bool,
    pub input: Option<crate::archive::VersionId>,
    pub model_version: Option<u32>,
    pub prompt_version: u32,
    pub duration_ms: u64,
    pub paused_ms: u64,
    pub segments: usize,
    /// Sentences kept.
    pub accepted: usize,
    /// Rejected proposals, which `rejections` counts by reason.
    pub rejected: usize,
    pub rejections: crate::summaries::Rejections,
    pub duplicates: usize,
    pub near_duplicates: usize,
    /// Sentences dropped for saying nothing.
    pub filler: usize,
    /// Segments left as original text.
    #[serde(default)]
    pub omitted: usize,
    #[serde(flatten)]
    pub outcome: DetectionOutcome,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LanguageRuntime {
    pub tag: String,
    pub device: crate::archive::summary::Device,
    pub fallback: Option<crate::language::Error>,
    pub load_ms: u64,
    pub generation_ms: u64,
    #[serde(flatten)]
    pub outcome: RuntimeOutcome,
}

/// The translator beside the player. Never names a text, a person or a service.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Translation {
    Load {
        /// The catalog's ID.
        model: String,
        device: crate::archive::summary::Device,
        /// What keeps it off the GPU.
        fallback: Option<crate::language::Error>,
        load_ms: u64,
        #[serde(flatten)]
        outcome: RuntimeOutcome,
    },
    Unload,
    /// What an hour, or the rest of a session, came to.
    Lines(TranslationCounts),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationCounts {
    /// Distinct texts that the model translated.
    pub translated: u32,
    /// Lines shown without asking the model.
    pub cached: u32,
    /// Distinct texts that stay as they are after a second try.
    pub rejected: u32,
    /// Second tries.
    pub retried: u32,
}

/// One run or connection check through an API. Never names the service or the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LanguageApi {
    pub check: bool,
    /// Requests sent, repeated ones included.
    pub requests: u32,
    pub duration_ms: u64,
    #[serde(flatten)]
    pub outcome: RuntimeOutcome,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RuntimeOutcome {
    Done,
    Cancelled,
    Failed { failure: crate::language::Error },
}

impl RuntimeOutcome {
    pub fn of<T>(result: &Result<T, crate::language::Error>) -> Self {
        match result {
            Ok(_) => Self::Done,
            Err(crate::language::Error::Cancelled) => Self::Cancelled,
            Err(failure) => Self::Failed { failure: *failure },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub item: ItemId,
    pub manual: bool,
    /// The transcribed version, `None` when the item had no saved representative.
    pub input: Option<crate::archive::VersionId>,
    pub model_version: Option<u32>,
    pub start: Timestamp,
    pub duration_ms: u64,
    pub paused_ms: u64,
    pub audio_seconds: f64,
    pub skipped_seconds: f64,
    pub segments: usize,
    #[serde(flatten)]
    pub outcome: DetectionOutcome,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Detection {
    pub item: ItemId,
    pub manual: bool,
    pub input: DetectionInput,
    pub model_version: Option<u32>,
    pub start: Timestamp,
    pub duration_ms: u64,
    pub paused_ms: u64,
    pub audio_seconds: f64,
    pub spans: usize,
    #[serde(flatten)]
    pub outcome: DetectionOutcome,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionInput {
    Local(crate::archive::VersionId),
    Online,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum DetectionOutcome {
    Done,
    Cancelled,
    Failed { failure: DetectionFailure },
}

/// Why an analysis failed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum DetectionFailure {
    Package,
    MissingMedia,
    Io,
    Tool,
    Download,
    Decode,
    Model,
    Storage,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicAsset {
    Songdb,
    Detector,
    Speech,
    Summary,
    Translation,
    Embedding,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum MusicDownload {
    Installed {
        asset: MusicAsset,
        old_version: Option<i64>,
        new_version: i64,
        compressed_bytes: u64,
        duration_ms: u64,
    },
    Failed {
        asset: MusicAsset,
        failure: String,
        wait_seconds: u64,
    },
}
