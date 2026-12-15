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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Item;
    use crate::import::{PlanGroup, Unsupported, Verdict};
    use std::path::PathBuf;
    const CHANNEL_B: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";
    fn example_plan() -> ImportPlan {
        let entry = |id, verdict| PlanEntry {
            id: EntryId(id),
            media: PathBuf::from(format!("{id}.mp4")),
            sidecars: Vec::new(),
            title: id.to_string(),
            youtube_id: None,
            published: None,
            size: 1,
            excluded: false,
            verdict,
        };
        let channel = Channel::new("Existing", vec![]).id();
        let item = Item::new("catalog", None).id();
        let proposed = Target::New {
            name: "Proposed".into(),
            source: Some(SourceId::youtube(CHANNEL_B)),
        };
        ImportPlan {
            groups: vec![
                PlanGroup {
                    target: Target::Existing { channel },
                    entries: vec![entry(0, Verdict::Attach { item }), entry(1, Verdict::Ready)],
                },
                PlanGroup {
                    target: proposed,
                    entries: vec![entry(2, Verdict::Ready)],
                },
                PlanGroup {
                    target: Target::Unassigned,
                    entries: vec![entry(3, Verdict::Ready)],
                },
            ],
            orphans: Vec::new(),
        }
    }

    #[test]
    fn only_included_importable_entries_need_a_channel() {
        let mut plan = example_plan();
        let unassigned = &mut plan.groups.last_mut().unwrap().entries;
        let skipped = PlanEntry {
            id: EntryId(4),
            verdict: Verdict::Unsupported {
                reason: Unsupported::NoMedia,
            },
            ..unassigned[0].clone()
        };
        unassigned.push(skipped);
        assert_eq!(plan.unassigned_blocking_count(), 1);
        assert!(matches!(
            Batch::new(plan.clone()),
            Err(ImportError::UnassignedEntries(1))
        ));
        let omitted = [EntryId(0), EntryId(3)];
        let excluded = plan.clone().set_excluded(&omitted, true);
        assert_eq!(excluded.unassigned_blocking_count(), 0);
        let batch = Batch::new(excluded.clone()).unwrap();
        assert_eq!(batch.jobs().map(|(id, _)| id.0).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(excluded.set_excluded(&omitted, false), plan);
    }

    #[test]
    fn moving_entries_keeps_attach_entries_and_drops_empty_groups() {
        let plan = example_plan();
        let Target::Existing { channel } = plan.groups[0].target else {
            panic!("expected an existing channel");
        };
        let ids = |plan: &ImportPlan| -> Vec<(Target, Vec<u32>)> {
            plan.groups
                .iter()
                .map(|group| {
                    let ids = group.entries.iter().map(|entry| entry.id.0).collect();
                    (group.target.clone(), ids)
                })
                .collect()
        };
        let renamed = Target::New {
            name: "Renamed".into(),
            source: Some(SourceId::youtube(CHANNEL_B)),
        };
        let plan = plan.move_entries(&[EntryId(2)], renamed.clone());
        assert_eq!(
            ids(&plan),
            [
                (Target::Existing { channel }, vec![0, 1]),
                (renamed.clone(), vec![2]),
                (Target::Unassigned, vec![3]),
            ]
        );

        let plan = plan.move_entries(&[EntryId(0), EntryId(1), EntryId(3)], renamed.clone());
        assert_eq!(
            ids(&plan),
            [
                (Target::Existing { channel }, vec![0]),
                (renamed, vec![2, 1, 3])
            ]
        );

        let merged = plan.move_entries(
            &[EntryId(2), EntryId(1), EntryId(3)],
            Target::Existing { channel },
        );
        assert_eq!(
            ids(&merged),
            [(Target::Existing { channel }, vec![0, 2, 1, 3])]
        );
    }
}
