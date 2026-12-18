use super::{Playlist, PlaylistEntry, PlaylistId, Post, PostEntry, PostId};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, DirEntry};
use std::io::{self, ErrorKind};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::record::{
    Channel, ChannelId, CollectionId, FolderRecord, Item, ItemId, SourceId, VersionId, parse,
};
use super::trash::{self, TrashEntry};
use super::user::{self, Collection, UserWork};

/// Records whose identity and owner were unambiguous at the last scan, plus later writes.
#[derive(Debug, Default)]
pub struct Catalog {
    pub channels: BTreeMap<ChannelId, ChannelEntry>,
    pub posts: BTreeMap<PostId, PostEntry>,
    pub playlists: BTreeMap<PlaylistId, PlaylistEntry>,
    pub(super) post_sources: HashMap<SourceId, PostId>,
    pub(super) playlist_sources: HashMap<SourceId, PlaylistId>,
    pub(super) unresolved_posts: BTreeSet<PostId>,
    pub(super) unresolved_playlists: BTreeSet<PlaylistId>,
    pub items: BTreeMap<ItemId, ItemEntry>,
    /// The `user.json` of each item in [`Self::items`] that has one.
    pub user_work: BTreeMap<ItemId, UserWork>,
    pub collections: BTreeMap<CollectionId, Collection>,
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
    pub fn post_by_source(&self, source: &SourceId) -> Option<PostId> {
        self.post_sources.get(source).copied()
    }
    pub fn playlist_by_source(&self, source: &SourceId) -> Option<PlaylistId> {
        self.playlist_sources.get(source).copied()
    }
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
    /// Every affected folder, relative to the Archive root. The file itself when the folder's
    /// other records are fine, as with `user.json` or a collection.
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
    DuplicatePost(PostId),
    DuplicatePlaylist(PlaylistId),
    DuplicatePostSource(SourceId),
    DuplicatePlaylistSource(SourceId),
    /// The records stay indexed under their own permanent IDs.
    DuplicateChannelSource(SourceId),
    DuplicateItemSource(SourceId),
}

impl Problem {
    pub(super) fn new(kind: ProblemKind, folder: &str) -> Self {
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
    /// The item folder's file names, listed alongside the record.
    files: io::Result<BTreeSet<String>>,
    user: Result<Option<UserWork>, ProblemKind>,
}

/// What [`read_items`] reads from an item folder whose record is usable.
struct ItemFolder {
    record: Item,
    files: io::Result<BTreeSet<String>>,
    /// `None` without a `user.json`.
    user: Result<Option<UserWork>, ProblemKind>,
}

/// The most threads that read item folders. More gains little on one disk.
const MAX_READERS: usize = 8;

/// One finding of the walk over channel folders, replayed in walk order.
enum Step {
    Problem(Problem),
    Channel(ChannelEntry),
    /// An item folder, read by [`read_items`].
    Item(Option<ChannelId>, String),
}

/// An item folder, or why its record is unusable.
type ReadItem = Result<ItemFolder, ProblemKind>;

/// Reads records and file attributes. Media payloads are never opened.
pub(super) fn scan(root: &Path) -> io::Result<Catalog> {
    let readers = thread::available_parallelism().map_or(1, |n| n.get().min(MAX_READERS));
    scan_with(root, readers)
}

/// Lists channel folders in order, then reads item folders on `readers` threads. Findings keep
/// the order of a walk that reads each item as it lists it.
pub(super) fn scan_with(root: &Path, readers: usize) -> io::Result<Catalog> {
    let mut problems = Vec::new();
    let mut steps = Vec::new();
    let mut posts = BTreeMap::new();
    for folder in folders(root, "channels", &mut problems)? {
        let mut found = Vec::new();
        let channel = read_record::<Channel>(root, &folder, &mut found);
        let owner = channel.as_ref().map(Channel::id);
        for path in optional_folders(root, &format!("{folder}/posts"), &mut found) {
            if let Some(record) = read_record::<Post>(root, &path, &mut found) {
                posts
                    .entry(record.id())
                    .or_insert_with(Vec::new)
                    .push((owner, path, record));
            }
        }
        let items = match folders(root, &format!("{folder}/items"), &mut found) {
            Ok(items) => items,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                let kind = ProblemKind::Unreadable(error.to_string());
                found.push(Problem::new(kind, &folder));
                Vec::new()
            }
        };
        steps.extend(found.into_iter().map(Step::Problem));
        steps.extend(items.into_iter().map(|item| Step::Item(owner, item)));
        if let Some(record) = channel {
            steps.push(Step::Channel(ChannelEntry { folder, record }));
        }
    }

