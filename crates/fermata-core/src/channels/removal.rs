//! Removing a channel, which ends what Fermata collects of it by itself and keeps what it has.

use std::collections::HashSet;

use super::{ChannelError, channel};
use crate::archive::{Archive, ChannelId, ItemId};
use crate::index::Workspace;
use crate::queue::{self, Job, Origin, Purpose, State};

/// The jobs whose end a removed channel leaves to its caller.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Removed {
    /// Saves, cancelled and to report.
    pub cancelled: Vec<Job>,
    /// Items whose recording waits for a stream, for the recorder to end.
    pub recordings: Vec<ItemId>,
}

/// Unsubscribes `id`, deletes its rules and batches, and cancels the media saves and recordings
/// that they queued and that have not started. The channel, its items, and every file stay, and so
/// do saves by hand and the chat of what is saved.
pub fn remove_channel(
    archive: &Archive,
    workspace: &mut Workspace,
    id: ChannelId,
) -> Result<Removed, ChannelError> {
    let sources = channel(archive, id)?.sources().to_vec();
    let items = &archive.catalog().items;
    workspace.atomically(|workspace| {
        let batches: HashSet<_> = (workspace.batches(id)?.iter())
            .map(|batch| batch.id)
            .collect();
        // Only a rule that follows a playlist saves items of other channels.
        let own: HashSet<_> = (workspace.rules(id)?.iter()).map(|rule| rule.id).collect();
        let (following, others): (HashSet<_>, HashSet<_>) = (workspace.playlist_rules()?.iter())
            .map(|rule| rule.id)
            .partition(|rule| own.contains(rule));
        let queued = |job: &Job| match job.origin {
            Origin::Rule(rule) if items.get(&job.item).is_some_and(|item| item.owner == id) => {
                !others.contains(&rule)
            }
            Origin::Rule(rule) => following.contains(&rule),
            Origin::Batch(batch) => batches.contains(&batch),
            Origin::User | Origin::Promotion => false,
        };
        let mut removed = Removed::default();
        for job in workspace.jobs_in(&[State::Waiting, State::Blocked])? {
            match job.purpose {
                Purpose::Record if queued(&job) => removed.recordings.push(job.item),
                Purpose::Media if queued(&job) => {
                    (removed.cancelled).extend(queue::cancel(workspace, job.item, job.purpose)?);
                }
                _ => {}
            }
        }
        workspace.unfollow(id, &sources)?;
        Ok(removed)
    })
}
