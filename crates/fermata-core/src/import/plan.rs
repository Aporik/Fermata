//! Reads picked files and folders into an [`ImportPlan`]. Planning writes nothing.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread;

use serde::{Deserialize, Serialize};

use super::metadata::{Sources, base_name, read_sources};
mod walk;
use super::sidecar::Sidecar;
use super::{ImportError, Importer, lock, same};
use crate::archive::{Archive, Catalog, ChannelId, ItemId, Published, SourceId};

/// What an import would do with each picked file, grouped by the channel that receives it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct ImportPlan {
    /// The unassigned group, if any, comes last.
    pub groups: Vec<PlanGroup>,
    /// Sidecar files whose stem matches no picked media file.
    pub orphans: Vec<Sidecar>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PlanGroup {
    pub target: Target,
    pub entries: Vec<PlanEntry>,
}

/// The channel that receives a group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    Existing {
        #[cfg_attr(feature = "specta", specta(type = String))]
        channel: ChannelId,
    },
    /// Creating it starts no subscription, even with a YouTube source.
    New {
        name: String,
        source: Option<SourceId>,
    },
    Unassigned,
}

/// Names an entry within one plan. Moving the entry keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(transparent)]
pub struct EntryId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub id: EntryId,
    pub media: PathBuf,
    pub sidecars: Vec<Sidecar>,
    pub title: String,
    pub youtube_id: Option<String>,
    pub published: Option<Published>,
    #[cfg_attr(feature = "specta", specta(type = f64))]
    pub size: u64,
    pub verdict: Verdict,
    #[serde(default)]
    pub excluded: bool,
}

/// Whether a batch imports an entry. It imports `Ready` and `Attach` entries only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Verdict {
    Ready,
    /// The YouTube ID belongs to an item known only by its metadata. The media becomes its
    /// first version, and the item stays in its channel.
    Attach {
        #[cfg_attr(feature = "specta", specta(type = String))]
        item: ItemId,
    },
    /// The YouTube ID belongs to an item that already has media.
    Duplicate {
        #[cfg_attr(feature = "specta", specta(type = String))]
        item: ItemId,
    },
    /// An earlier entry of this plan has the same YouTube ID and is imported instead.
    DuplicateInBatch {
        first: EntryId,
    },
    /// An item records a source file with the same name, size, and SHA-256.
    AlreadyImported {
        #[cfg_attr(feature = "specta", specta(type = String))]
        item: ItemId,
    },
    Unsupported {
        reason: Unsupported,
    },
}

