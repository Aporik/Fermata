//! Drives a live item's promotion, from the end of its broadcast until it settles.
//!
//! Once a capture ends, P18 hands the item off with a [`Purpose::Promote`] job. Its first run
//! [`begin`]s watching from that moment, when the item is `provisional` and has a recording with
//! a broadcast map. The monitor then reads the watch page when [`Progress::probe`] says, and
//! hands each read to [`observe`], which decides what to save and queues the job again.
//! [`Promoter::run`] runs it: it saves the later version, compares it with the representative,
//! applies the outcome, and settles the item.
//!
//! Every change to the Archive is first written to the Workspace as a [`Pending`] plan, so an
//! interrupted job finishes the plan rather than deciding again. Nothing is discarded unless the
//! comparison proved what holds it, and a failed or cancelled check discards nothing.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use jiff::Timestamp;

use super::decide::{Prefer, decide};
use super::excerpt::{own_ranges, slice};
use super::gate::Gate;
use super::join::handed_back;
use super::progress::{
    Check, Height, Lack, MAX_SAVE_FAILURES, Outcome, Pending, Plan, Progress, Seen, SettleReason,
    Settled, Stage,
};
use super::switch;
use super::versions::{estimated_overlap, parts, uncompared};
use super::watch::{self, ARCHIVED_AT_MOST, Probe, WATCH_WINDOW, Watch};
use super::{Comparator, DefectKind, Method, Part, Range, Reason, Verdict};
use crate::MediaKind;
use crate::archive::{
    self, Archive, ChatMode, ChatView, Item, ItemId, Live, Origin, Version, VersionId,
};
use crate::diagnostics::{self, StepOutcome};
use crate::import::Cancel;
use crate::index::{self, Workspace};
use crate::queue::{self, Job, Purpose};
use crate::youtube::chat;
use crate::youtube::download::FailureReason;

