//! The `record` jobs of the queue, which the live supervisor runs instead of the save runner, and
//! the hand-off to the `promote` job that follows each capture.

use jiff::{SignedDuration, Timestamp};

use crate::archive::ItemId;
use crate::index::Workspace;
use crate::queue::{self, Failure, Job, Origin, Purpose, Result, State};

/// A recording job that never found its stream live ends this long after it was first watched,
/// or after its scheduled start.
pub const WAIT: SignedDuration = SignedDuration::from_hours(7 * 24);

/// Every waiting and running recording job, oldest first.
pub fn open(workspace: &Workspace) -> Result<Vec<Job>> {
    let mut jobs = workspace.jobs_in(&[State::Waiting, State::Running])?;
    jobs.retain(|job| job.purpose == Purpose::Record);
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
        if let Some(save) = workspace.job(item, Purpose::Media)?
            && matches!(save.state, State::Waiting | State::Blocked)
            && !matches!(save.origin, Origin::Batch(_))
        {
            workspace.delete_job(save.id)?;
        }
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

/// How a capture ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The capture ended with `detail` saying how. `failed` when it broke, or a part could not
    /// be finalized.
    Recorded { detail: String, failed: bool },
    /// The stream was never recorded: it ended before a probe found it live, or never aired.
    Missed { detail: String },
    /// The person cancelled the recording before anything was received.
    Cancelled,
}

/// Ends the item's recording job and, unless the person cancelled it, queues the promotion that
/// follows. Returns both jobs.
pub fn end(
    workspace: &mut Workspace,
    item: ItemId,
    ending: Ending,
    now: Timestamp,
) -> Result<(Option<Job>, Option<Job>)> {
    workspace.atomically(|workspace| {
        let Some(mut job) = workspace.job(item, Purpose::Record)? else {
            return Ok((None, None));
        };
        job.at = None;
        let (state, failure, detail) = match &ending {
            Ending::Recorded {
                detail,
                failed: false,
            } => (State::Done, None, detail.clone()),
            Ending::Recorded { detail, .. } => (State::Ended, Some(Failure::Other), detail.clone()),
            Ending::Missed { detail } => (State::Ended, Some(Failure::NotReady), detail.clone()),
            Ending::Cancelled => (State::Cancelled, None, "cancelled".to_owned()),
        };
        job.state = state;
        job.failure = failure;
        job.reason = None;
        job.detail = Some(detail);
        workspace.put_job(&mut job)?;
        let promote = match ending {
            Ending::Cancelled => None,
            _ => Some(queue::hand_off(workspace, item, job.origin, now)?),
        };
        Ok((Some(job), promote))
    })
}
