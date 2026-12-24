use super::avatar::{self, Avatar};
use super::chat_pictures;
use super::music::{self, Music, Setlist, SetlistSources};
use super::{Playlist, PlaylistId, Post, PostId, names, post};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, DirEntry};
use std::io::{self, ErrorKind};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::record::{
    Channel, ChannelId, CollectionId, FolderRecord, Item, ItemId, Record, SourceId, VersionId,
    parse,
};
use super::transcript;
use super::trash::{self, TrashEntry};
use super::user::{self, Collection, UserWork};

/// Records whose identity and owner were unambiguous at the last scan, plus later writes.
#[derive(Debug, Default, PartialEq)]
pub struct Catalog {
    pub channels: BTreeMap<ChannelId, ChannelEntry>,
    pub posts: BTreeMap<PostId, PostEntry>,
    pub playlists: BTreeMap<PlaylistId, PlaylistEntry>,
    pub items: BTreeMap<ItemId, ItemEntry>,
    /// The `user.json` of each item in [`Self::items`] that has one.
    pub user_work: BTreeMap<ItemId, UserWork>,
    pub collections: BTreeMap<CollectionId, Collection>,
    pub music: Music,
    /// The stamp of each item's transcript records and caption files, for items whose records are
    /// all readable.
    /// The Workspace's cache holds their segments.
    pub transcripts: BTreeMap<ItemId, String>,
    /// Findings of the last scan. A later write does not remove them.
    pub problems: Vec<Problem>,
    /// Discarded versions and the other files in `trash/`, sorted by path.
    pub trash: Vec<TrashEntry>,
    /// Permanent IDs that exist on disk but are left out of the maps above.
    pub(super) unresolved_channels: BTreeSet<ChannelId>,
    pub(super) unresolved_items: BTreeSet<ItemId>,
    /// Files of `trash/` that the records of unresolved items name, which are left unlisted.
    pub(super) unresolved_trash: BTreeSet<String>,
    pub(super) post_sources: HashMap<SourceId, PostId>,
    pub(super) playlist_sources: HashMap<SourceId, PlaylistId>,
    pub(super) unresolved_posts: BTreeSet<PostId>,
    pub(super) unresolved_playlists: BTreeSet<PlaylistId>,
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