/// An ended stream is not archived when it ran longer than [`ARCHIVED_AT_MOST`], and its watch
/// page still shows it unprocessed this long after the end.
const UNARCHIVED_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_hours(1);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Archive(#[from] archive::Error),
    #[error(transparent)]
    Index(#[from] index::Error),
    #[error("item {0} is not a provisional live item with a recording of a YouTube video")]
    NotLive(ItemId),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Why a later version could not be saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveError {
    pub reason: FailureReason,
    pub detail: String,
}

/// Saves a live item's later version with the stage's origin, through yt-dlp in the app.
pub trait Saver {
    /// Adds `stage` of `item` as a new version. `Ok(false)` when cancelled.
    fn save(
        &self,
        item: ItemId,
        stage: Stage,
        cancel: &Cancel,
    ) -> std::result::Result<bool, SaveError>;
}

/// Starts watching for `item`'s later versions after its broadcast ended at `ended`. Returns the
/// promotion it already has, so calling it again changes nothing.
pub fn begin(
    archive: &Archive,
    workspace: &mut Workspace,
    item: ItemId,
    ended: Timestamp,
    now: Timestamp,
) -> Result<Progress> {
    if let Some(progress) = workspace.promotion(item)? {
        return Ok(progress);
    }
    let record = &archive
        .catalog()
        .items
        .get(&item)
        .ok_or(Error::NotLive(item))?
        .record;
    let video = recorded_video(record).ok_or(Error::NotLive(item))?;
    let progress = Progress::new(item, video.to_owned(), ended, now);
    workspace.put_promotion(&progress)?;
    Ok(progress)
}

/// The YouTube video of `record` when a promotion can begin: a provisional live item with a mapped
/// recording.
fn recorded_video(record: &Item) -> Option<&str> {
    let recorded = (record.versions().iter())
        .any(|version| version.origin == Origin::Recording && !version.map.is_empty());
    let video = record.youtube_source()?;
    (recorded && record.live == Some(Live::Provisional)).then_some(video.id.as_str())
}

/// Whether a promotion job has work after a capture of `record` ended: its promotion can begin,
/// or has not settled.
pub fn follows_capture(workspace: &Workspace, record: &Item) -> index::Result<bool> {
    Ok(match workspace.promotion(record.id())? {
        Some(progress) => progress.settled.is_none(),
        None => recorded_video(record).is_some(),
    })
}

/// What [`observe`] did.
#[derive(Clone, Debug, PartialEq)]
pub struct Observed {
    pub progress: Progress,
    /// Jobs it queued.
    pub queued: Vec<Job>,
}

/// Records a read of `item`'s watch page at `now`, or a read that failed when `probe` is `None`,
/// and queues what it calls for. `None` for an item without a promotion.
pub fn observe(
    archive: &Archive,
    workspace: &mut Workspace,
    item: ItemId,
    probe: Option<Probe>,
    now: Timestamp,
) -> Result<Option<Observed>> {
    let Some(mut progress) = workspace.promotion(item)? else {
        return Ok(None);
    };
    let mut queued = Vec::new();
    let record = archive
        .catalog()
        .items
        .get(&item)
        .map(|entry| &entry.record);
    let Some(record) = record.filter(|_| progress.settled.is_none()) else {
        progress.probe = None;
        workspace.put_promotion(&progress)?;
        return Ok(Some(Observed { progress, queued }));
    };
    // Saved once, even if since discarded, so a replay that lost its check is not saved again.
    let checked: Vec<Stage> = progress.checks.iter().map(|check| check.stage).collect();
    let has = |stage: Stage| {
        let origin = stage.origin();
        (record.versions().iter()).any(|version| version.origin == origin)
            || (record.trash().iter()).any(|trashed| trashed.version.origin == origin)
            || checked.contains(&stage)
    };
    let representative = record.representative().map(|version| version.id);
    if let Some(probe) = probe {
        progress.seen = Some(Seen {
            watch: probe.watch,
            at: now,
        });
        if let Some(quality) = progress.asked.take()
            && let Some(purpose) = handed_back(workspace, item, probe.watch)?
        {
            let origin = queue::Origin::User;
            queued.push(queue::enqueue(
                workspace, item, purpose, quality, origin, now,
            )?);
        }
        if matches!(
            probe.watch,
            Watch::PostLive | Watch::Processed | Watch::Unavailable
        ) {
            workspace.broadcast_ended(item)?;
        }
        let long = broadcast_length(record) > ARCHIVED_AT_MOST;
        match probe.watch {
            Watch::Unavailable => {
                let reason = if long {
                    SettleReason::Unarchived
                } else {
                    SettleReason::Unavailable
                };
                progress.settle.get_or_insert(reason);
            }
            Watch::Unprocessed if long && now >= progress.ended + UNARCHIVED_AFTER => {
                progress.settle.get_or_insert(SettleReason::Unarchived);
            }
            Watch::PostLive
                if !has(Stage::PostLive)
                    && !has(Stage::Vod)
                    && progress.failures.post_live < MAX_SAVE_FAILURES =>
            {
                progress.save.get_or_insert(Stage::PostLive);
            }
            // Straight to the VOD, even when the replay was never saved, unless the page lists
            // only heights below the representative's and the window has not passed.
            Watch::Processed if !has(Stage::Vod) && progress.failures.vod < MAX_SAVE_FAILURES => {
                let held = (progress.height)
                    .filter(|height| Some(height.version) == representative)
                    .and_then(|height| height.pixels);
                match (probe.height, held) {
                    (Some(listed), Some(held))
                        if listed < held && now < progress.ended + WATCH_WINDOW =>
                    {
                        progress.lower = Some(listed);
                    }
                    _ => {
                        progress.lower = None;
                        progress.save = Some(Stage::Vod);
                    }
                }
            }
            _ => {}
        }
        if probe.chat_replay && !progress.chat && !has_full_replay(record) {
            queued.push(queue::promote(workspace, item, Purpose::Chat, now)?);
            progress.chat = true;
        }
    }
    // A VOD processed by the time of a late read is still saved, and so is a lower one that
    // waited, for the ranges only it holds.
    let saving = progress.save == Some(Stage::Vod);
    if now >= progress.ended + WATCH_WINDOW && !has(Stage::Vod) && !saving {
        if progress.lower.is_some() && progress.failures.vod < MAX_SAVE_FAILURES {
            progress.save = Some(Stage::Vod);
        } else {
            progress.settle.get_or_insert(SettleReason::Unprocessed);
        }
    }
    let saving = progress.save == Some(Stage::Vod);
    // A failed VOD save starts the reads again.
    let done = progress.settle.is_some() || has(Stage::Vod) || saving;
    progress.probe = if done {
        None
    } else {
        watch::next_probe(progress.ended, now)
    };
    let work = progress.has_work() || uncompared(record, &progress).is_some();
    workspace.put_promotion(&progress)?;
    if work {
        queued.push(queue::promote(workspace, item, Purpose::Promote, now)?);
    }
    Ok(Some(Observed { progress, queued }))
}

/// Settles `item` as the person asks. Nothing more is saved or compared, though a comparison
/// already decided finishes its plan. The app cancels a running promotion job first. `None` for an item without a promotion.
pub fn settle_now(workspace: &mut Workspace, item: ItemId, now: Timestamp) -> Result<Option<Job>> {
    let Some(mut progress) = workspace.promotion(item)? else {
        return Ok(None);
    };
    if progress.settled.is_some() {
        return Ok(None);
    }
    progress.settle = Some(SettleReason::Requested);
    progress.probe = None;
    workspace.put_promotion(&progress)?;
    Ok(Some(queue::promote(
        workspace,
        item,
        Purpose::Promote,
        now,
    )?))
}

/// Settles `item`, whose media the person deletes, without its job, which must not run. Nothing more
/// is saved for it, and a save by hand is a save of its own again.
pub(crate) fn settle_deleted(
    workspace: &mut Workspace,
    item: ItemId,
    now: Timestamp,
) -> index::Result<()> {
    if let Some(mut progress) = workspace.promotion(item)?
        && progress.settled.is_none()
    {
        progress.settled = Some(Settled {
            reason: SettleReason::Requested,
            at: now,
        });
        progress.settle = None;
        progress.save = None;
        progress.probe = None;
        progress.asked = None;
        workspace.put_promotion(&progress)?;
    }
    queue::cancel(workspace, item, Purpose::Promote)?;
    Ok(())
}

/// Queues each unsettled promotion with work left whose job is done, as when work arrived just as
/// its job finished. An ended job stays ended, and a cancelled one too unless settling now asked
/// for it, except a job that ended because ffmpeg was missing, whether or not its promotion began.
/// The runner holds promotions while the Archive was opened without ffmpeg, so such a job waits
/// once queued and runs once an Archive is opened with it.
pub fn resume(workspace: &mut Workspace, now: Timestamp) -> Result<Vec<Job>> {
    let mut items = Vec::new();
    for progress in workspace.promotions()? {
        if progress.settled.is_some() || !progress.has_work() {
            continue;
        }
        let finished = match workspace.job(progress.item, Purpose::Promote)? {
            None => true,
            Some(job) => match job.state {
                queue::State::Done => true,
                queue::State::Cancelled => progress.settle == Some(SettleReason::Requested),
                _ => false,
            },
        };
        if finished {
            items.push(progress.item);
        }
    }
    for job in workspace.jobs_in(&[queue::State::Ended])? {
        let missing = job.purpose == Purpose::Promote
            && job.reason == Some(FailureReason::MissingTool)
            && !items.contains(&job.item);
        let settled = (workspace.promotion(job.item)?).is_some_and(|p| p.settled.is_some());
        if missing && !settled {
            items.push(job.item);
        }
    }
    let mut queued = Vec::new();
    for item in items {
        queued.push(queue::promote(workspace, item, Purpose::Promote, now)?);
    }
    Ok(queued)
}

/// Seconds from the broadcast's start to the end of the last mapped version.
fn broadcast_length(record: &Item) -> f64 {
    (record.versions().iter())
        .flat_map(|version| &version.map)
        .map(|span| span.broadcast + span.length)
        .fold(0.0, f64::max)
}

fn has_full_replay(record: &Item) -> bool {
    record.attachments().iter().any(|attachment| {
        attachment
            .chat
            .as_ref()
            .is_some_and(|chat| chat.mode == ChatMode::Replay && chat.view == ChatView::Full)
    })
}

/// Work currently running, excluding watch probes and waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Saving(Stage),
    Comparing(Stage),
    Applying(Stage),
}

/// Runs promotion jobs. It holds no lock while it saves or compares.
pub struct Promoter<'a> {
    pub archive: &'a Mutex<Archive>,
    pub workspace: &'a Mutex<Workspace>,
    /// Shared with the analysis lane, so a plan never replaces what a run reads.
    pub gate: &'a Gate,
    pub comparator: &'a Comparator,
    pub saver: &'a dyn Saver,
    pub report: &'a dyn Fn(Activity),
    pub log: &'a dyn Fn(diagnostics::Promotion),
}