    let item_folders: Vec<&str> = (steps.iter())
        .filter_map(|step| match step {
            Step::Item(_, folder) => Some(folder.as_str()),
            _ => None,
        })
        .collect();
    let mut read = read_items(root, &item_folders, readers).into_iter();
    let mut channels: BTreeMap<_, Vec<ChannelEntry>> = BTreeMap::new();
    let mut items: BTreeMap<_, Vec<FoundItem>> = BTreeMap::new();
    for step in steps {
        match step {
            Step::Problem(problem) => problems.push(problem),
            Step::Channel(entry) => channels.entry(entry.record.id()).or_default().push(entry),
            Step::Item(owner, folder) => match read.next().expect("one result per item folder") {
                Ok(ItemFolder {
                    record,
                    files,
                    user,
                }) => items.entry(record.id()).or_default().push(FoundItem {
                    owner,
                    folder,
                    record,
                    files,
                    user,
                }),
                Err(kind) => problems.push(Problem::new(kind, &folder)),
            },
        }
    }

    let mut catalog = Catalog {
        problems,
        ..Catalog::default()
    };
    catalog.add_channels(channels);
    catalog.add_items(items);
    let mut sources = BTreeMap::new();
    for (id, group) in posts {
        for (_, folder, record) in &group {
            sources
                .entry(record.source().clone())
                .or_insert_with(Vec::new)
                .push((id, folder.clone()));
        }
        if group.len() != 1 {
            catalog.problems.push(Problem {
                kind: ProblemKind::DuplicatePost(id),
                folders: group.into_iter().map(|(_, f, _)| f).collect(),
            });
            catalog.unresolved_posts.insert(id);
            continue;
        }
        for (owner, folder, record) in group {
            if let Some(owner) = owner.filter(|id| catalog.channels.contains_key(id)) {
                let entry = PostEntry::scan(root, owner, folder, record, &mut catalog.problems);
                catalog.posts.insert(id, entry);
            } else {
                catalog.unresolved_posts.insert(id);
            }
        }
    }
    catalog.post_sources = catalog.claim(sources, ProblemKind::DuplicatePostSource);
    let mut playlists = BTreeMap::new();
    let mut sources = BTreeMap::new();
    for folder in optional_folders(root, "playlists", &mut catalog.problems) {
        if let Some(record) = read_record::<Playlist>(root, &folder, &mut catalog.problems) {
            let id = record.id();
            sources
                .entry(record.source().clone())
                .or_insert_with(Vec::new)
                .push((id, folder.clone()));
            playlists
                .entry(id)
                .or_insert_with(Vec::new)
                .push(PlaylistEntry { folder, record });
        }
    }
    for (id, mut group) in playlists {
        if group.len() == 1 {
            catalog.playlists.insert(id, group.remove(0));
        } else {
            catalog.unresolved_playlists.insert(id);
            catalog.problems.push(Problem {
                kind: ProblemKind::DuplicatePlaylist(id),
                folders: group.into_iter().map(|e| e.folder).collect(),
            });
        }
    }
    catalog.playlist_sources = catalog.claim(sources, ProblemKind::DuplicatePlaylistSource);
    catalog.collections =
        user::scan_collections(root, &mut catalog.problems).unwrap_or_else(|error| {
            let kind = ProblemKind::Unreadable(error.to_string());
            catalog.problems.push(Problem::new(kind, user::COLLECTIONS));
            BTreeMap::new()
        });
    catalog.trash = trash::list(root, &catalog).unwrap_or_else(|error| {
        let kind = ProblemKind::Unreadable(error.to_string());
        catalog.problems.push(Problem::new(kind, trash::TRASH));
        Vec::new()
    });
    Ok(catalog)
}

