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
use super::known::{Hashed, Known, KnownFiles, holder, known_files, misses_media, takes_media};
use super::sidecar::Sidecar;
use super::{ImportError, Importer, same};
use crate::archive::{Archive, ChannelId, ItemId, Published, SourceId, VersionId};
use crate::lock;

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
    // Export a non-null JS number. Keep the actual byte count as u64 for large media.
    #[cfg_attr(feature = "specta", specta(type = u32))]
    pub size: u64,
    pub verdict: Verdict,
    pub excluded: bool,
}

/// Whether a batch imports an entry. It imports `Ready` and `Attach` entries only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Verdict {
    Ready,
    /// The media goes to an item that exists, which stays in its channel. It becomes the first
    /// version of an item known only by its metadata. On an item that misses a file, it is put
    /// back as the version that it is, or becomes a new one when the record cannot tell.
    Attach {
        item: ItemId,
    },
    /// The YouTube ID belongs to an item that already has its media.
    Duplicate {
        item: ItemId,
    },
    /// An earlier entry of this plan has the same YouTube ID, the same size and SHA-256, or is the
    /// same missing file, and is imported instead.
    DuplicateInBatch {
        first: EntryId,
    },
    /// An item records a source file with the same size and SHA-256, whatever its name.
    AlreadyImported {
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
        let (root, known) = {
            let archive = lock(archive);
            let root = canonical(archive.root())?;
            (root, known_files(&archive))
        };
        let held = |path: &Path| holder(&lock(archive), path);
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
                scope.spawn(move || {
                    walk::collect(picked, &root, &held, &send_candidate, &send_result)
                });
            }
            for _ in 0..workers {
                let send_result = send_result.clone();
                let (candidates, known) = (&candidates, &known);
                scope.spawn(move || {
                    loop {
                        let Ok(candidate) = lock(candidates).recv() else {
                            break;
                        };
                        let inspected = self.inspect(candidate, known);
                        let message = Message::Inspected(Box::new(inspected));
                        if send_result.send(message).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(send_result);

            let mut add = |plan: &mut ImportPlan, mut inspected: Inspected| {
                // Hashed here, since a large file takes a while and the Archive stays free.
                decisions.hash_twins(&mut inspected);
                let (target, entry) = decisions.decide(inspected, &lock(archive), &known);
                plan.add(target.clone(), entry.clone());
                Found::Entry { target, entry }
            };
            // A file that no record proves to be a missing one waits for those that one does, in
            // whatever order the workers end.
            let mut unproven = Vec::new();
            for message in results {
                let report = match message {
                    Message::Inspected(inspected) => {
                        let inspected = (*inspected)?;
                        if inspected.stands_in(&lock(archive), &known) {
                            unproven.push(inspected);
                            continue;
                        }
                        add(&mut plan, inspected)
                    }
                    Message::Orphan(sidecar) => {
                        plan.orphans.push(sidecar.clone());
                        Found::Orphan { sidecar }
                    }
                };
                found(&report);
            }
            for inspected in unproven {
                found(&add(&mut plan, inspected));
            }
            Ok::<_, ImportError>(())
        })?;
        Ok(plan)
    }

    fn inspect(
        &self,
        mut candidate: Candidate,
        known: &KnownFiles,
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
        let mut same_size = known.get(&candidate.size).into_iter().flatten();
        let sha256 = if candidate.unsupported.is_none()
            && same_size.any(|known| known.hashed == Hashed::Source || known.is_missing())
        {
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

/// A media file found among the picked paths, before it is probed.
struct Candidate {
    media: PathBuf,
    /// Names of the folders that contain it, nearest first, up to the picked folder.
    folders: Vec<String>,
    sidecars: Vec<Sidecar>,
    size: u64,
    unsupported: Option<Unsupported>,
    /// The item whose folder holds it, when that item misses a file.
    holder: Option<ItemId>,
}

/// What reading a candidate found.
struct Inspected {
    candidate: Candidate,
    sources: Sources,
    /// Computed only when an earlier import, a missing version, or an earlier entry of the plan
    /// has the same size.
    sha256: Option<String>,
}

impl Inspected {
    /// The missing version that the file is.
    fn missing<'a>(&self, known: &'a KnownFiles) -> Option<&'a Known> {
        let sha256 = self.sha256.as_ref()?;
        (known.get(&self.candidate.size).into_iter().flatten())
            .find(|known| known.sha256 == *sha256 && known.is_missing())
    }

    /// The item that holds the file, or has its video.
    fn item(&self, archive: &Archive) -> Option<ItemId> {
        let video = || self.sources.merge(None).video;
        (self.candidate.holder)
            .or_else(|| (archive.catalog()).item_by_source(&SourceId::youtube(video()?)))
    }

    /// Whether the file goes to an item that misses one, though no record proves it is that one.
    fn stands_in(&self, archive: &Archive, known: &KnownFiles) -> bool {
        self.missing(known).is_none()
            && (self.item(archive))
                .and_then(|item| archive.catalog().items.get(&item))
                .is_some_and(|entry| misses_media(archive, entry))
    }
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
    /// The entry that puts each missing version back.
    refills: HashMap<VersionId, EntryId>,
    /// The imported entries by their size, which two copies of one file share.
    sizes: HashMap<u64, Vec<Twin>>,
}

/// An imported entry that a later one may be a copy of.
struct Twin {
    id: EntryId,
    media: PathBuf,
    /// Computed once a later entry has the same size.
    sha256: Option<String>,
}

impl Decisions {
    /// Hashes the file and the earlier entries of its size, so that [`Self::decide`] can tell a
    /// copy. A file that cannot be read keeps no hash and is told at import.
    fn hash_twins(&mut self, inspected: &mut Inspected) {
        let candidate = &inspected.candidate;
        let Some(twins) = self.sizes.get_mut(&candidate.size) else {
            return;
        };
        if candidate.unsupported.is_some() {
            return;
        }
        let hash = |path: &Path| same::sha256(path, None).ok().flatten();
        if inspected.sha256.is_none() {
            inspected.sha256 = hash(&candidate.media);
        }
        for twin in twins.iter_mut().filter(|twin| twin.sha256.is_none()) {
            twin.sha256 = hash(&twin.media);
        }
    }

    /// Picks the verdict and channel of one entry. The channel is that of the item the media
    /// joins, or else the one with the entry's YouTube channel ID.
    fn decide(
        &mut self,
        inspected: Inspected,
        archive: &Archive,
        known: &KnownFiles,
    ) -> (Target, PlanEntry) {
        let catalog = archive.catalog();
        let refill = inspected.missing(known);
        let existing = (refill.map(|known| known.item)).or_else(|| inspected.item(archive));
        let Inspected {
            candidate,
            sources,
            sha256,
        } = inspected;
        let id = EntryId(self.next);
        self.next += 1;
        let video = sources.merge(None).video;
        let imported = sha256.as_ref().and_then(|sha256| {
            (known.get(&candidate.size).into_iter().flatten())
                .find(|known| known.hashed == Hashed::Source && known.sha256 == *sha256)
                .map(|known| known.item)
        });
        let attach = existing
            .and_then(|item| catalog.items.get(&item))
            .filter(|entry| refill.is_some() || takes_media(archive, entry));
        let fields = sources.merge(attach.map(|entry| &entry.record));

        let mut verdict = match (candidate.unsupported, existing, attach) {
            (Some(reason), ..) => Verdict::Unsupported { reason },
            (None, Some(item), Some(_)) if refill.is_some() => Verdict::Attach { item },
            _ if let Some(item) = imported => Verdict::AlreadyImported { item },
            (None, Some(item), Some(_)) => Verdict::Attach { item },
            (None, Some(item), None) => Verdict::Duplicate { item },
            (None, None, _) => Verdict::Ready,
        };
        if verdict.imports() {
            let twin = (self.sizes.get(&candidate.size).into_iter().flatten())
                .find(|twin| sha256.is_some() && twin.sha256 == sha256)
                .map(|twin| twin.id);
            // A copy of an earlier entry is not the first of its video.
            let first = twin.or_else(|| {
                let first =
                    (video.as_ref()).map(|video| *self.first.entry(video.clone()).or_insert(id));
                // Two files of one video can both be missing.
                match refill {
                    Some(known) => Some(*self.refills.entry(known.version).or_insert(id)),
                    None => first,
                }
            });
            if let Some(first) = first.filter(|first| *first != id) {
                verdict = Verdict::DuplicateInBatch { first };
            } else {
                self.sizes.entry(candidate.size).or_default().push(Twin {
                    id,
                    media: candidate.media.clone(),
                    sha256,
                });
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