    /// Whether the person took `item` out of lists.
    pub fn is_hidden(&self, item: ItemId) -> bool {
        self.user_work.get(&item).is_some_and(|work| work.hidden)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelEntry {
    /// Path relative to the Archive root, separated by `/`.
    pub folder: String,
    pub record: Channel,
    /// Found by a scan. `None` while the Archive is disconnected.
    pub avatar: Option<Avatar>,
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
    /// The expected record is absent.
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
    fn new(kind: ProblemKind, folder: &str) -> Self {
        Self {
            kind,
            folders: vec![folder.to_owned()],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PostEntry {
    pub owner: ChannelId,
    pub folder: String,
    pub record: Post,
    /// Oldest first, excluding the current record.
    pub history: Vec<Post>,
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistEntry {
    pub folder: String,
    pub record: Playlist,
}

struct FoundPost {
    entry: Option<PostEntry>,
    problems: Vec<Problem>,
    folder: String,
    id: PostId,
    source: SourceId,
}

struct FoundItem {
    owner: Option<ChannelId>,
    folder: String,
    record: Item,
    /// The item folder's file names, listed alongside the record.
    files: io::Result<BTreeSet<String>>,
    sidecars: Sidecars,
}

/// What [`read_items`] reads from an item folder whose record is usable.
struct ItemFolder {
    record: Item,
    files: io::Result<BTreeSet<String>>,
    sidecars: Sidecars,
}

#[derive(Default)]
struct Sidecars {
    user: Option<UserWork>,
    sources: Option<SetlistSources>,
    setlist: Option<Setlist>,
    transcript: Option<String>,
    problems: Vec<Problem>,
}

impl Sidecars {
    fn read<R: FolderRecord<Id = ItemId>>(
        &mut self,
        root: &Path,
        folder: &str,
        item: ItemId,
        names: &BTreeSet<String>,
    ) -> Option<R> {
        if !names.contains(R::FILE) {
            return None;
        }
        let kind = match read_record_kind::<R>(root, folder) {
            Ok(record) if record.id() == item => return Some(record),
            Ok(record) => ProblemKind::InvalidRecord(format!("it belongs to item {}", record.id())),
            Err(kind) => kind,
        };
        self.problems
            .push(Problem::new(kind, &format!("{folder}/{}", R::FILE)));
        None
    }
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
/// `known` holds stamps of transcripts that were readable before, which are not parsed again
/// while they are the same.
pub(super) fn scan(root: &Path, known: &BTreeMap<ItemId, String>) -> io::Result<Catalog> {
    let readers = thread::available_parallelism().map_or(1, |n| n.get().min(MAX_READERS));
    scan_with(root, readers, known)
}

/// Walks channel folders, then reads item folders, on `readers` threads. Findings keep the order
/// of a walk that reads one channel after another, and each item as it lists it.
pub(super) fn scan_with(
    root: &Path,
    readers: usize,
    known: &BTreeMap<ItemId, String>,
) -> io::Result<Catalog> {
    let mut problems = Vec::new();
    let mut steps = Vec::new();
    let mut post_folders = Vec::new();
    let channel_folders = folders(root, "channels", &mut problems)?;
    for (found, posts) in read_folders(&channel_folders, readers, |f| walk_channel(root, f)) {
        steps.extend(found);
        post_folders.extend(posts);
    }

    let item_folders: Vec<&str> = (steps.iter())
        .filter_map(|step| match step {
            Step::Item(_, folder) => Some(folder.as_str()),
            _ => None,
        })
        .collect();
    let mut read = read_items(root, &item_folders, readers, known).into_iter();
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
                    sidecars,
                }) => items.entry(record.id()).or_default().push(FoundItem {
                    owner,
                    folder,
                    record,
                    files,
                    sidecars,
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
    catalog.add_items(root, items);
    let posts = read_folders(&post_folders, readers, |(owner, folder)| {
        let record = read_record_kind::<Post>(root, folder)?;
        let mut problems = Vec::new();
        let id = record.id();
        let source = record.source().clone();
        let entry =
            owner.map(|id| PostEntry::scan(root, id, folder.clone(), record, &mut problems));
        Ok(FoundPost {
            folder: folder.clone(),
            id,
            source,
            entry,
            problems,
        })
    });
    let mut found = BTreeMap::new();
    for ((_, folder), result) in post_folders.into_iter().zip(posts) {
        match result {
            Ok(post) => found.entry(post.id).or_insert_with(Vec::new).push(post),
            Err(kind) => catalog.problems.push(Problem::new(kind, &folder)),
        }
    }
    catalog.add_posts(found);
    catalog.add_playlists(root, readers);
    catalog.collections = named_records(user::COLLECTIONS, root, readers, &mut catalog.problems);
    catalog.music.songs = named_records(music::SONGS, root, readers, &mut catalog.problems);
    catalog.trash = trash::list(root, &catalog).unwrap_or_else(|error| {
        let kind = ProblemKind::Unreadable(error.to_string());
        catalog.problems.push(Problem::new(kind, trash::TRASH));
        Vec::new()
    });
    Ok(catalog)
}

/// The findings in a channel folder in walk order, and its post folders under its owner.
type FoundChannel = (Vec<Step>, Vec<(Option<ChannelId>, String)>);

fn walk_channel(root: &Path, folder: &str) -> FoundChannel {
    let mut problems = Vec::new();
    let channel = read_record::<Channel>(root, folder, &mut problems);
    let owner = channel.as_ref().map(Channel::id);
    let posts = optional_folders(root, &format!("{folder}/posts"), &mut problems);
    let reserved = names::RESERVED.map(|name| format!("{folder}/{name}"));
    let mut items = Vec::new();
    for shelf in optional_folders(root, folder, &mut problems) {
        if !reserved.contains(&shelf) {
            items.extend(optional_folders(root, &shelf, &mut problems));
        }
    }
    let mut steps: Vec<_> = problems.into_iter().map(Step::Problem).collect();
    steps.extend(items.into_iter().map(|item| Step::Item(owner, item)));
    if let Some(record) = channel {
        let avatar = avatar::find(&root.join(folder));
        let pictures = chat_pictures_problem(root, folder, record.id());
        steps.extend(pictures.map(Step::Problem));
        steps.push(Step::Channel(ChannelEntry {
            folder: folder.to_owned(),
            record,
            avatar,
        }));
    }
    (steps, posts.into_iter().map(|path| (owner, path)).collect())
}

/// Reads each folder's record and file names. Returns results in the order of `folders`.
fn read_items(
    root: &Path,
    folders: &[&str],
    readers: usize,
    known: &BTreeMap<ItemId, String>,
) -> Vec<ReadItem> {
    let read = |folder: &str| -> ReadItem {
        let record = read_record_kind::<Item>(root, folder)?;
        let files = file_names(&root.join(folder));
        let mut sidecars = Sidecars::default();
        if let Ok(names) = &files {
            sidecars.user = sidecars.read(root, folder, record.id(), names);
            sidecars.sources = sidecars.read(root, folder, record.id(), names);
            sidecars.setlist = sidecars.read(root, folder, record.id(), names);
            // A summary loads on demand. Reading it here only reports an unreadable one.
            sidecars.read::<super::summary::Summary>(root, folder, record.id(), names);
            let known = known.get(&record.id());
            match transcript::read_stamp(&root.join(folder), &record, names, known) {
                Ok(stamp) => sidecars.transcript = stamp,
                Err(problems) => {
                    let named = |(file, kind)| Problem::new(kind, &format!("{folder}/{file}"));
                    sidecars.problems.extend(problems.into_iter().map(named));
                }
            }
        }
        Ok(ItemFolder {
            record,
            files,
            sidecars,
        })
    };
    read_folders(folders, readers, |f| read(f))
}

/// Reads on up to `readers` threads, handing folders out one at a time so a large channel spreads
/// across them. Returns results in the order of `folders`.
fn read_folders<F: Sync, T: Send>(
    folders: &[F],
    readers: usize,
    read: impl Fn(&F) -> T + Sync,
) -> Vec<T> {
    let readers = readers.clamp(1, folders.len().max(1));
    if readers == 1 {
        return folders.iter().map(&read).collect();
    }
    let next = AtomicUsize::new(0);
    let mut results: Vec<(usize, T)> = thread::scope(|scope| {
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
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, item)| item).collect()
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
        music: Music,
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
            music,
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

    fn add_posts(&mut self, posts: BTreeMap<PostId, Vec<FoundPost>>) {
        let mut sources = BTreeMap::new();
        for (id, mut group) in posts {
            for FoundPost { folder, source, .. } in &group {
                sources
                    .entry(source.clone())
                    .or_insert_with(Vec::new)
                    .push((id, folder.clone()));
            }
            if group.len() != 1 {
                self.problems.push(Problem {
                    kind: ProblemKind::DuplicatePost(id),
                    folders: group.into_iter().map(|e| e.folder).collect(),
                });
                self.unresolved_posts.insert(id);
                continue;
            }
            if let Some(found) = group.pop() {
                if let Some(entry) = found.entry.filter(|e| self.channels.contains_key(&e.owner)) {
                    self.problems.extend(found.problems);
                    self.posts.insert(id, entry);
                } else {
                    self.unresolved_posts.insert(id);
                }
            }
        }
        self.post_sources = self.claim(sources, ProblemKind::DuplicatePostSource);
    }

    fn add_playlists(&mut self, root: &Path, readers: usize) {
        let mut playlists = BTreeMap::new();
        let mut sources = BTreeMap::new();
        let folders = optional_folders(root, "playlists", &mut self.problems);
        let read = read_folders(&folders, readers, |f| read_record_kind::<Playlist>(root, f));
        for (folder, read) in folders.into_iter().zip(read) {
            let record = match read {
                Ok(record) => record,
                Err(kind) => {
                    self.problems.push(Problem::new(kind, &folder));
                    continue;
                }
            };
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
        for (id, mut group) in playlists {
            if group.len() == 1 {
                self.playlists.insert(id, group.remove(0));
            } else {
                self.unresolved_playlists.insert(id);
                self.problems.push(Problem {
                    kind: ProblemKind::DuplicatePlaylist(id),
                    folders: group.into_iter().map(|e| e.folder).collect(),
                });
            }
        }
        self.playlist_sources = self.claim(sources, ProblemKind::DuplicatePlaylistSource);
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
                    let files = entry.record.trash().iter().map(|t| t.version.id_name());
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
        let files = found.files.unwrap_or_else(|error| {
            self.problems.push(Problem::new(
                ProblemKind::Unreadable(error.to_string()),
                &found.folder,
            ));
            BTreeSet::new()
        });
        let id = found.record.id();
        self.problems.extend(found.sidecars.problems);
        if let Some(work) = found.sidecars.user {
            self.user_work.insert(id, work);
        }
        if let Some(sources) = found.sidecars.sources {
            self.music.sources.insert(id, sources);
        }
        if let Some(setlist) = found.sidecars.setlist {
            self.music.setlists.insert(id, setlist);
        }
        if let Some(stamp) = found.sidecars.transcript {
            self.transcripts.insert(id, stamp);
        }
        let dir = root.join(&found.folder);
        let missing = missing_media(&dir, &files, &found.record);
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
        let trashed = (found.record.trash().iter())
            .map(|t| &t.version)
            .filter(|version| trash::left_behind(root, &found.folder, &found.record, version));
        let listed: BTreeSet<_> = (found.record.versions().iter())
            .chain(trashed)
            .map(|version| version.file_name().to_owned())
            .collect();
        // Where the file system ignores case, a listed name also opens the file under another.
        let opened: BTreeSet<_> = (listed.difference(&files))
            .filter(|name| !super::is_absent(&dir.join(name)))
            .map(|name| super::names::folded(name))
            .collect();
        let is_media = |name: &&String| name.ends_with(".mkv") || name.ends_with(".mka");
        let unlisted = (files.difference(&listed).filter(is_media))
            .filter(|name| !opened.contains(&super::names::folded(name)));
        for name in unlisted {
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

/// The listed versions whose names open no file in `folder`, which holds `files`.
pub(super) fn missing_media(
    folder: &Path,
    files: &BTreeSet<String>,
    item: &Item,
) -> Vec<VersionId> {
    item.versions()
        .iter()
        .filter(|version| {
            let name = version.file_name();
            !files.contains(name) && super::is_absent(&folder.join(name))
        })
        .map(|version| version.id)
        .collect()
}

/// Why the index of a channel's chat pictures cannot be used. A channel need not have one.
fn chat_pictures_problem(root: &Path, folder: &str, channel: ChannelId) -> Option<Problem> {
    let folder = format!("{folder}/{}", chat_pictures::FOLDER);
    let kind = match read_record_kind::<chat_pictures::Index>(root, &folder) {
        Ok(index) if index.id() == channel => return None,
        Ok(index) => ProblemKind::InvalidRecord(format!("it belongs to channel {}", index.id())),
        Err(ProblemKind::MissingRecord) => return None,
        Err(kind) => kind,
    };
    let index = format!("{folder}/{}", chat_pictures::Index::FILE);
    Some(Problem::new(kind, &index))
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
    read_path(&root.join(folder).join(R::FILE))
}
fn read_path<R: FolderRecord>(path: &Path) -> Result<R, ProblemKind> {
    match fs::read(path) {
        Ok(bytes) => parse(&bytes).map_err(|error| ProblemKind::InvalidRecord(error.to_string())),
        Err(error) if error.kind() == ErrorKind::NotFound => Err(ProblemKind::MissingRecord),
        Err(error) => Err(ProblemKind::Unreadable(error.to_string())),
    }
}

fn named_records<R: Record + Send>(
    parent: &str,
    root: &Path,
    readers: usize,
    problems: &mut Vec<Problem>,
) -> BTreeMap<R::Id, R>
where
    R::Id: std::fmt::Display,
{
    read_named_records(parent, root, readers, problems).unwrap_or_else(|error| {
        problems.push(Problem::new(
            ProblemKind::Unreadable(error.to_string()),
            parent,
        ));
        BTreeMap::new()
    })
}

fn read_named_records<R: Record + Send>(
    parent: &str,
    root: &Path,
    readers: usize,
    problems: &mut Vec<Problem>,
) -> io::Result<BTreeMap<R::Id, R>>
where
    R::Id: std::fmt::Display,
{
    let dir = root.join(parent);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") {
                names.push(name);
            }
        }
    }
    names.sort_unstable();
    let read = |name: &String| -> Result<R, ProblemKind> {
        let bytes =
            fs::read(dir.join(name)).map_err(|error| ProblemKind::Unreadable(error.to_string()))?;
        let record =
            parse::<R>(&bytes).map_err(|error| ProblemKind::InvalidRecord(error.to_string()))?;
        if *name == format!("{}.json", record.id()) {
            Ok(record)
        } else {
            let error = format!("its file is not named after its ID {}", record.id());
            Err(ProblemKind::InvalidRecord(error))
        }
    };
    let records = read_folders(&names, readers, read);
    let mut found = BTreeMap::new();
    for (name, record) in names.into_iter().zip(records) {
        match record {
            Ok(record) => {
                found.insert(record.id(), record);
            }
            Err(kind) => problems.push(Problem {
                kind,
                folders: vec![format!("{parent}/{name}")],
            }),
        }
    }
    Ok(found)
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

impl PostEntry {
    fn scan(
        root: &Path,
        owner: ChannelId,
        folder: String,
        record: Post,
        problems: &mut Vec<Problem>,
    ) -> Self {
        let dir = root.join(&folder);
        let mut history = Vec::new();
        let revisions = dir.join(Post::HISTORY);
        let names = match file_names(&revisions) {
            Ok(names) => names,
            Err(error) => {
                if error.kind() != ErrorKind::NotFound {
                    problems.push(Problem::new(
                        ProblemKind::Unreadable(error.to_string()),
                        &format!("{folder}/history"),
                    ));
                }
                BTreeSet::new()
            }
        };
        let mut numbered: Vec<_> = names
            .iter()
            .filter_map(|name| Some((name.strip_suffix(".json")?.parse::<u32>().ok()?, name)))
            .collect();
        numbered.sort_unstable();
        for (_, name) in numbered {
            let path = format!("{folder}/history/{name}");
            match read_path::<Post>(&root.join(&path)) {
                Ok(old) if old.id() == record.id() && old.source() == record.source() => {
                    history.push(old)
                }
                Ok(_) => problems.push(Problem::new(
                    ProblemKind::InvalidRecord("wrong post identity".into()),
                    &path,
                )),
                Err(kind) => problems.push(Problem::new(kind, &path)),
            }
        }
        // An interrupted edit may already have published the current record in history.
        if history.last() == Some(&record) {
            history.pop();
        }
        let mut missing = Vec::new();
        match file_names(&dir) {
            Ok(names) => {
                let listed: BTreeSet<_> = history
                    .iter()
                    .chain([&record])
                    .flat_map(Post::files)
                    .collect();
                for file in &listed {
                    if !names.contains(*file) {
                        missing.push((*file).to_owned());
                        problems.push(Problem::new(
                            ProblemKind::MissingAttachment((*file).to_owned()),
                            &folder,
                        ));
                    }
                }
                for name in names {
                    if post::is_valid_image_name(&name) && !listed.contains(name.as_str()) {
                        problems.push(Problem::new(ProblemKind::UnlistedMedia(name), &folder));
                    }
                }
            }
            Err(error) => problems.push(Problem::new(
                ProblemKind::Unreadable(error.to_string()),
                &folder,
            )),
        }
        Self {
            owner,
            folder,
            record,
            history,
            missing,
        }
    }
}