/// Reads each folder's record and file names, handing folders out one at a time so a large
/// channel spreads across threads. Returns results in the order of `folders`.
fn read_items(root: &Path, folders: &[&str], readers: usize) -> Vec<ReadItem> {
    let read = |folder: &str| -> ReadItem {
        let record = read_record_kind::<Item>(root, folder)?;
        let files = file_names(&root.join(folder));
        let user = match &files {
            Ok(names) if names.contains(UserWork::FILE) => {
                read_record_kind::<UserWork>(root, folder).and_then(|work| {
                    if work.item() == record.id() {
                        Ok(Some(work))
                    } else {
                        let error = format!("it belongs to item {}", work.item());
                        Err(ProblemKind::InvalidRecord(error))
                    }
                })
            }
            _ => Ok(None),
        };
        Ok(ItemFolder {
            record,
            files,
            user,
        })
    };
    let readers = readers.clamp(1, folders.len().max(1));
    if readers == 1 {
        return folders.iter().map(|folder| read(folder)).collect();
    }
    let next = AtomicUsize::new(0);
    let mut read_items: Vec<(usize, ReadItem)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..readers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(folder) = folders.get(index) else {
                            return done;
                        };
                        done.push((index, read(folder)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    read_items.sort_unstable_by_key(|(index, _)| *index);
    read_items.into_iter().map(|(_, item)| item).collect()
}

impl Catalog {
    /// The catalog that a Workspace indexed, without the findings of its scan.
    pub(super) fn indexed(
        channels: BTreeMap<ChannelId, ChannelEntry>,
        items: BTreeMap<ItemId, ItemEntry>,
        posts: BTreeMap<PostId, PostEntry>,
        playlists: BTreeMap<PlaylistId, PlaylistEntry>,
        user_work: BTreeMap<ItemId, UserWork>,
        collections: BTreeMap<CollectionId, Collection>,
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
            user_work,
            collections,
            post_sources: posts
                .iter()
                .map(|(id, e)| (e.record.source().clone(), *id))
                .collect(),
            playlist_sources: playlists
                .iter()
                .map(|(id, e)| (e.record.source().clone(), *id))
                .collect(),
            posts,
            playlists,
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

    fn add_items(&mut self, found: BTreeMap<ItemId, Vec<FoundItem>>) {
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
                        self.add_item(owner, entry);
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

    fn add_item(&mut self, owner: ChannelId, found: FoundItem) {
        let files = found.files.unwrap_or_else(|error| {
            self.problems.push(Problem::new(
                ProblemKind::Unreadable(error.to_string()),
                &found.folder,
            ));
            BTreeSet::new()
        });
        match found.user {
            Ok(Some(work)) => {
                self.user_work.insert(found.record.id(), work);
            }
            Ok(None) => {}
            Err(kind) => {
                let file = format!("{}/{}", found.folder, UserWork::FILE);
                self.problems.push(Problem::new(kind, &file));
            }
        }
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

fn read_record<R: FolderRecord>(
    root: &Path,
    folder: &str,
    problems: &mut Vec<Problem>,
) -> Option<R> {
    read_record_kind(root, folder)
        .map_err(|kind| problems.push(Problem::new(kind, folder)))
        .ok()
}

fn read_record_kind<R: FolderRecord>(root: &Path, folder: &str) -> Result<R, ProblemKind> {
    match fs::read(root.join(folder).join(R::FILE)) {
        Ok(bytes) => parse(&bytes).map_err(|error| ProblemKind::InvalidRecord(error.to_string())),
        Err(error) if error.kind() == ErrorKind::NotFound => Err(ProblemKind::MissingRecord),
        Err(error) => Err(ProblemKind::Unreadable(error.to_string())),
    }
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

fn optional_folders(root: &Path, parent: &str, problems: &mut Vec<Problem>) -> Vec<String> {
    folders(root, parent, problems).unwrap_or_else(|error| {
        if error.kind() != ErrorKind::NotFound {
            problems.push(Problem::new(
                ProblemKind::Unreadable(error.to_string()),
                parent,
            ));
        }
        Vec::new()
    })
}
