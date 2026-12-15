//! Runs the entries of a plan one at a time.

use std::sync::Mutex;

use super::{
    Cancel, EntryId, ImportError, ImportPlan, Importer, PlanEntry, Request, Status, Target, lock,
};
use crate::archive::{Archive, Channel, ChannelId, SourceId};
use crate::index::Workspace;

/// The entries of a plan that import, in plan order.
pub struct Batch {
    cancel: Cancel,
    groups: Vec<Group>,
}

struct Group {
    owner: Owner,
    jobs: Vec<Job>,
}

enum Owner {
    Existing(ChannelId),
    /// Created when its first job starts. The same record is saved on every attempt.
    New(Channel),
}

struct Job {
    cancel: Cancel,
    entry: PlanEntry,
}

impl Job {
    fn request(&self, channel: ChannelId) -> Request {
        Request {
            channel,
            source: self.entry.media.clone(),
            sidecars: self.entry.sidecars.clone(),
            title: Some(self.entry.title.clone()),
            youtube_id: self.entry.youtube_id.clone(),
        }
    }
}

impl Batch {
    /// Requires a channel for every included `Ready` or `Attach` entry.
    pub fn new(plan: ImportPlan) -> Result<Self, ImportError> {
        let count = plan.unassigned_blocking_count();
        if count != 0 {
            return Err(ImportError::UnassignedEntries(count));
        }
        let cancel = Cancel::default();
        let groups = plan
            .groups
            .into_iter()
            .filter_map(|group| {
                let owner = match group.target {
                    Target::Existing { channel } => Owner::Existing(channel),
                    Target::New { name, source } => {
                        Owner::New(Channel::new(name, source.into_iter().collect()))
                    }
                    Target::Unassigned => return None,
                };
                let jobs = group
                    .entries
                    .into_iter()
                    .filter(|entry| !entry.excluded && entry.verdict.imports())
                    .map(|entry| Job {
                        cancel: cancel.child(),
                        entry,
                    })
                    .collect();
                Some(Group { owner, jobs })
            })
            .collect();
        Ok(Self { cancel, groups })
    }

    /// Cancels the running job and every queued one.
    pub fn cancel(&self) -> &Cancel {
        &self.cancel
    }

    /// Each queued entry and the token that cancels only it.
    pub fn jobs(&self) -> impl Iterator<Item = (EntryId, &Cancel)> {
        self.groups
            .iter()
            .flat_map(|group| &group.jobs)
            .map(|job| (job.entry.id, &job.cancel))
    }
}

impl Importer {
    /// Reports `Queued` for every entry, then runs them one at a time. Every entry ends in
    /// `Done`, `Cancelled`, or `Failed`.
    pub fn run_batch(
        &self,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        batch: &Batch,
        mut report: impl FnMut(EntryId, &Status),
    ) {
        for (id, _) in batch.jobs() {
            report(id, &Status::Queued);
        }
        for group in &batch.groups {
            for job in &group.jobs {
                let id = job.entry.id;
                if job.cancel.is_cancelled() {
                    report(id, &Status::Cancelled);
                    continue;
                }
                match owner(archive, workspace, &group.owner) {
                    Ok(channel) => {
                        let request = job.request(channel);
                        self.run(archive, workspace, &request, &job.cancel, |status| {
                            report(id, status);
                        });
                    }
                    Err(error) => report(id, &Status::Failed(error)),
                }
            }
        }
    }
}

/// The channel that receives a group. A proposed channel is saved when its first job starts,
/// unless a channel with its YouTube source exists by then, which receives the items instead.
fn owner(
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    owner: &Owner,
) -> Result<ChannelId, ImportError> {
    let channel = match owner {
        Owner::Existing(channel) => return Ok(*channel),
        Owner::New(channel) => channel,
    };
    let mut archive = lock(archive);
    let catalog = archive.catalog();
    let existing = channel
        .sources()
        .iter()
        .find_map(|source: &SourceId| catalog.channel_by_source(source));
    if let Some(existing) = existing {
        return Ok(existing);
    }
    if catalog.channels.contains_key(&channel.id()) {
        return Ok(channel.id());
    }
    archive
        .create_channel(channel, &mut lock(workspace))
        .map(|_| channel.id())
        .map_err(ImportError::Archive)
}