impl Verdict {
    pub fn imports(&self) -> bool {
        matches!(self, Self::Ready | Self::Attach { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Unsupported {
    /// ffprobe found no audio or video.
    NoMedia,
    /// A download that yt-dlp has not finished, such as a `.part` file.
    Incomplete,
    InsideArchive,
    Unreadable,
}

/// What planning found, reported as soon as it is known.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Found {
    Entry { target: Target, entry: PlanEntry },
    Orphan { sidecar: Sidecar },
}

impl ImportPlan {
    #[must_use]
    pub fn set_excluded(mut self, ids: &[EntryId], excluded: bool) -> Self {
        let ids: HashSet<_> = ids.iter().copied().collect();
        for entry in self.groups.iter_mut().flat_map(|group| &mut group.entries) {
            if ids.contains(&entry.id) {
                entry.excluded = excluded;
            }
        }
        self
    }

    pub fn unassigned_blocking_count(&self) -> usize {
        self.groups
            .iter()
            .filter(|group| group.target == Target::Unassigned)
            .flat_map(|group| &group.entries)
            .filter(|entry| !entry.excluded && entry.verdict.imports())
            .count()
    }

    /// Moves entries into the group with `target`, which is created after the other assigned
    /// groups when no group has it. `Attach` entries stay with their item's channel. Empty groups
    /// disappear.
    ///
    /// Renaming a proposed channel moves its entries to a target with the new name. Merging a
    /// group into a channel moves its entries to that channel.
    #[must_use]
    pub fn move_entries(mut self, ids: &[EntryId], target: Target) -> Self {
        let ids: HashSet<_> = ids.iter().copied().collect();
        let mut moved = Vec::new();
        for group in &mut self.groups {
            let (go, stay) = group.entries.drain(..).partition(|entry: &PlanEntry| {
                ids.contains(&entry.id) && !matches!(entry.verdict, Verdict::Attach { .. })
            });
            group.entries = stay;
            moved.extend::<Vec<_>>(go);
        }
        for entry in moved {
            self.add(target.clone(), entry);
        }
        self.groups.retain(|group| !group.entries.is_empty());
        self
    }

    fn add(&mut self, target: Target, entry: PlanEntry) {
        if let Some(group) = self.groups.iter_mut().find(|group| group.target == target) {
            group.entries.push(entry);
            return;
        }
        let assigned = self
            .groups
            .iter()
            .take_while(|group| group.target != Target::Unassigned)
            .count();
        let entries = vec![entry];
        self.groups.insert(assigned, PlanGroup { target, entries });
    }

    pub fn entries(&self) -> impl Iterator<Item = &PlanEntry> {
        self.groups.iter().flat_map(|group| &group.entries)
    }
}

impl Importer {
    /// Reads the picked files and folders, and every folder inside them, and reports each entry
    /// and orphan as it is found. Writes nothing.
    ///
    /// A picked media file brings the sidecars beside it. A picked folder brings every file in it.
    pub fn plan(
        &self,
        archive: &Mutex<Archive>,
        picked: &[PathBuf],
        mut found: impl FnMut(&Found),
    ) -> Result<ImportPlan, ImportError> {
        let (root, imported) = {
            let archive = lock(archive);
            let root = canonical(archive.root())?;
            (root, imported_files(archive.catalog()))
        };
        let workers = thread::available_parallelism()
            .map_or(1, NonZero::get)
            .min(8);
        let mut plan = ImportPlan::default();
        let mut decisions = Decisions::default();
        let (send_candidate, candidates) = mpsc::channel();
        let (send_result, results) = mpsc::channel();
        let candidates = Mutex::new(candidates);

        thread::scope(|scope| {
            {
                let send_result = send_result.clone();
                scope.spawn(move || walk::collect(picked, &root, &send_candidate, &send_result));
            }
            for _ in 0..workers {
                let send_result = send_result.clone();
                let (candidates, imported) = (&candidates, &imported);
                scope.spawn(move || {
                    loop {
                        let Ok(candidate) = lock(candidates).recv() else {
                            break;
                        };
                        let inspected = self.inspect(candidate, imported);
                        let message = Message::Inspected(Box::new(inspected));
                        if send_result.send(message).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(send_result);

            for message in results {
                let report = match message {
                    Message::Inspected(inspected) => {
                        let archive = lock(archive);
                        let (target, entry) =
                            decisions.decide((*inspected)?, archive.catalog(), &imported);
                        plan.add(target.clone(), entry.clone());
                        Found::Entry { target, entry }
                    }
                    Message::Orphan(sidecar) => {
                        plan.orphans.push(sidecar.clone());
                        Found::Orphan { sidecar }
                    }
                };
                found(&report);
            }
            Ok::<_, ImportError>(())
        })?;
        Ok(plan)
    }

    fn inspect(
        &self,
        mut candidate: Candidate,
        imported: &Imported,
    ) -> Result<Inspected, ImportError> {
        let probe = match candidate.unsupported {
            Some(_) => None,
            None => match self.tool.probe(&candidate.media) {
                Ok(probe) => Some(probe),
                Err(ImportError::Unsupported(_)) => {
                    candidate.unsupported = Some(Unsupported::NoMedia);
                    None
                }
                Err(error) => return Err(error),
            },
        };
        let sources = read_sources(
            &candidate.media,
            &candidate.sidecars,
            probe.as_ref(),
            &candidate.folders,
        );
        let key = (base_name(&candidate.media), candidate.size);
        let sha256 = if candidate.unsupported.is_none() && imported.contains_key(&key) {
            same::sha256(&candidate.media, None).unwrap_or_else(|_| {
                candidate.unsupported = Some(Unsupported::Unreadable);
                None
            })
        } else {
            None
        };
        Ok(Inspected {
            candidate,
            sources,
            sha256,
        })
    }
}

/// Earlier imports by file name and size, with the item and SHA-256 of each.
type Imported = HashMap<(String, u64), Vec<(ItemId, String)>>;

fn imported_files(catalog: &Catalog) -> Imported {
    let mut imported = Imported::new();
    for entry in catalog.items.values() {
        for file in &entry.record.imports {
            imported
                .entry((file.name.clone(), file.size))
                .or_default()
                .push((entry.record.id(), file.sha256.clone()));
        }
    }
    imported
}

/// A media file found among the picked paths, before it is probed.
struct Candidate {
    media: PathBuf,
    /// Names of the folders that contain it, nearest first, up to the picked folder.
    folders: Vec<String>,
    sidecars: Vec<Sidecar>,
    size: u64,
    unsupported: Option<Unsupported>,
}

/// What reading a candidate found.
struct Inspected {
    candidate: Candidate,
    sources: Sources,
    /// Computed only when an earlier import recorded the same name and size.
    sha256: Option<String>,
}

enum Message {
    Inspected(Box<Result<Inspected, ImportError>>),
    Orphan(Sidecar),
}

/// Decisions that depend on entries found earlier in the same plan.
#[derive(Default)]
struct Decisions {
    next: u32,
    /// The first name seen for each proposed channel, so its entries share one target.
    names: HashMap<SourceId, String>,
    /// The first imported entry for each YouTube ID.
    first: HashMap<String, EntryId>,
}

impl Decisions {
    /// Picks the verdict and channel of one entry. The channel is that of the item the media
    /// joins, or else the one with the entry's YouTube channel ID.
    fn decide(
        &mut self,
        inspected: Inspected,
        catalog: &Catalog,
        imported: &Imported,
    ) -> (Target, PlanEntry) {
        let Inspected {
            candidate,
            sources,
            sha256,
        } = inspected;
        let id = EntryId(self.next);
        self.next += 1;
        let video = sources.merge(None).video;
        let existing = video
            .as_ref()
            .and_then(|video| catalog.item_by_source(&SourceId::youtube(video.clone())));
        let attach = existing
            .and_then(|item| catalog.items.get(&item))
            .filter(|entry| entry.record.versions().is_empty());
        let fields = sources.merge(attach.map(|entry| &entry.record));
        let previous = sha256.and_then(|sha256| {
            imported[&(base_name(&candidate.media), candidate.size)]
                .iter()
                .find(|(_, hash)| *hash == sha256)
                .map(|(item, _)| *item)
        });

        let mut verdict = match (candidate.unsupported, previous, existing, attach) {
            (Some(reason), ..) => Verdict::Unsupported { reason },
            (None, Some(item), ..) => Verdict::AlreadyImported { item },
            (None, None, Some(item), Some(_)) => Verdict::Attach { item },
            (None, None, Some(item), None) => Verdict::Duplicate { item },
            (None, None, None, _) => Verdict::Ready,
        };
        if verdict.imports()
            && let Some(video) = &video
        {
            let first = *self.first.entry(video.clone()).or_insert(id);
            if first != id {
                verdict = Verdict::DuplicateInBatch { first };
            }
        }

        let target = match (attach, fields.channel) {
            (Some(entry), _) => Target::Existing {
                channel: entry.owner,
            },
            (None, Some(channel)) => {
                let source = SourceId::youtube(channel);
                match catalog.channel_by_source(&source) {
                    Some(channel) => Target::Existing { channel },
                    None => Target::New {
                        name: self
                            .names
                            .entry(source.clone())
                            .or_insert_with(|| fields.channel_name.unwrap_or(source.id.clone()))
                            .clone(),
                        source: Some(source),
                    },
                }
            }
            (None, None) => Target::Unassigned,
        };
        let entry = PlanEntry {
            id,
            title: fields.title.unwrap_or_else(|| base_name(&candidate.media)),
            youtube_id: video,
            published: fields.published,
            size: candidate.size,
            verdict,
            excluded: false,
            media: candidate.media,
            sidecars: candidate.sidecars,
        };
        (target, entry)
    }
}

fn canonical(path: &Path) -> Result<PathBuf, ImportError> {
    fs::canonicalize(path).map_err(|error| ImportError::Source(path.to_owned(), error))
}
