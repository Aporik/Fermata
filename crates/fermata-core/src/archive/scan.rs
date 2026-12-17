use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, DirEntry};
use std::io::{self, ErrorKind};
use std::path::Path;

use super::record::{Channel, ChannelId, Item, ItemId, Record, SourceId, VersionId, parse};
use super::trash::{self, TrashEntry};

/// Records whose identity and owner were unambiguous at the last scan, plus later writes.
#[derive(Debug, Default)]
pub struct Catalog {
    pub channels: BTreeMap<ChannelId, ChannelEntry>,
    pub items: BTreeMap<ItemId, ItemEntry>,
    /// Findings of the last scan. A later write does not remove them.
    pub problems: Vec<Problem>,
    /// Discarded versions and the other files in `trash/`, sorted by path.
    pub trash: Vec<TrashEntry>,
    /// Permanent IDs that exist on disk but are left out of the maps above.
    pub(super) unresolved_channels: BTreeSet<ChannelId>,
    pub(super) unresolved_items: BTreeSet<ItemId>,
    /// Files of `trash/` that the records of unresolved items name, which are left unlisted.
    pub(super) unresolved_trash: BTreeSet<String>,
    pub(super) channel_sources: HashMap<SourceId, ChannelId>,
    pub(super) item_sources: HashMap<SourceId, ItemId>,
}

impl Catalog {
    pub fn channel_by_source(&self, source: &SourceId) -> Option<ChannelId> {
        self.channel_sources.get(source).copied()
    }

