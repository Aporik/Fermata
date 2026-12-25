//! The `record` jobs of the queue, which the live supervisor runs instead of the save runner, and
//! the hand-off to the job that follows: the `promote` job of a capture, or the media save of a
//! missed stream.

use jiff::{SignedDuration, Timestamp};

use super::Replay;
use crate::archive::{Archive, ItemId};
use crate::index::Workspace;
use crate::promotion;
use crate::queue::{self, Context, Failure, Job, Purpose, Result, SaveEnd, State};
use crate::youtube::download::FailureReason;

/// A recording job that never found its stream live ends this long after it was first watched,
/// or after its scheduled start.
pub const WAIT: SignedDuration = SignedDuration::from_hours(7 * 24);

/// Every waiting and running recording job, oldest first.
pub fn open(workspace: &Workspace) -> Result<Vec<Job>> {
    let mut jobs = workspace.jobs_of(Purpose::Record, &[State::Waiting, State::Running])?;
    jobs.sort_by_key(|job| job.id);
    Ok(jobs)
}

/// Starts the wait of a recording job, once, from `from`.
pub fn watched(workspace: &mut Workspace, mut job: Job, from: Timestamp) -> Result<Job> {
    if job.ready_from.is_none() {
        job.ready_from = Some(from);
        workspace.put_job(&mut job)?;
    }
    Ok(job)
}

/// Marks the item's recording job running, once a probe said live, and drops the item's waiting
/// media save, which the recording and its promotion replace. A batch keeps its saves.
pub fn running(workspace: &mut Workspace, item: ItemId) -> Result<Option<Job>> {
    workspace.atomically(|workspace| {
        let Some(mut job) = workspace.job(item, Purpose::Record)? else {
            return Ok(None);
        };
        if job.state == State::Waiting {
            job.state = State::Running;
            job.at = None;
            workspace.put_job(&mut job)?;
        }
        queue::drop_save(workspace, item)?;
        Ok(Some(job))
    })
}

/// Puts the item's running recording job back to waiting, as when its storage failed, so the
/// supervisor watches its stream again.
pub fn interrupted(workspace: &mut Workspace, item: ItemId) -> Result<()> {
    if let Some(mut job) = workspace.job(item, Purpose::Record)?
        && job.state == State::Running
    {
        job.state = State::Waiting;
        workspace.put_job(&mut job)?;
    }
    Ok(())
}

/// How a capture ended. `over` is what YouTube served of the stream once a page showed that it
/// ended, and `None` when none did, as when it never aired or the person ended the recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The capture ended with `detail` saying how. `failed` when it broke, or a part could not
    /// be finalized.
    Recorded {
        detail: String,
        failed: bool,
        over: Option<Replay>,
    },
    /// Nothing was received: the stream ended before a probe found it live or before it sent
    /// anything, or it never aired. Its last probe went out in `context`.
    Missed {
        detail: String,
        context: Context,
        over: Option<Replay>,
    },
    /// The person ended the recording before anything was received.
    Cancelled,
    /// The stream is a YouTube Station, and nothing was received.
    Station,
}

/// What [`end`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct End {
    /// The recording job. `None` when the item had none.
    pub record: Option<Job>,
    /// The job that follows.
    pub next: Option<Job>,
    /// When the broadcast ended, if the item's promotion began here, before the first run of its
    /// job.
    pub began: Option<Timestamp>,
    /// What became of the item's media save, when the recording's failure is the save's too.
    pub save: Option<SaveEnd>,
}

/// Ends the item's recording job and, unless the person cancelled it, queues what follows in the
/// same transaction. A recording that the item holds goes to its promotion, even when this run
/// missed the stream, as after a crash between saving the last part and ending the job. An item
/// without media whose stream was missed goes to a media save, which waits for the replay. A
/// stream that ended no longer counts as listed live, and a promotion whose replay the last page
/// already served saves it without reading that page again. A Station queues nothing, and its media
/// save ends too.
pub fn end(
    archive: &Archive,
    workspace: &mut Workspace,
    item: ItemId,
    ending: Ending,
    now: Timestamp,
) -> Result<End> {
    workspace.atomically(|workspace| {
        let Some(mut job) = workspace.job(item, Purpose::Record)? else {
            return Ok(End::default());
        };
        job.at = None;
        let over = match &ending {
            Ending::Recorded { over, .. } | Ending::Missed { over, .. } => *over,
            Ending::Cancelled | Ending::Station => None,
        };
        let (state, failure, detail) = match &ending {
            Ending::Recorded {
                detail,
                failed: false,
                ..
            } => (State::Done, None, detail.clone()),
            Ending::Recorded { detail, .. } => (State::Ended, Some(Failure::Other), detail.clone()),
            Ending::Missed { detail, .. } => {
                (State::Ended, Some(Failure::NotReady), detail.clone())
            }
            Ending::Cancelled => (State::Cancelled, None, "cancelled".to_owned()),
            Ending::Station => (
                State::Ended,
                Some(Failure::from(FailureReason::Station)),
                "station".to_owned(),
            ),
        };
        job.state = state;
        job.failure = failure;
        job.reason = (ending == Ending::Station).then_some(FailureReason::Station);
        job.detail = Some(detail);
        workspace.put_job(&mut job)?;
        if over.is_some() || ending == Ending::Station {
            workspace.broadcast_ended(item)?;
        }
        let Some(entry) = archive.catalog().items.get(&item) else {
            return Ok(End {
                record: Some(job),
                ..End::default()
            });
        };
        let (mut began, mut save) = (None, None);
        let next = match ending {
            Ending::Cancelled => None,
            _ if promotion::follows_capture(workspace, &entry.record)? => {
                let next = queue::hand_off(workspace, item, job.origin, now)?;
                queue::drop_save(workspace, item)?;
                let replay = over == Some(Replay::PostLive);
                began = promotion::begin_after_capture(archive, workspace, item, replay, now)?;
                Some(next)
            }
            Ending::Missed { context, .. } if entry.record.versions().is_empty() => {
                Some(queue::save_missed(workspace, &job, context, now)?)
            }
            Ending::Station => {
                save = queue::end_save(workspace, &job, now)?;
                None
            }
            Ending::Missed { .. } | Ending::Recorded { .. } => None,
        };
        Ok(End {
            record: Some(job),
            next,
            began,
            save,
        })
    })
}
