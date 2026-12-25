//! What a promotion takes over from the capture before it and from saves of its item, so an item's
//! media is got only once.

use jiff::Timestamp;

use super::progress::{Failures, MAX_SAVE_FAILURES, Progress, Stage};
use super::run::{Error, begin, observe};
use super::versions::uncompared;
use super::watch::{Probe, Watch};
use crate::archive::{Archive, Item, ItemId, Version};
use crate::index::{self, Workspace};
use crate::queue::{self, Job, Purpose};
use crate::youtube::catalog::Broadcast;
use crate::youtube::download::Quality;

/// Whether `item`'s promotion gets it the media that YouTube serves after the broadcast: its
/// capture was handed off, and it has not settled. Not while its last read of the watch page asked
/// for a sign-in, which only a save can give.
pub fn gets_media(workspace: &Workspace, item: ItemId) -> index::Result<bool> {
    gets_media_with(workspace, item, workspace.promotion(item)?.as_ref())
}

fn gets_media_with(
    workspace: &Workspace,
    item: ItemId,
    progress: Option<&Progress>,
) -> index::Result<bool> {
    Ok(match progress {
        Some(progress) => {
            let hidden = (progress.seen).is_some_and(|seen| seen.watch == Watch::SignInRequired);
            progress.settled.is_none() && (progress.has_work() || !hidden)
        }
        None => (workspace.job(item, Purpose::Promote)?).is_some_and(|job| job.state.is_open()),
    })
}

/// The first version that an item waits for its promotion to get.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Awaiting {
    /// The post-live replay, or the VOD if that comes first.
    Replay,
    /// Only the VOD, because the replay failed [`MAX_SAVE_FAILURES`] times, last with `error`.
    ReplayFailed { error: Option<String> },
}

/// What `record` waits for its promotion to get, while it has no version that YouTube serves after
/// the broadcast.
pub fn awaits(workspace: &Workspace, record: &Item) -> index::Result<Option<Awaiting>> {
    let progress = workspace.promotion(record.id())?;
    let later = |version: &Version| Stage::of(version.origin).is_some();
    if (progress.as_ref()).is_some_and(|progress| !progress.checks.is_empty())
        || record.versions().iter().any(later)
        || !gets_media_with(workspace, record.id(), progress.as_ref())?
    {
        return Ok(None);
    }
    Ok(Some(match progress {
        Some(progress) if progress.failures.post_live >= MAX_SAVE_FAILURES => {
            Awaiting::ReplayFailed {
                error: progress.replay_error,
            }
        }
        _ => Awaiting::Replay,
    }))
}

/// Begins the promotion of `item`, whose capture ended, so its page is read without waiting for
/// the save runner. With `replay`, the capture's last page served the post-live replay, whose save
/// is queued without another read. Returns when the broadcast ended if the promotion began here.
/// Call it only when it [`super::follows_capture`].
pub(crate) fn begin_after_capture(
    archive: &Archive,
    workspace: &mut Workspace,
    item: ItemId,
    replay: bool,
    now: Timestamp,
) -> index::Result<Option<Timestamp>> {
    let begins = workspace.promotion(item)?.is_none();
    let begun = begin(archive, workspace, item, now, now).and_then(|_| {
        if replay {
            let page = Probe {
                watch: Watch::PostLive,
                started: None,
                chat_replay: false,
                height: None,
            };
            observe(archive, workspace, item, Some(page), now)?;
        }
        Ok(())
    });
    match begun {
        Ok(()) => Ok(begins.then_some(now)),
        Err(Error::Index(error)) => Err(error),
        // The first run of the job says why.
        Err(Error::Archive(_) | Error::NotLive(_)) => Ok(None),
    }
}

/// Leaves a save of `item` by hand to its promotion, which [`gets_media`]. Its waiting job runs
/// now, and with no version to save or compare its page is read now too, which [hands the save
/// back](handed_back) if it must. A stage that failed too often is saved again. Returns its job,
/// if any.
pub(crate) fn join(
    archive: &Archive,
    workspace: &mut Workspace,
    item: ItemId,
    quality: Quality,
    now: Timestamp,
) -> index::Result<Option<Job>> {
    let job = workspace.job(item, Purpose::Promote)?;
    let mut work = job.is_some_and(|job| job.state.is_open());
    if let Some(mut progress) = workspace.promotion(item)? {
        let record = archive.catalog().items.get(&item);
        let version = progress.has_work()
            || record.is_some_and(|entry| uncompared(&entry.record, &progress).is_some());
        progress.failures = Failures::default();
        progress.replay_error = None;
        work |= version;
        if !version {
            progress.probe = Some(now);
            progress.asked = Some(quality);
        }
        workspace.put_promotion(&progress)?;
    }
    let job = work.then(|| queue::promote(workspace, item, Purpose::Promote, now));
    job.transpose()
}

/// Drops the media saves that wait beside a promotion which [`gets_media`], as an app that quit
/// between the two leaves them. Returns their items.
pub fn drop_saves(workspace: &mut Workspace) -> index::Result<Vec<ItemId>> {
    let mut dropped = Vec::new();
    for progress in workspace.promotions()? {
        if gets_media(workspace, progress.item)? && queue::drop_save(workspace, progress.item)? {
            dropped.push(progress.item);
        }
    }
    Ok(dropped)
}

/// What the save that a promotion [took](join) becomes after a read of the watch page: a recording
/// when the stream airs again. A members-only page tells a signed-out read nothing, so the Live
/// tab says there, and a save signs in for anything else.
pub(super) fn handed_back(
    workspace: &Workspace,
    item: ItemId,
    watch: Watch,
) -> index::Result<Option<Purpose>> {
    Ok(match watch {
        Watch::Live => Some(Purpose::Record),
        Watch::SignInRequired => {
            let live = (workspace.discovery(item)?)
                .is_some_and(|discovery| discovery.broadcast == Some(Broadcast::Live));
            Some(if live {
                Purpose::Record
            } else {
                Purpose::Media
            })
        }
        _ => None,
    })
}