    /// Includes an item whose ID or owner is unresolved, so callers do not save it again.
    pub fn item_by_source(&self, source: &SourceId) -> Option<ItemId> {
        self.item_sources.get(source).copied()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelEntry {
    /// Path relative to the Archive root, separated by `/`.
    pub folder: String,
    pub record: Channel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemEntry {
    pub owner: ChannelId,
    /// Path relative to the Archive root, separated by `/`.
    pub folder: String,
    pub record: Item,
    /// Versions that the record names but the item folder does not contain.
    pub missing: Vec<VersionId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    /// Every affected folder, relative to the Archive root.
    pub folders: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    /// The folder has no `channel.json` or `item.json`.
    MissingRecord,
    InvalidRecord(String),
    Unreadable(String),
    MissingMedia(VersionId),
    /// An attachment that the record lists but the item folder does not contain.
    MissingAttachment(String),
    /// A media file that the record does not name, such as after an interrupted save.
    UnlistedMedia(String),
    /// Neither folder is indexed until one of them is removed or restored.
    DuplicateChannel(ChannelId),
    DuplicateItem(ItemId),
    /// The records stay indexed under their own permanent IDs.
    DuplicateChannelSource(SourceId),
    DuplicateItemSource(SourceId),
}

impl Problem {
    fn new(kind: ProblemKind, folder: &str) -> Self {
        Self {
            kind,
            folders: vec![folder.to_owned()],
        }
    }
}

struct FoundItem {
    owner: Option<ChannelId>,
    folder: String,
    record: Item,
}

/// Reads records and file attributes. Media payloads are never opened.
pub(super) fn scan(root: &Path) -> io::Result<Catalog> {
    let mut problems = Vec::new();
    let mut channels: BTreeMap<_, Vec<ChannelEntry>> = BTreeMap::new();
    let mut items: BTreeMap<_, Vec<FoundItem>> = BTreeMap::new();

    for folder in folders(root, "channels", &mut problems)? {
        let channel = read_record::<Channel>(root, &folder, &mut problems);
        let owner = channel.as_ref().map(Channel::id);
        match folders(root, &format!("{folder}/items"), &mut problems) {
            Ok(item_folders) => {
                for folder in item_folders {
                    if let Some(record) = read_record::<Item>(root, &folder, &mut problems) {
                        items.entry(record.id()).or_default().push(FoundItem {
                            owner,
                            folder,
                            record,
                        });
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => problems.push(Problem::new(
                ProblemKind::Unreadable(error.to_string()),
                &folder,
            )),
        }
        if let Some(record) = channel {
            let entry = ChannelEntry { folder, record };
            channels.entry(entry.record.id()).or_default().push(entry);
        }
    }

    let mut catalog = Catalog {
        problems,
        ..Catalog::default()
    };
    catalog.add_channels(channels);
    catalog.add_items(root, items);
    catalog.trash = trash::list(root, &catalog).unwrap_or_else(|error| {
        let kind = ProblemKind::Unreadable(error.to_string());
        catalog.problems.push(Problem::new(kind, trash::TRASH));
        Vec::new()
    });
    Ok(catalog)
}

impl Catalog {
    /// The catalog that a Workspace indexed, without the findings of its scan.
    pub(super) fn indexed(
        channels: BTreeMap<ChannelId, ChannelEntry>,
        items: BTreeMap<ItemId, ItemEntry>,
    ) -> Self {
        let channel_sources = channels
            .iter()
            .flat_map(|(id, entry)| entry.record.sources().iter().map(|s| (s.clone(), *id)))
            .collect();
        let item_sources = items
            .iter()
            .filter_map(|(id, entry)| entry.record.source().map(|s| (s.clone(), *id)))
            .collect();
        Self {
            channels,
            items,
            channel_sources,
            item_sources,
            ..Self::default()
        }
    }

    fn add_channels(&mut self, found: BTreeMap<ChannelId, Vec<ChannelEntry>>) {
        let mut sources: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (id, mut entries) in found {
            for entry in &entries {
                for source in entry.record.sources() {
                    let claims = sources.entry(source.clone()).or_default();
                    claims.push((id, entry.folder.clone()));
                }
            }
            if entries.len() == 1 {
                self.channels.extend(entries.pop().map(|entry| (id, entry)));
            } else {
                self.unresolved_channels.insert(id);
                self.problems.push(Problem {
                    kind: ProblemKind::DuplicateChannel(id),
                    folders: entries.into_iter().map(|entry| entry.folder).collect(),
                });
            }
        }
        self.channel_sources = self.claim(sources, ProblemKind::DuplicateChannelSource);
    }

    fn add_items(&mut self, root: &Path, found: BTreeMap<ItemId, Vec<FoundItem>>) {
        let mut sources: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (id, entries) in found {
            for entry in &entries {
                if let Some(source) = entry.record.source() {
                    let claims = sources.entry(source.clone()).or_default();
                    claims.push((id, entry.folder.clone()));
                }
            }
            let resolved = entries.len() == 1
                && entries[0]
                    .owner
                    .is_some_and(|id| self.channels.contains_key(&id));
            if !resolved {
                self.unresolved_items.insert(id);
                for entry in &entries {
                    let files = entry.record.trash().iter().map(|t| t.version.file_name());
                    self.unresolved_trash.extend(files);
                }
            }
            match <[FoundItem; 1]>::try_from(entries) {
                Ok([entry]) => {
                    if let Some(owner) = entry.owner.filter(|_| resolved) {
                        self.add_item(root, owner, entry);
                    }
                }
                Err(entries) => {
                    self.problems.push(Problem {
                        kind: ProblemKind::DuplicateItem(id),
                        folders: entries.into_iter().map(|entry| entry.folder).collect(),
                    });
                }
            }
        }
        self.item_sources = self.claim(sources, ProblemKind::DuplicateItemSource);
    }

    fn add_item(&mut self, root: &Path, owner: ChannelId, found: FoundItem) {
        let files = file_names(&root.join(&found.folder)).unwrap_or_else(|error| {
            self.problems.push(Problem::new(
                ProblemKind::Unreadable(error.to_string()),
                &found.folder,
            ));
            BTreeSet::new()
        });
        let missing = missing_media(&files, &found.record);
        for version in &missing {
            self.problems.push(Problem::new(
                ProblemKind::MissingMedia(*version),
                &found.folder,
            ));
        }
        for attachment in found.record.attachments() {
            if !files.contains(&attachment.file) {
                let kind = ProblemKind::MissingAttachment(attachment.file.clone());
                self.problems.push(Problem::new(kind, &found.folder));
            }
        }
        let trashed = found.record.trash().iter().map(|t| &t.version);
        let listed: BTreeSet<_> = (found.record.versions().iter())
            .chain(trashed)
            .map(super::record::Version::file_name)
            .collect();
        let is_media = |name: &&String| name.ends_with(".mkv") || name.ends_with(".mka");
        for name in files.difference(&listed).filter(is_media) {
            let kind = ProblemKind::UnlistedMedia(name.clone());
            self.problems.push(Problem::new(kind, &found.folder));
        }
        self.items.insert(
            found.record.id(),
            ItemEntry {
                owner,
                folder: found.folder,
                record: found.record,
                missing,
            },
        );
    }

    /// Reports a source only when different permanent IDs claim it.
    fn claim<Id: Copy + Eq>(
        &mut self,
        sources: BTreeMap<SourceId, Vec<(Id, String)>>,
        duplicate: fn(SourceId) -> ProblemKind,
    ) -> HashMap<SourceId, Id> {
        sources
            .into_iter()
            .map(|(source, claims)| {
                let first = claims[0].0;
                if claims.iter().any(|(id, _)| *id != first) {
                    self.problems.push(Problem {
                        kind: duplicate(source.clone()),
                        folders: claims.into_iter().map(|(_, folder)| folder).collect(),
                    });
                }
                (source, first)
            })
            .collect()
    }
}

pub(super) fn file_names(folder: &Path) -> io::Result<BTreeSet<String>> {
    fs::read_dir(folder)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect()
}

pub(super) fn missing_media(files: &BTreeSet<String>, item: &Item) -> Vec<VersionId> {
    item.versions()
        .iter()
        .filter(|version| !files.contains(&version.file_name()))
        .map(|version| version.id)
        .collect()
}

fn read_record<R: Record>(root: &Path, folder: &str, problems: &mut Vec<Problem>) -> Option<R> {
    let kind = match fs::read(root.join(folder).join(R::FILE)) {
        Ok(bytes) => match parse(&bytes) {
            Ok(record) => return Some(record),
            Err(error) => ProblemKind::InvalidRecord(error.to_string()),
        },
        Err(error) if error.kind() == ErrorKind::NotFound => ProblemKind::MissingRecord,
        Err(error) => ProblemKind::Unreadable(error.to_string()),
    };
    problems.push(Problem::new(kind, folder));
    None
}

fn folders(root: &Path, parent: &str, problems: &mut Vec<Problem>) -> io::Result<Vec<String>> {
    let mut folders = Vec::new();
    for entry in fs::read_dir(root.join(parent))? {
        let entry = entry?;
        let folder = format!("{parent}/{}", entry.file_name().to_string_lossy());
        match is_folder(&entry) {
            Ok(false) => {}
            Ok(true) if entry.file_name().to_str().is_some() => folders.push(folder),
            Ok(true) => problems.push(Problem::new(
                ProblemKind::Unreadable("folder name is not valid Unicode".to_owned()),
                &folder,
            )),
            Err(error) => problems.push(Problem::new(
                ProblemKind::Unreadable(error.to_string()),
                &folder,
            )),
        }
    }
    folders.sort_unstable();
    Ok(folders)
}

fn is_folder(entry: &DirEntry) -> io::Result<bool> {
    let file_type = entry.file_type()?;
    if file_type.is_symlink() {
        Ok(fs::metadata(entry.path())?.is_dir())
    } else {
        Ok(file_type.is_dir())
    }
}