impl Promoter<'_> {
    /// Does everything `item`'s promotion is waiting on.
    pub fn run(&self, item: ItemId, cancel: &Cancel) -> queue::Outcome {
        let outcome = self.steps(item, cancel);
        // Settling, a post-live replay that became the representative, or a save that ended may
        // have made the item ready for its held transcript. A disconnected Archive cannot show
        // the language its info.json names.
        let archive = lock(self.archive);
        if archive.is_connected() {
            let _ = lock(self.workspace).transcript_due(&archive, item);
        }
        drop(archive);
        match outcome {
            Ok(outcome) => outcome,
            Err(Error::Archive(error)) if !lock(self.archive).is_connected() => {
                let _ = error;
                queue::Outcome::Interrupted
            }
            Err(error) => queue::Outcome::Failed {
                reason: FailureReason::Storage,
                detail: error.to_string(),
            },
        }
    }

    fn steps(&self, item: ItemId, cancel: &Cancel) -> Result<queue::Outcome> {
        loop {
            if cancel.is_cancelled() {
                return self.cancelled(item);
            }
            let Some(mut progress) = lock(self.workspace).promotion(item)? else {
                if !self.begin(item)? {
                    return Ok(queue::Outcome::Done);
                }
                continue;
            };
            if let Some(pending) = progress.pending.take() {
                (self.report)(Activity::Applying(pending.check.stage));
                if !self.apply(&mut progress, pending, cancel)? {
                    return self.cancelled(item);
                }
                continue;
            }
            if progress.settled.is_some() {
                return Ok(queue::Outcome::Done);
            }
            if progress.settle == Some(SettleReason::Requested) {
                self.settle(&mut progress, SettleReason::Requested)?;
                continue;
            }
            let record = self.record(item)?;
            self.measure(&mut progress, &record)?;
            if let Some((candidate, stage)) = uncompared(&record, &progress) {
                let candidate = candidate.clone();
                (self.report)(Activity::Comparing(stage));
                if !self.check(&mut progress, &record, &candidate, stage, cancel)? {
                    return self.cancelled(item);
                }
                continue;
            }
            if let Some(reason) = progress.settle {
                self.settle(&mut progress, reason)?;
                continue;
            }
            if let Some(stage) = progress.save {
                (self.report)(Activity::Saving(stage));
                if let Some(outcome) = self.save(&mut progress, stage, cancel)? {
                    return Ok(outcome);
                }
                continue;
            }
            return Ok(queue::Outcome::Done);
        }
    }

    /// Starts watching for the item's later versions, as the first run after its capture ended
    /// does. Returns `false` for an item without a mapped recording, which has nothing to promote.
    fn begin(&self, item: ItemId) -> Result<bool> {
        let now = Timestamp::now();
        let begun = begin(
            &lock(self.archive),
            &mut lock(self.workspace),
            item,
            now,
            now,
        );
        match begun {
            Ok(_) => {
                (self.log)(diagnostics::Promotion::Begin { item, ended: now });
                Ok(true)
            }
            Err(Error::NotLive(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Measures the representative's picture once it changes, so [`observe`] can hold the save
    /// of a VOD listed only at lower heights. One that cannot be read stays unmeasured, and the
    /// VOD's save does not wait.
    fn measure(&self, progress: &mut Progress, record: &Item) -> Result<()> {
        let Some(representative) = record.representative() else {
            return Ok(());
        };
        if (progress.height).is_some_and(|height| height.version == representative.id) {
            return Ok(());
        }
        let pixels = if representative.kind == MediaKind::Audio {
            None
        } else {
            let folder = lock(self.archive).item_folder(record.id())?;
            match self
                .comparator
                .height(&folder.join(representative.file_name()))
            {
                Ok(pixels) => pixels,
                Err(_) => return Ok(()),
            }
        };
        let height = Height {
            version: representative.id,
            pixels,
        };
        self.update(progress, |latest| latest.height = Some(height))
    }

    /// Whether `candidate`, a VOD, holds a lower picture than `representative`, by the height
    /// [`Self::measure`] stored for it. Sound alone compares by sound, and a height that cannot
    /// be read lowers nothing.
    fn lower(
        &self,
        progress: &Progress,
        folder: &Path,
        candidate: &Version,
        representative: &Version,
    ) -> bool {
        let held = (progress.height)
            .filter(|height| height.version == representative.id)
            .and_then(|height| height.pixels);
        let Some(held) = held else {
            return false;
        };
        match self.comparator.height(&folder.join(candidate.file_name())) {
            Ok(listed) => listed.is_none_or(|listed| listed < held),
            Err(_) => false,
        }
    }

    /// A job that settling now cancelled runs again at once to settle, after finishing any plan
    /// it was applying.
    fn cancelled(&self, item: ItemId) -> Result<queue::Outcome> {
        let progress = lock(self.workspace).promotion(item)?;
        let requested = progress.is_some_and(|progress| {
            progress.settled.is_none() && progress.settle == Some(SettleReason::Requested)
        });
        Ok(if requested {
            queue::Outcome::Interrupted
        } else {
            queue::Outcome::Cancelled
        })
    }

    fn record(&self, item: ItemId) -> Result<Item> {
        let archive = lock(self.archive);
        let entry =
            (archive.catalog().items.get(&item)).ok_or(archive::Error::UnknownItem(item))?;
        Ok(entry.record.clone())
    }

    /// Applies `edit` to the stored progress under one Workspace lock, so a concurrent
    /// `observe` or `settle_now` is not overwritten, and refreshes `progress`.
    fn update(&self, progress: &mut Progress, edit: impl FnOnce(&mut Progress)) -> Result<()> {
        let mut workspace = lock(self.workspace);
        let mut latest = (workspace.promotion(progress.item)?).unwrap_or_else(|| progress.clone());
        edit(&mut latest);
        workspace.put_promotion(&latest)?;
        *progress = latest;
        Ok(())
    }

    /// Saves `stage`. Returns the job's outcome when it must stop.
    fn save(
        &self,
        progress: &mut Progress,
        stage: Stage,
        cancel: &Cancel,
    ) -> Result<Option<queue::Outcome>> {
        let start = Instant::now();
        let saved = match stage {
            Stage::PostLive => {
                switch::save_replay(self.workspace, self.saver, progress.item, cancel)
            }
            Stage::Vod => self.saver.save(progress.item, stage, cancel),
        };
        if stage == Stage::PostLive
            && switch::gave_way(self.workspace, progress.item, &saved, cancel)
        {
            (self.log)(diagnostics::Promotion::Switch {
                item: progress.item,
                reason: Watch::Processed,
                duration_ms: millis(start),
            });
            return Ok(None);
        }
        let log = |outcome, error: Option<&SaveError>| {
            (self.log)(diagnostics::Promotion::Save {
                item: progress.item,
                stage,
                outcome,
                reason: error.map(|error| error.reason),
                duration_ms: millis(start),
            });
        };
        // The detail of a failure that counts toward the stage's limit.
        let mut counted = None;
        let stop = match saved {
            Ok(true) => {
                log(StepOutcome::Done, None);
                None
            }
            Ok(false) => {
                log(StepOutcome::Cancelled, None);
                return self.cancelled(progress.item).map(Some);
            }
            Err(error) => {
                log(StepOutcome::Failed, Some(&error));
                match error.reason {
                    // The queue backs off and runs the job again.
                    FailureReason::Limited | FailureReason::BotCheck => {
                        Some(queue::Outcome::Failed {
                            reason: error.reason,
                            detail: error.detail,
                        })
                    }
                    // The page moved on between the probe and the save, so the next probe says.
                    FailureReason::NotReady => Some(queue::Outcome::Done),
                    _ => {
                        counted = Some(error.detail);
                        Some(queue::Outcome::Done)
                    }
                }
            }
        };
        let retry = matches!(stop, Some(queue::Outcome::Failed { .. }));
        let now = Timestamp::now();
        // Counted on the latest record, which a save by hand may have reset while this one ran.
        self.update(progress, |latest| {
            if let Some(detail) = counted {
                *latest.failures.of(stage) += 1;
                if stage == Stage::PostLive {
                    latest.replay_error = Some(detail);
                }
            }
            if retry {
                return;
            }
            if latest.save == Some(stage) {
                latest.save = None;
            }
            if stop.is_some() && latest.probe.is_none() && latest.settle.is_none() {
                // A failed VOD save reads the page again, unless the window has passed.
                latest.probe = watch::next_probe(latest.ended, now);
                if latest.probe.is_none() {
                    latest.settle = Some(SettleReason::Unprocessed);
                }
            }
        })?;
        // A settle that arrived during the save needs nothing from YouTube.
        if progress.settle.is_some() {
            return Ok(None);
        }
        Ok(stop)
    }

    /// Compares `candidate` with the versions it would replace and records the plan. Returns
    /// `false` when cancelled, recording nothing.
    fn check(
        &self,
        progress: &mut Progress,
        record: &Item,
        candidate: &Version,
        stage: Stage,
        cancel: &Cancel,
    ) -> Result<bool> {
        let folder = lock(self.archive).item_folder(record.id())?;
        let Some(representative) = record.representative().cloned() else {
            let plan = Plan::Keep {
                candidate: candidate.id,
                map: Vec::new(),
                why: Some("the item has no representative".into()),
            };
            return self.plan(progress, uncomparable(candidate.id, stage), plan, stage);
        };
        let parts = parts(record, candidate.id, progress);
        let paths: Vec<PathBuf> = (parts.iter())
            .map(|version| folder.join(version.file_name()))
            .collect();
        let sides: Vec<Part> = (parts.iter().zip(&paths))
            .map(|(version, path)| Part {
                path,
                map: &version.map,
            })
            .collect();
        let path = folder.join(candidate.file_name());
        let comparison = if sides.is_empty() {
            None
        } else if stage == Stage::PostLive && representative.origin == Origin::Recording {
            Some(self.comparator.prove_replay(&sides, &path, cancel))
        } else {
            Some(self.comparator.compare(&sides, &path, cancel))
        };
        let Some(comparison) = comparison else {
            let plan = Plan::Keep {
                candidate: candidate.id,
                map: Vec::new(),
                why: Some("no version has a broadcast map to compare with".into()),
            };
            return self.plan(progress, uncomparable(candidate.id, stage), plan, stage);
        };
        if comparison.reasons.contains(&Reason::Cancelled) {
            return Ok(false);
        }
        (self.log)(diagnostics::Promotion::Check {
            item: record.id(),
            stage,
            method: comparison.method,
            verdict: comparison.verdict,
            reasons: comparison.reasons.iter().map(reason_kind).collect(),
            defects: comparison.defects.len(),
            match_rate: comparison.match_rate,
            decoding_ms: comparison.decoding.as_millis() as u64,
            elapsed_ms: comparison.elapsed.as_millis() as u64,
        });
        let prefer = match stage {
            Stage::PostLive => Prefer::Wider,
            Stage::Vod if self.lower(progress, &folder, candidate, &representative) => {
                Prefer::Earlier
            }
            Stage::Vod => Prefer::Later,
        };
        let plan = decide(&comparison, candidate, &representative, &parts, prefer);
        let veto = if estimated_overlap(&parts) {
            Some("compared versions overlap where a map is estimated")
        } else if plan.discards().iter().any(|id| progress.discarded(*id)) {
            Some("the person restored a version it would discard")
        } else {
            None
        };
        let plan = match veto {
            Some(why) => Plan::Keep {
                candidate: candidate.id,
                map: comparison.map.clone(),
                why: Some(why.into()),
            },
            None => plan,
        };
        let check = Check {
            candidate: candidate.id,
            against: representative.id,
            stage,
            method: comparison.method,
            verdict: comparison.verdict,
            reasons: comparison.reasons,
            defects: comparison.defects,
            match_rate: comparison.match_rate,
            decoding_ms: comparison.decoding.as_millis() as u64,
            elapsed_ms: comparison.elapsed.as_millis() as u64,
            outcome: None,
            at: Timestamp::now(),
        };
        self.plan(progress, check, plan, stage)
    }

    fn plan(
        &self,
        progress: &mut Progress,
        check: Check,
        plan: Plan,
        stage: Stage,
    ) -> Result<bool> {
        self.update(progress, |latest| {
            latest.pending = Some(Pending { check, plan });
            if stage == Stage::Vod {
                latest.settle.get_or_insert(SettleReason::VodCompared);
            }
        })?;
        Ok(true)
    }

    /// Makes the Archive hold what `pending` planned, then records the check. Each step can run
    /// again after an interruption. A plan that may replace or discard a version first waits
    /// for an analysis run of the item to end. Returns `false` when cancelled, leaving the plan
    /// pending.
    fn apply(&self, progress: &mut Progress, pending: Pending, cancel: &Cancel) -> Result<bool> {
        let id = progress.item;
        let _applying = match pending.plan {
            Plan::Cover { .. } | Plan::Excerpt { .. } => match self.gate.apply(id, cancel) {
                Some(applying) => Some(applying),
                None => return Ok(false),
            },
            Plan::Keep { .. } => None,
        };
        let start = Instant::now();
        let Pending { mut check, plan } = pending;
        let outcome = match plan {
            Plan::Cover {
                keep,
                discard,
                candidate,
                map,
            } => {
                let mut archive = lock(self.archive);
                let mut workspace = lock(self.workspace);
                let _: archive::Saved = archive.discard(
                    id,
                    &discard,
                    archive::Reason::Covered,
                    &mut workspace,
                    |item| {
                        set_map(item, candidate, map);
                        let _ = item.set_representative(keep);
                    },
                )?;
                Outcome::Covered {
                    kept: keep,
                    discarded: discard,
                }
            }
            Plan::Excerpt {
                keep,
                reduce,
                candidate,
                map,
                lacks,
            } => {
                {
                    let mut archive = lock(self.archive);
                    let _: archive::Saved =
                        archive.update_item(id, None, &[], &mut lock(self.workspace), |item| {
                            set_map(item, candidate, map);
                        })?;
                }
                match self.excerpt(id, &reduce, &lacks, cancel)? {
                    Excerpts::Cancelled => return Ok(false),
                    Excerpts::Cut(excerpts) => {
                        let mut archive = lock(self.archive);
                        let _: archive::Saved = archive.discard(
                            id,
                            &reduce,
                            archive::Reason::Excerpted,
                            &mut lock(self.workspace),
                            |item| {
                                let _ = item.set_representative(keep);
                            },
                        )?;
                        Outcome::Excerpted {
                            kept: keep,
                            discarded: reduce,
                            excerpts,
                        }
                    }
                    Excerpts::Failed { why, made } => Outcome::KeptBoth {
                        why: Some(why),
                        excerpts: made,
                    },
                }
            }
            Plan::Keep {
                candidate,
                map,
                why,
            } => {
                if !map.is_empty() {
                    let mut archive = lock(self.archive);
                    let _: archive::Saved =
                        archive.update_item(id, None, &[], &mut lock(self.workspace), |item| {
                            set_map(item, candidate, map);
                        })?;
                }
                Outcome::KeptBoth {
                    why,
                    excerpts: Vec::new(),
                }
            }
        };
        // `why` can quote ffmpeg, which names paths.
        let logged = match &outcome {
            Outcome::KeptBoth { excerpts, .. } => Outcome::KeptBoth {
                why: None,
                excerpts: excerpts.clone(),
            },
            other => other.clone(),
        };
        (self.log)(diagnostics::Promotion::Applied {
            item: id,
            stage: check.stage,
            outcome: logged,
            duration_ms: millis(start),
        });
        check.outcome = Some(outcome);
        self.update(progress, |latest| {
            latest.pending = None;
            latest
                .checks
                .retain(|other| other.candidate != check.candidate);
            latest.checks.push(check);
        })?;
        Ok(true)
    }

    /// Adds excerpts of each version in `reduce` that hold what the representative `lacks`, one
    /// kind of lack at a time, skipping one that an interrupted run already added. One that
    /// cannot be cut keeps every version whole.
    fn excerpt(
        &self,
        id: ItemId,
        reduce: &[VersionId],
        lacks: &[Lack],
        cancel: &Cancel,
    ) -> Result<Excerpts> {
        let folder = lock(self.archive).item_folder(id)?;
        let mut kinds: Vec<(DefectKind, bool)> = Vec::new();
        for lack in lacks {
            if !kinds.contains(&(lack.defect, lack.sound)) {
                kinds.push((lack.defect, lack.sound));
            }
        }
        let mut excerpts = Vec::new();
        for &version in reduce {
            let record = self.record(id)?;
            let Some(source) = record.versions().iter().find(|v| v.id == version).cloned() else {
                // Discarded by an interrupted run, after its excerpts were added.
                continue;
            };
            let path = folder.join(source.file_name());
            for &(defect, sound) in &kinds {
                let kind = if sound { MediaKind::Audio } else { source.kind };
                let ranges: Vec<Range> = (lacks.iter())
                    .filter(|lack| (lack.defect, lack.sound) == (defect, sound))
                    .map(|lack| lack.range())
                    .collect();
                for range in own_ranges(&source.map, &ranges) {
                    if cancel.is_cancelled() {
                        return Ok(Excerpts::Cancelled);
                    }
                    let cut = match self.comparator.cut_for(&path, source.kind, sound, range) {
                        Ok(cut) => cut,
                        Err(why) => {
                            return Ok(Excerpts::Failed {
                                why,
                                made: excerpts,
                            });
                        }
                    };
                    let map = slice(&source.map, cut.start, cut.end);
                    if map.is_empty() {
                        continue;
                    }
                    let record = self.record(id)?;
                    if let Some(done) = (record.versions().iter()).find(|v| {
                        v.origin == Origin::Excerpt
                            && (v.kind, v.defect) == (kind, Some(defect))
                            && v.map == map
                            && !reduce.contains(&v.id)
                    }) {
                        excerpts.push(done.id);
                        continue;
                    }
                    let mut staged = lock(self.archive).stage_media(kind, Origin::Excerpt)?;
                    if let Err(why) = self.comparator.excerpt(&path, &cut, kind, staged.path()) {
                        return Ok(Excerpts::Failed {
                            why,
                            made: excerpts,
                        });
                    }
                    staged.set_map(map);
                    staged.set_defect(defect);
                    staged.flush()?;
                    let mut archive = lock(self.archive);
                    let _: archive::Saved = archive.update_item(
                        id,
                        Some(&staged),
                        &[],
                        &mut lock(self.workspace),
                        |_| {},
                    )?;
                    excerpts.push(staged.version().id);
                }
            }
        }
        Ok(Excerpts::Cut(excerpts))
    }

    fn settle(&self, progress: &mut Progress, reason: SettleReason) -> Result<()> {
        {
            let mut archive = lock(self.archive);
            let _: archive::Saved = archive.update_item(
                progress.item,
                None,
                &[],
                &mut lock(self.workspace),
                |item| {
                    item.live = Some(Live::Settled);
                },
            )?;
        }
        self.update(progress, |latest| {
            latest.settled = Some(Settled {
                reason,
                at: Timestamp::now(),
            });
            latest.settle = None;
            latest.save = None;
            latest.probe = None;
        })?;
        (self.log)(diagnostics::Promotion::Settle {
            item: progress.item,
            reason,
        });
        // A failure keeps the realtime chat whole, which loses nothing.
        let _ = chat::live::reduce(self.archive, self.workspace, progress.item);
        Ok(())
    }
}

enum Excerpts {
    Cut(Vec<VersionId>),
    Failed { why: String, made: Vec<VersionId> },
    Cancelled,
}

/// A check of a candidate that nothing could be compared with.
fn uncomparable(candidate: VersionId, stage: Stage) -> Check {
    Check {
        candidate,
        against: candidate,
        stage,
        method: Method::Alignment,
        verdict: Verdict::Uncertain,
        reasons: Vec::new(),
        defects: Vec::new(),
        match_rate: None,
        decoding_ms: 0,
        elapsed_ms: 0,
        outcome: None,
        at: Timestamp::now(),
    }
}

fn set_map(item: &mut Item, version: VersionId, map: Vec<archive::Span>) {
    if !map.is_empty() {
        let _ = item.set_map(version, map);
    }
}

fn reason_kind(reason: &Reason) -> String {
    serde_json::to_value(reason)
        .ok()
        .and_then(|value| value.get("kind")?.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn millis(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
