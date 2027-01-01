//! Later asks for the automatic captions of a saved item, under the `Attachments` row of the
//! roadmap. Each ask is the item's attachments job, and the next one comes from the item's record,
//! so a missed or failed ask loses none.

use jiff::{SignedDuration, Timestamp};

use super::{Context, Failure, Job, Purpose, Result, State, cancel, follow, fresh};
use crate::archive::{AttachmentKind, Item, ItemId, order};
use crate::index::Workspace;
use crate::youtube::download::Quality;

/// When an item without automatic captions is asked for them, after its video ended.
const POINTS: [SignedDuration; 3] = [
    SignedDuration::from_hours(3),
    SignedDuration::from_hours(24),
    SignedDuration::from_hours(48),
];

/// Plans the next ask for the automatic captions of `after`'s item, to start in `context`, at the
/// first of [`POINTS`] still ahead. Call it after each save of an ordinary download or a VOD.
/// `None` when it plans nothing: no point is ahead, the item holds such captions or has no media,
/// or its attachments job is open, whose end plans the next ask.
pub fn ask_captions(
    workspace: &mut Workspace,
    after: &Job,
    context: Context,
    now: Timestamp,
) -> Result<Option<Job>> {
    let Some(item) = record(workspace, after)? else {
        return Ok(None);
    };
    let captioned = (item.attachments().iter())
        .any(|attachment| matches!(attachment.kind, AttachmentKind::AutomaticCaptions(_)));
    let open = (workspace.job(after.item, Purpose::Attachments)?)
        .is_some_and(|attachments| attachments.state.is_open());
    if captioned || open || item.versions().is_empty() {
        return Ok(None);
    }
    let Some(ended) = ended(workspace, &item)? else {
        return Ok(None);
    };
    let points = POINTS.map(|point| ended + point);
    let Some(at) = points.into_iter().find(|at| *at > now) else {
        return Ok(None);
    };
    let ask = fresh(
        after.item,
        Purpose::Attachments,
        Quality::Best,
        after.origin,
        at,
    );
    follow(workspace, Job { context, ..ask }).map(Some)
}

/// The ask for `item`'s automatic captions that waits for its time, and not a retry.
pub fn planned_ask(workspace: &Workspace, item: ItemId, now: Timestamp) -> Result<Option<Job>> {
    let job = workspace.job(item, Purpose::Attachments)?;
    Ok(job.filter(|job| job.is_planned(now)))
}

/// Plans the next ask once `job`, an attachments job, is over, or drops its retry when its item was
/// deleted during the attempt. A failure that says the account is no member, or that nothing can
/// fetch the video, ends the asks, and so does a cancel. An unavailable video's retries outlast
/// every point.
pub(super) fn plan_next_ask(workspace: &mut Workspace, job: &Job, now: Timestamp) -> Result<()> {
    if record(workspace, job)?.is_some_and(|item| item.versions().is_empty()) {
        cancel(workspace, job.item, job.purpose)?;
        return Ok(());
    }
    let retries_spent = job.state == State::Ended
        && matches!(job.failure, Some(Failure::Other | Failure::Outdated));
    if job.state == State::Done || retries_spent {
        ask_captions(workspace, job, job.context, now)?;
    }
    Ok(())
}

fn record(workspace: &Workspace, job: &Job) -> Result<Option<Item>> {
    let mut items = workspace.items_by_id(&[job.item])?;
    Ok(items.remove(&job.item).map(|entry| entry.record))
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
