//! Reads picked files and folders into an [`ImportPlan`]. Planning writes nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Sender};
use std::thread;

use serde::{Deserialize, Serialize};

use super::metadata::{self, Sources};
use super::sidecar::{self, Sidecar};
use super::{ImportError, Importer, lock, same};
use crate::archive::{Archive, AttachmentKind, Catalog, ChannelId, ItemId, Published, SourceId};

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
            let walker = {
                let send_result = send_result.clone();
                scope.spawn(move || collect(picked, &root, &send_candidate, &send_result))
            };
            for _ in 0..workers {
                let send_result = send_result.clone();
                let (candidates, imported) = (&candidates, &imported);
                scope.spawn(move || {
                    while let Ok(candidate) = lock(candidates).recv() {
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
                            decisions.decide(*inspected, archive.catalog(), &imported);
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
            walker.join().expect("the planning walker panicked")
        })?;
        Ok(plan)
    }

    fn inspect(&self, mut candidate: Candidate, imported: &Imported) -> Inspected {
        let probe = match candidate.unsupported {
            Some(_) => None,
            None => self
                .tool
                .probe(&candidate.media)
                .inspect_err(|_| candidate.unsupported = Some(Unsupported::NoMedia))
                .ok(),
        };
        let sources = read_sources(
            &candidate.media,
            &candidate.sidecars,
            probe.as_ref(),
            &candidate.folders,
        );
        let key = (file_name(&candidate.media), candidate.size);
        let sha256 = imported
            .contains_key(&key)
            .then(|| same::sha256(&candidate.media, None).ok().flatten())
            .flatten();
        Inspected {
            candidate,
            sources,
            sha256,
        }
    }
}

/// Reads every metadata source of one media file. A missing or damaged sidecar says nothing.
pub(super) fn read_sources(
    media: &Path,
    sidecars: &[Sidecar],
    probe: Option<&super::Probe>,
    folders: &[String],
) -> Sources {
    let read = |kind: AttachmentKind| {
        sidecars
            .iter()
            .find(|sidecar| sidecar.kind == kind)
            .and_then(|sidecar| fs::read(&sidecar.path).ok())
    };
    let stem = sidecar::media_stem(&file_name(media)).to_owned();
    Sources {
        info: read(AttachmentKind::Info)
            .map(|bytes| metadata::info_json(&bytes))
            .unwrap_or_default(),
        description: read(AttachmentKind::Description)
            .map(|bytes| metadata::description_file(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default(),
        tags: probe.map(metadata::tags).unwrap_or_default(),
        file_name: metadata::file_name(&stem, folders),
    }
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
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
    Inspected(Box<Inspected>),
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
            imported[&(file_name(&candidate.media), candidate.size)]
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
            title: fields.title.unwrap_or_else(|| file_name(&candidate.media)),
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

/// Which files of a folder were picked.
enum Picked {
    All { folders: Vec<String> },
    Files(BTreeSet<String>),
}

/// Lists each picked folder, and the folder of each picked file, and sends the media files and
/// orphans in it. Each media file is sent once, however it was picked.
fn collect(
    picked: &[PathBuf],
    archive: &Path,
    candidates: &Sender<Candidate>,
    results: &Sender<Message>,
) -> Result<(), ImportError> {
    let mut seen = HashSet::new();
    let mut files: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for path in picked {
        if canonical(path)?.is_dir() {
            let mut queue = vec![(path.clone(), Vec::new())];
            while let Some((folder, parents)) = queue.pop() {
                if canonical(&folder)? == archive {
                    continue;
                }
                let mut folders: Vec<String> = folder_name(&folder).into_iter().collect();
                folders.extend(parents);
                let subfolders = send_folder(
                    &folder,
                    &Picked::All {
                        folders: folders.clone(),
                    },
                    archive,
                    &mut seen,
                    candidates,
                    results,
                )?;
                queue.extend(
                    subfolders
                        .into_iter()
                        .rev()
                        .map(|sub| (sub, folders.clone())),
                );
            }
        } else {
            let folder = path.parent().unwrap_or(Path::new("")).to_owned();
            files.entry(folder).or_default().insert(file_name(path));
        }
    }
    for (folder, names) in files {
        send_folder(
            &folder,
            &Picked::Files(names),
            archive,
            &mut seen,
            candidates,
            results,
        )?;
    }
    Ok(())
}

/// Sends the media files of one folder with their sidecars, and returns its subfolders.
fn send_folder(
    folder: &Path,
    picked: &Picked,
    archive: &Path,
    seen: &mut HashSet<PathBuf>,
    candidates: &Sender<Candidate>,
    results: &Sender<Message>,
) -> Result<Vec<PathBuf>, ImportError> {
    let read_error = |error| ImportError::Source(folder.to_owned(), error);
    let mut names = BTreeSet::new();
    let mut subfolders = Vec::new();
    for entry in fs::read_dir(folder).map_err(read_error)? {
        let entry = entry.map_err(read_error)?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(read_error)?;
        if file_type.is_dir() {
            subfolders.push(path);
        } else if !file_type.is_symlink() || path.is_file() {
            names.insert(file_name(&path));
        }
    }
    subfolders.sort();

    let (wanted, folders) = match picked {
        Picked::All { folders } => (&names, folders.clone()),
        Picked::Files(files) => (files, folder_name(folder).into_iter().collect()),
    };
    let is_media = |name: &&String| sidecar::sidecar_stems(name).is_empty();
    let media: Vec<&String> = wanted.iter().filter(is_media).collect();
    let mut sidecars: HashMap<&str, Vec<Sidecar>> = HashMap::new();
    for name in &names {
        let stems = sidecar::sidecar_stems(name);
        let owner = stems.iter().find_map(|(stem, kind)| {
            let media = media
                .iter()
                .map(|media| sidecar::media_stem(media))
                .find(|media| media == stem)?;
            Some((media, kind))
        });
        let sidecar = |kind: &AttachmentKind| Sidecar {
            path: folder.join(name),
            kind: kind.clone(),
        };
        match (owner, stems.first()) {
            (Some((media, kind)), _) => sidecars.entry(media).or_default().push(sidecar(kind)),
            (None, Some((_, kind))) if wanted.contains(name) => {
                let _ = results.send(Message::Orphan(sidecar(kind)));
            }
            (None, _) => {}
        }
    }

    for name in media {
        let path = folder.join(name);
        let Ok(canonical) = canonical(&path) else {
            continue;
        };
        if !seen.insert(canonical.clone()) {
            continue;
        }
        let unsupported = if sidecar::is_incomplete(name) {
            Some(Unsupported::Incomplete)
        } else if canonical.starts_with(archive) {
            Some(Unsupported::InsideArchive)
        } else if fs::File::open(&path).is_err() {
            Some(Unsupported::Unreadable)
        } else {
            None
        };
        let candidate = Candidate {
            size: fs::metadata(&path).map_or(0, |metadata| metadata.len()),
            sidecars: sidecars
                .get(sidecar::media_stem(name))
                .cloned()
                .unwrap_or_default(),
            media: path,
            folders: folders.clone(),
            unsupported,
        };
        if candidates.send(candidate).is_err() {
            break;
        }
    }
    Ok(subfolders)
}

fn folder_name(folder: &Path) -> Option<String> {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

fn canonical(path: &Path) -> Result<PathBuf, ImportError> {
    fs::canonicalize(path).map_err(|error| ImportError::Source(path.to_owned(), error))
}
