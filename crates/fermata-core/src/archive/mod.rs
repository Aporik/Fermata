//! The portable Archive folder.
//!
//! ```text
//! archive.json
//! fermata.lock
//! staging/<version-id>.mkv
//! staging/<version-id>/       yt-dlp's working files while it saves that version
//! staging/<uuid>-<attachment>
//! channels/<folder>/channel.json
//! channels/<folder>/items/<folder>/item.json
//! channels/<folder>/items/<folder>/<version-id>.mkv
//! channels/<folder>/items/<folder>/<attachment>
//! channels/<folder>/items/<folder>/history/000001.json
//! channels/<folder>/items/<folder>/setlist-sources.json
//! channels/<folder>/items/<folder>/setlist.json
//! channels/<folder>/items/<folder>/history/setlist/000001.json
//! channels/<folder>/items/<folder>/user.json
//! channels/<folder>/items/<folder>/history/user/000001.json
//! channels/<folder>/items/<folder>/transcript-generated.json
//! channels/<folder>/items/<folder>/transcript.json
//! channels/<folder>/items/<folder>/history/transcript/000001.json
//! channels/<folder>/items/<folder>/summary-generated.json
//! channels/<folder>/posts/<post-id>/post.json
//! channels/<folder>/posts/<post-id>/history/000001.json
//! playlists/<folder>/playlist.json
//! collections/<collection-id>.json
//! songs/<uuid>.json
//! trash/<version-id>.mkv
//! ```
//!
//! Replacing the current JSON record commits a save. Everything
//! before that step leaves the previous record readable. Only [`Archive::clear_leftovers`], the
//! [`trash`] deletions, and [`Archive::delete_collection`] delete files.

pub mod music;
pub mod order;
pub mod playlist;
pub mod post;
mod record;
mod save_records;
mod scan;
mod staging;
pub mod summary;
#[cfg(test)]
mod tests;
mod transcript;
mod trash;
mod user;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use crate::MediaKind;
use crate::index::{self, Workspace};

pub use playlist::Playlist;
pub use post::{Post, image_name};
pub use record::TranscriptSegmentId;
pub use record::{
    ArchiveId, Attachment, AttachmentKind, Channel, ChannelId, ChatMode, ChatSource, ChatView,
    ClipId, Clock, CollectionId, DefectKind, Download, Gap, ImportedFile, Item, ItemId, Live,
    Origin, Placement, PlaylistId, PostId, Provider, Published, Reason, RecordError, SourceId,
    Span, Tab, TabOrder, TimeUnit, Trashed, Version, VersionId,
};
use record::{FolderRecord, Marker, parse, serialize};
pub(crate) use record::{ROUNDING, Record, is_sha256, upgrade_item};
pub use scan::{Catalog, ChannelEntry, ItemEntry, PlaylistEntry, PostEntry, Problem, ProblemKind};
use staging::{Hold, Holds, STAGING};
pub use staging::{Leftover, LeftoverKind};
pub(crate) use transcript::{Cached, round_millis};
pub use transcript::{
    EditSegment, GeneratedTranscript, Segment, SpeechModel, Transcript, TranscriptEdits,
    TranscriptSource, TranscriptSpan,
};
pub use trash::{TRASH_KEPT, TrashEntry, TrashOrigin};
pub use user::{Clip, Collection, JOINED_EDITS, UserWork};

const LOCK: &str = "fermata.lock";

/// The save did not complete. A previously saved record is still in place.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{0} is not a Fermata Archive")]
    NotAnArchive(PathBuf),
    #[error("{path} cannot be read: {source}")]
    InvalidRecord { path: PathBuf, source: RecordError },
    #[error("{0} already contains files")]
    NotEmpty(PathBuf),
    #[error("another Fermata instance is using {0}")]
    InUse(PathBuf),
    #[error("{0} now holds a different record. Scan the Archive again")]
    Changed(PathBuf),
    #[error("the Archive at {0} is disconnected")]
    Disconnected(PathBuf),
    #[error("channel {0} is not in the Archive, or its record is ambiguous")]
    UnknownChannel(ChannelId),
    #[error("item {0} is not in the Archive, or its record or owner is ambiguous")]
    UnknownItem(ItemId),
    #[error("channel {0} already exists")]
    ChannelExists(ChannelId),
    #[error("post {0} is already claimed or ambiguous")]
    PostConflict(PostId),
    #[error("playlist {0} is already claimed or ambiguous")]
    PlaylistConflict(PlaylistId),
    #[error("item {0} already exists")]
    ItemExists(ItemId),
    #[error("{0:?} cannot name an attachment")]
    AttachmentName(String),
    #[error("the download record does not name the staged media, or the media was not downloaded")]
    DownloadVersion,
    #[error("version {0} is not listed in its item")]
    UnknownVersion(VersionId),
    #[error("version {0} is the representative, which a discard never removes")]
    Representative(VersionId),
    #[error("version {0} is not from a live capture, so only the person can discard it")]
    Protected(VersionId),
    #[error("version {0} is not in the trash")]
    NotInTrash(VersionId),
    #[error("collection {0} is not in the Archive")]
    UnknownCollection(CollectionId),
    #[error("collection {0} already exists")]
    CollectionExists(CollectionId),
}

pub type Result<T> = std::result::Result<T, Error>;

/// The record is complete on disk in both cases.
#[derive(Debug)]
#[must_use]
pub enum Saved {
    Indexed,
    /// The next save or [`Archive::reindex`] brings the whole index up to date.
    IndexStale(index::Error),
}

/// A place to write one media file before it joins an item. Until it is dropped, the file and
/// [`Self::work_folder`] are not leftovers, so a caller that removes them does so first.
#[derive(Debug)]
pub struct StagedMedia {
    version: Version,
    path: PathBuf,
    _hold: Hold,
}

impl StagedMedia {
    /// The caller writes the finished file here and closes it before saving the item.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn version(&self) -> &Version {
        &self.version
    }

    /// Sets where the version falls on its live item's broadcast clock, before the item is saved.
    pub fn set_map(&mut self, map: Vec<Span>) {
        self.version.map = map;
    }

    /// Sets what the representative lacks over an excerpt's range, before the item is saved.
    pub fn set_defect(&mut self, defect: DefectKind) {
        self.version.defect = Some(defect);
    }

    /// A folder beside the file for a program's working files, such as yt-dlp's. The caller
    /// creates and removes it.
    pub fn work_folder(&self) -> PathBuf {
        self.path.with_extension("")
    }
}

/// A place to write one attachment before it joins an item. Until it is dropped, the file is not
/// a leftover, so a caller that removes it does so first.
#[derive(Debug)]
pub struct StagedAttachment {
    attachment: Attachment,
    path: PathBuf,
    _hold: Hold,
}

impl StagedAttachment {
    /// The caller writes the finished file here before saving the item.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn attachment(&self) -> &Attachment {
        &self.attachment
    }
}

/// The points at which an interruption leaves different files behind.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Folder,
    Image(usize),
    ImageStaged(usize),
    Media,
    Attachment,
    RevisionWritten,
    RevisionPublished,
    RecordWritten,
    RecordPublished,
    /// A file moved between its item folder and `trash/`.
    Moved,
    /// A file in the trash was deleted.
    Deleted,
}

/// An open Archive. The process holds an exclusive OS lock until this value is dropped, or until
/// the root disconnects. Only a connected Archive writes.
pub struct Archive {
    root: PathBuf,
    id: ArchiveId,
    catalog: Catalog,
    indexed: bool,
    holds: Holds,
    /// `None` while the root is disconnected.
    lock: Option<File>,
    #[cfg(any(test, feature = "interrupts"))]
    interrupt: Option<Step>,
}

/// What [`Archive::check_connection`] found at the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    /// Still there and locked.
    Here,
    /// Missing, or holding another Archive. Writes are refused.
    Gone,
    /// Back after it was gone, locked and rescanned again.
    Returned,
}

impl Archive {
    /// Creates an Archive in a new or empty folder. The parent folder must exist.
    pub fn create(root: impl AsRef<Path>) -> Result<Self> {
        let root = absolute(root.as_ref())?;
        ensure_dir(&root)?;
        let channels = root.join("channels");
        let marker_path = root.join(Marker::FILE);
        // An interrupted creation leaves only these names and an empty channels folder.
        for entry in fs::read_dir(&root).at(&root)? {
            let name = entry.at(&root)?.file_name();
            let resumable = name == LOCK
                || name == temporary(Marker::FILE).as_str()
                || (name == "channels" && is_empty(&channels)?);
            if !resumable {
                return Err(Error::NotEmpty(root));
            }
        }
        let lock = lock(&root)?;
        if marker_path.try_exists().at(&marker_path)? {
            return Err(Error::NotEmpty(root));
        }
        ensure_dir(&channels)?;
        let marker = Marker::new();
        let temporary = root.join(temporary(Marker::FILE));
        write_synced(&temporary, &serialize(&marker))?;
        publish(&temporary, &marker_path)?;
        Self::load(root, marker.id, lock)
    }

    /// Locks and scans an existing Archive. A missing root is an error, never an empty Archive.
    /// Leaves `staging/` as it is.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = absolute(root.as_ref())?;
        fs::read_dir(&root).at(&root)?;
        let id = read_marker(&root)?;
        let lock = lock(&root)?;
        Self::load(root, id, lock)
    }

    fn load(root: PathBuf, id: ArchiveId, lock: File) -> Result<Self> {
        let mut archive = Self {
            root,
            id,
            catalog: Catalog::default(),
            indexed: false,
            holds: Holds::default(),
            lock: Some(lock),
            #[cfg(any(test, feature = "interrupts"))]
            interrupt: None,
        };
        archive.rescan()?;
        Ok(archive)
    }

    /// The Archive at `root` as the Workspace last indexed it, for browsing while `root` is
    /// disconnected. `None` when the Workspace never indexed an Archive. Nothing writes until
    /// [`Self::check_connection`] finds the root again.
    pub fn disconnected(
        root: impl AsRef<Path>,
        workspace: &Workspace,
    ) -> index::Result<Option<Self>> {
        let Some(id) = workspace.indexed_archive()? else {
            return Ok(None);
        };
        let mut catalog = Catalog::indexed(
            workspace.channels()?,
            workspace.items()?,
            workspace.post_map()?,
            workspace.playlists()?,
            workspace.user_work()?,
            workspace.collections()?,
            workspace.music()?,
        );
        catalog.transcripts = workspace.transcript_stamps()?;
        Ok(Some(Self {
            root: std::path::absolute(root.as_ref()).unwrap_or_else(|_| root.as_ref().to_owned()),
            id,
            catalog,
            indexed: true,
            holds: Holds::default(),
            lock: None,
            #[cfg(any(test, feature = "interrupts"))]
            interrupt: None,
        }))
    }

    /// Whether the root was connected when last checked.
    pub fn is_connected(&self) -> bool {
        self.lock.is_some()
    }

    /// Releases the root once it disconnects or holds another Archive. Locks and rescans it
    /// once it returns, after which the Workspace needs a reindex.
    pub fn check_connection(&mut self) -> Result<Connection> {
        let present = matches!(read_marker(&self.root), Ok(id) if id == self.id);
        if let Some(held) = &self.lock {
            // A quick replug leaves a handle to the old volume, which no longer locks anything.
            if present && held.metadata().is_ok() {
                return Ok(Connection::Here);
            }
            self.lock = None;
        }
        if !present {
            return Ok(Connection::Gone);
        }
        self.lock = Some(lock(&self.root)?);
        if let Err(error) = self.rescan() {
            self.lock = None;
            return Err(error);
        }
        Ok(Connection::Returned)
    }

    /// The ID of the Archive at `root`, without opening it.
    pub fn id_at(root: &Path) -> Result<ArchiveId> {
        read_marker(root)
    }

    pub fn id(&self) -> ArchiveId {
        self.id
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Reads every record again. Keeps the current catalog if the Archive goes away.
    pub fn rescan(&mut self) -> Result<()> {
        self.verify_root()?;
        let catalog = scan::scan(&self.root).at(&self.root.join("channels"))?;
        // A disconnection during the scan looks like many missing records.
        self.verify_root()?;
        self.catalog = catalog;
        self.indexed = false;
        Ok(())
    }

    /// Replaces the indexed rows with the current catalog. Reads only the transcript records
    /// whose cached rows are stale.
    pub fn reindex(&mut self, workspace: &mut Workspace) -> index::Result<()> {
        let result = self.rebuild(workspace);
        self.indexed = result.is_ok();
        result
    }

    fn rebuild(&mut self, workspace: &mut Workspace) -> index::Result<()> {
        workspace.rebuild(self.id, &self.catalog)?;
        self.index_transcripts(workspace)
    }

    /// Saves a new channel. After an error, retry with the same `channel`.
    pub fn create_channel(
        &mut self,
        channel: &Channel,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let id = channel.id();
        if self.catalog.channels.contains_key(&id) || self.catalog.unresolved_channels.contains(&id)
        {
            return Err(Error::ChannelExists(id));
        }
        for source in channel.sources() {
            if let Some(owner) = self.catalog.channel_by_source(source) {
                return Err(Error::ChannelExists(owner));
            }
        }
        self.verify_root()?;

        let folder = format!("channels/{}", channel_folder(channel));
        let dir = self.root.join(&folder);
        channel.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Channel::FILE),
            source,
        })?;
        ensure_dir(&dir)?;
        self.reached(Step::Folder)?;
        let previous = read_record::<Channel>(&dir, id)?.map(|(bytes, _)| bytes);
        self.publish_record(&dir, channel, previous)?;

        for source in channel.sources() {
            self.catalog.channel_sources.insert(source.clone(), id);
        }
        let record = channel.clone();
        self.catalog
            .channels
            .insert(id, ChannelEntry { folder, record });
        Ok(self.index(workspace, |workspace, archive| {
            workspace.save_channel(archive.id, &archive.catalog.channels[&id])
        }))
    }

    /// Atomically replaces channel metadata without changing ownership or folder names.
    pub fn update_channel(
        &mut self,
        id: ChannelId,
        workspace: &mut Workspace,
        edit: impl FnOnce(&mut Channel),
    ) -> Result<Saved> {
        self.edit_channel(id, workspace, None, edit)
    }

    pub fn link_channel_source(
        &mut self,
        id: ChannelId,
        source: SourceId,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        self.edit_channel(id, workspace, Some(source), |_| {})
    }

    fn edit_channel(
        &mut self,
        id: ChannelId,
        workspace: &mut Workspace,
        link: Option<SourceId>,
        edit: impl FnOnce(&mut Channel),
    ) -> Result<Saved> {
        let entry = self
            .catalog
            .channels
            .get(&id)
            .ok_or(Error::UnknownChannel(id))?;
        if let Some(source) = &link
            && let Some(owner) = self.catalog.channel_by_source(source)
        {
            return Err(Error::ChannelExists(owner));
        }
        self.verify_root()?;
        let folder = entry.folder.clone();
        let dir = self.root.join(&folder);
        let (previous, mut record) =
            read_record::<Channel>(&dir, id)?.ok_or_else(|| Error::Changed(dir.clone()))?;
        if record.sources() != entry.record.sources() {
            return Err(Error::Changed(dir));
        }
        let old_name = record.name.clone();
        edit(&mut record);
        if record.id() != id || record.sources() != entry.record.sources() {
            return Err(Error::Changed(dir));
        }
        if let Some(source) = &link {
            record.add_source(source.clone());
        }
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Channel::FILE),
            source,
        })?;
        if link.is_some() || old_name != record.name {
            self.publish_record(&dir, &record, Some(previous))?;
        } else {
            let bytes = serialize(&record);
            if bytes != previous {
                self.replace_record(&dir, Channel::FILE, &bytes)?;
            }
        }
        if let Some(source) = link {
            self.catalog.channel_sources.insert(source, id);
        }
        self.catalog
            .channels
            .insert(id, ChannelEntry { folder, record });
        Ok(self.index(workspace, |workspace, archive| {
            workspace.save_channel(archive.id, &archive.catalog.channels[&id])
        }))
    }

    /// Reserves a file on the Archive's volume. Scans ignore it until an item is saved with it.
    pub fn stage_media(&self, kind: MediaKind, origin: Origin) -> Result<StagedMedia> {
        self.verify_root()?;
        let staging = self.root.join(STAGING);
        ensure_dir(&staging)?;
        let version = Version {
            id: VersionId::generate(),
            kind,
            origin,
            map: Vec::new(),
            defect: None,
        };
        let path = staging.join(version.file_name());
        let hold = self
            .holds
            .hold(vec![version.file_name(), version.id.to_string()]);
        Ok(StagedMedia {
            version,
            path,
            _hold: hold,
        })
    }

    /// Reserves a file that an item will list under `attachment.file`. Scans ignore it until then.
    pub fn stage_attachment(&self, attachment: Attachment) -> Result<StagedAttachment> {
        if !Attachment::is_valid_name(&attachment.file) {
            return Err(Error::AttachmentName(attachment.file));
        }
        self.verify_root()?;
        let staging = self.root.join(STAGING);
        ensure_dir(&staging)?;
        let name = format!("{}-{}", Uuid::new_v4(), attachment.file);
        let path = staging.join(&name);
        Ok(StagedAttachment {
            attachment,
            path,
            _hold: self.holds.hold(vec![name]),
        })
    }

    /// Saves a new item. After an error, retry with the same `item`, `media`, and `attachments`.
    pub fn create_item(
        &mut self,
        owner: ChannelId,
        item: &Item,
        media: Option<&StagedMedia>,
        attachments: &[StagedAttachment],
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let id = item.id();
        if self.catalog.items.contains_key(&id) || self.catalog.unresolved_items.contains(&id) {
            return Err(Error::ItemExists(id));
        }
        if let Some(existing) = item
            .source()
            .and_then(|source| self.catalog.item_by_source(source))
        {
            return Err(Error::ItemExists(existing));
        }
        self.verify_root()?;
        let channel = self
            .catalog
            .channels
            .get(&owner)
            .ok_or(Error::UnknownChannel(owner))?;
        let channel_dir = self.root.join(&channel.folder);
        if read_record::<Channel>(&channel_dir, owner)?.is_none() {
            return Err(Error::Changed(channel_dir));
        }

        let folder = format!("{}/items/{id}", channel.folder);
        ensure_dir(&channel_dir.join("items"))?;
        ensure_dir(&self.root.join(&folder))?;
        self.reached(Step::Folder)?;
        self.save_item(owner, folder, item.clone(), media, attachments, workspace)
    }

    /// Edits the record as it is on disk and keeps the replaced record in `history`.
    pub fn update_item(
        &mut self,
        id: ItemId,
        media: Option<&StagedMedia>,
        attachments: &[StagedAttachment],
        workspace: &mut Workspace,
        edit: impl FnOnce(&mut Item),
    ) -> Result<Saved> {
        let (owner, folder, _, mut item) = self.read_item(id)?;
        edit(&mut item);
        self.save_item(owner, folder, item, media, attachments, workspace)
    }

    /// Keeps `at` as the actual start of `id`'s broadcast unless its record holds one, which
    /// stays. Saves the record only when it gains one. Returns the start the record holds.
    pub fn keep_started(
        &mut self,
        id: ItemId,
        at: Timestamp,
        workspace: &mut Workspace,
    ) -> Result<Timestamp> {
        let known = (self.catalog.items.get(&id)).and_then(|entry| entry.record.started());
        if let Some(known) = known {
            return Ok(known);
        }
        let mut kept = at;
        // A stale index catches up on the next save or reindex.
        let _: Saved = self.update_item(id, None, &[], workspace, |item| {
            kept = item.keep_started(at);
        })?;
        Ok(kept)
    }

    /// Replaces the listed attachment of the same name and kind with `staged`, overwriting its
    /// bytes, so only realtime chat that a replay partly holds calls it. The file moves before the
    /// record is saved, so an interruption leaves the new bytes under the old record. After an
    /// error, retry with the same arguments.
    pub fn replace_attachment(
        &mut self,
        id: ItemId,
        staged: &StagedAttachment,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let file = &staged.attachment.file;
        let (owner, folder, previous, mut record) = self.read_item(id)?;
        let dir = self.root.join(&folder);
        let at = (record.attachments().iter())
            .position(|listed| &listed.file == file && listed.kind == staged.attachment.kind)
            .ok_or_else(|| Error::AttachmentName(file.clone()))?;
        record.set_attachment(at, staged.attachment.clone());
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Item::FILE),
            source,
        })?;
        if staged.path.try_exists().at(&staged.path)? {
            File::options()
                .write(true)
                .open(&staged.path)
                .and_then(|file| file.sync_all())
                .at(&staged.path)?;
            publish(&staged.path, &dir.join(file))?;
            self.reached(Step::Attachment)?;
        }
        self.publish_record(&dir, &record, Some(previous))?;
        Ok(self.saved_item(owner, folder, record, workspace))
    }

    /// Removes the listed attachment `file` and deletes it, so only realtime chat that a replay
    /// holds calls it. The record is saved first, so an interruption leaves the file listed or
    /// unlisted, and nothing deletes an unlisted one. A file left unlisted stays.
    pub fn remove_attachment(
        &mut self,
        id: ItemId,
        file: &str,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let (owner, folder, previous, mut record) = self.read_item(id)?;
        let dir = self.root.join(&folder);
        let at = (record.attachments().iter())
            .position(|listed| listed.file == file)
            .ok_or_else(|| Error::AttachmentName(file.to_owned()))?;
        record.remove_attachment(at);
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Item::FILE),
            source,
        })?;
        self.publish_record(&dir, &record, Some(previous))?;
        let saved = self.saved_item(owner, folder, record, workspace);
        let target = dir.join(file);
        match fs::remove_file(&target) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error).at(&target),
            _ => self.reached(Step::Deleted).map(|()| saved),
        }
    }

    /// Lists `attachment`, whose file is already in the item folder, as realtime chat written
    /// there as it arrives is. Listing it again unchanged does nothing, so a retry is safe.
    pub fn list_attachment(
        &mut self,
        id: ItemId,
        attachment: &Attachment,
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let file = &attachment.file;
        if !Attachment::is_valid_name(file) {
            return Err(Error::AttachmentName(file.clone()));
        }
        let (owner, folder, previous, mut record) = self.read_item(id)?;
        let dir = self.root.join(&folder);
        if let Some(listed) =
            (record.attachments().iter()).find(|listed| listed.file.eq_ignore_ascii_case(file))
        {
            return if listed == attachment {
                Ok(self.saved_item(owner, folder, record, workspace))
            } else {
                Err(Error::AttachmentName(file.clone()))
            };
        }
        let target = dir.join(file);
        if !target.try_exists().at(&target)? {
            return Err(Error::Changed(target));
        }
        record.add_attachment(attachment);
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Item::FILE),
            source,
        })?;
        self.publish_record(&dir, &record, Some(previous))?;
        Ok(self.saved_item(owner, folder, record, workspace))
    }

    /// The folder that holds an item's record, media, and attachments.
    pub fn item_folder(&self, id: ItemId) -> Result<PathBuf> {
        let entry = self.catalog.items.get(&id).ok_or(Error::UnknownItem(id))?;
        Ok(self.root.join(&entry.folder))
    }

    /// The item as it is on disk, with its bytes.
    fn read_item(&self, id: ItemId) -> Result<(ChannelId, String, Vec<u8>, Item)> {
        let entry = self.catalog.items.get(&id).ok_or(Error::UnknownItem(id))?;
        let (owner, folder) = (entry.owner, entry.folder.clone());
        self.verify_root()?;
        let dir = self.root.join(&folder);
        let (bytes, record) = read_record::<Item>(&dir, id)?.ok_or(Error::Changed(dir))?;
        Ok((owner, folder, bytes, record))
    }

    /// Adds a version that yt-dlp saved to an item and records it under `downloads`, with the same
    /// guarantees as [`Self::update_item`]. A retry with the same arguments adds it once. Its
    /// origin is a download, or a live item's post-live replay or VOD. `placement` places a
    /// download on the item's clock in the same save, unless the representative changed since.
    #[expect(clippy::too_many_arguments, reason = "one save's whole context")]
    pub fn add_download(
        &mut self,
        id: ItemId,
        media: &StagedMedia,
        download: &Download,
        placement: Option<&Placement>,
        attachments: &[StagedAttachment],
        workspace: &mut Workspace,
        edit: impl FnOnce(&mut Item),
    ) -> Result<Saved> {
        let origin = media.version.origin;
        if download.version != media.version.id
            || !matches!(origin, Origin::Download | Origin::PostLive | Origin::Vod)
        {
            return Err(Error::DownloadVersion);
        }
        self.update_item(id, Some(media), attachments, workspace, |item| {
            edit(item);
            item.add_version(&media.version);
            if let Some(placement) = placement {
                item.place(media.version.id, placement);
            }
            item.add_download(download.clone());
        })
    }

    fn save_item(
        &mut self,
        owner: ChannelId,
        folder: String,
        mut record: Item,
        media: Option<&StagedMedia>,
        attachments: &[StagedAttachment],
        workspace: &mut Workspace,
    ) -> Result<Saved> {
        let id = record.id();
        let dir = self.root.join(&folder);
        let previous = read_record::<Item>(&dir, id)?.map(|(bytes, _)| bytes);
        if !attachments.is_empty() {
            let occupied = folder_names(&dir)?;
            let mut names = HashSet::new();
            for staged in attachments {
                let file = &staged.attachment.file;
                let key = file.to_ascii_lowercase();
                let target = dir.join(file);
                // The same handle can retry after its file has already moved.
                let moved = !staged.path.try_exists().at(&staged.path)?;
                let exists = target.try_exists().at(&target)?;
                if !names.insert(key.clone())
                    || record.attachments().iter().any(|listed| {
                        listed.file.eq_ignore_ascii_case(file)
                            && !(moved && listed == &staged.attachment)
                    })
                {
                    return Err(Error::AttachmentName(file.clone()));
                }
                if (moved && !exists) || (!moved && (exists || occupied.contains(&key))) {
                    return Err(Error::Changed(target));
                }
            }
        }
        if let Some(staged) = media {
            record.add_version(&staged.version);
        }
        for staged in attachments {
            record.add_attachment(&staged.attachment);
        }
        // Nothing moves for a record that could not be read back.
        record.validate().map_err(|source| Error::InvalidRecord {
            path: dir.join(Item::FILE),
            source,
        })?;
        if let Some(staged) = media {
            publish_staged(&staged.path, &dir.join(staged.version.file_name()))?;
            self.reached(Step::Media)?;
        }
        for staged in attachments {
            publish_staged(&staged.path, &dir.join(&staged.attachment.file))?;
            self.reached(Step::Attachment)?;
        }
        self.publish_record(&dir, &record, previous)?;

        if let Some(source) = record.source() {
            self.catalog.item_sources.insert(source.clone(), id);
        }
        Ok(self.saved_item(owner, folder, record, workspace))
    }

    /// Puts a record that is complete on disk into the catalog and the index.
    fn saved_item(
        &mut self,
        owner: ChannelId,
        folder: String,
        record: Item,
        workspace: &mut Workspace,
    ) -> Saved {
        let id = record.id();
        let dir = self.root.join(&folder);
        let captions = |item: &Item| -> Vec<Attachment> {
            crate::transcripts::caption_files(item).cloned().collect()
        };
        let captioned = (self.catalog.items.get(&id))
            .map_or_else(Vec::new, |known| captions(&known.record))
            != captions(&record);
        let entry = ItemEntry {
            owner,
            folder,
            missing: scan::missing_media(&scan::file_names(&dir).unwrap_or_default(), &record),
            record,
        };
        self.catalog.items.insert(id, entry);
        // Caption files change what the item's transcript cache holds.
        let transcript = captioned.then(|| self.cache_transcript(id, &dir));
        self.index(workspace, |workspace, archive| {
            workspace.save_item(archive.id, &archive.catalog.items[&id])?;
            match transcript {
                Some(read) => workspace.save_transcript(archive.id, id, read.as_ref()),
                None => Ok(()),
            }
        })
    }

    /// Writes one row, or every row when an earlier write did not reach the index.
    fn index(
        &mut self,
        workspace: &mut Workspace,
        save_row: impl FnOnce(&mut Workspace, &Self) -> index::Result<()>,
    ) -> Saved {
        let result = if self.indexed {
            save_row(workspace, self)
        } else {
            self.rebuild(workspace)
        };
        self.indexed = result.is_ok();
        match result {
            Ok(()) => Saved::Indexed,
            Err(error) => Saved::IndexStale(error),
        }
    }

    /// Replaces the record in `dir`, keeping `previous` under [`FolderRecord::HISTORY`] first.
    fn publish_record<R: FolderRecord>(
        &self,
        dir: &Path,
        record: &R,
        previous: Option<Vec<u8>>,
    ) -> Result<()> {
        let bytes = serialize(record);
        if let Some(previous) = previous {
            if previous == bytes {
                return Ok(());
            }
            let mut history = dir.to_owned();
            for part in R::HISTORY.split('/') {
                history.push(part);
                ensure_dir(&history)?;
            }
            self.keep_revision(&history, &previous)?;
        }
        self.replace_record(dir, R::FILE, &bytes)
    }

    fn replace_record(&self, dir: &Path, file: &str, bytes: &[u8]) -> Result<()> {
        let temporary = dir.join(temporary(file));
        write_synced(&temporary, bytes)?;
        self.reached(Step::RecordWritten)?;
        publish(&temporary, &dir.join(file))?;
        self.reached(Step::RecordPublished)
    }

    /// Appends a replaced record, unless an interrupted save already did.
    fn keep_revision(&self, history: &Path, bytes: &[u8]) -> Result<()> {
        ensure_dir(history)?;
        let mut last = 0;
        for entry in fs::read_dir(history).at(history)? {
            let path = entry.at(history)?.path();
            let number = path.file_stem().and_then(|stem| stem.to_str());
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
                && let Some(number) = number.and_then(|number| number.parse::<u32>().ok())
            {
                last = last.max(number);
            }
        }
        let revision = |number: u32| history.join(format!("{number:06}.json"));
        if last > 0 && fs::read(revision(last)).at(history)? == bytes {
            return Ok(());
        }
        let temporary = history.join("revision.tmp");
        write_synced(&temporary, bytes)?;
        self.reached(Step::RevisionWritten)?;
        publish(&temporary, &revision(last + 1))?;
        self.reached(Step::RevisionPublished)
    }

    /// Detects a disconnected root and a different Archive at the same path.
    fn verify_root(&self) -> Result<()> {
        if self.lock.is_none() {
            return Err(Error::Disconnected(self.root.clone()));
        }
        match read_marker(&self.root) {
            Ok(id) if id == self.id => Ok(()),
            Ok(_) => Err(Error::Changed(self.root.clone())),
            Err(_) if !self.root.try_exists().unwrap_or(false) => {
                Err(Error::Disconnected(self.root.clone()))
            }
            Err(error) => Err(error),
        }
    }

    /// Makes the next write stop with [`ErrorKind::Interrupted`] once it reaches `step`, as a
    /// crash there would, so a check can kill its process and reopen what is left.
    #[cfg(any(test, feature = "interrupts"))]
    pub fn interrupt_at(&mut self, step: Option<Step>) {
        self.interrupt = step;
    }

    #[cfg(any(test, feature = "interrupts"))]
    fn reached(&self, step: Step) -> Result<()> {
        if self.interrupt == Some(step) {
            Err(io::Error::from(ErrorKind::Interrupted)).at(&self.root)
        } else {
            Ok(())
        }
    }

    #[cfg(not(any(test, feature = "interrupts")))]
    fn reached(&self, _: Step) -> Result<()> {
        Ok(())
    }
}

fn absolute(root: &Path) -> Result<PathBuf> {
    std::path::absolute(root).at(root)
}

fn read_marker(root: &Path) -> Result<ArchiveId> {
    let path = root.join(Marker::FILE);
    match fs::read(&path) {
        Ok(bytes) => parse::<Marker>(&bytes)
            .map(|marker| marker.id)
            .map_err(|source| Error::InvalidRecord { path, source }),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Err(Error::NotAnArchive(root.to_owned()))
        }
        Err(error) => Err(error).at(&path),
    }
}

/// Reads the record to replace. Refuses one that is damaged or belongs to another ID.
fn read_record<R: FolderRecord>(dir: &Path, id: R::Id) -> Result<Option<(Vec<u8>, R)>> {
    read_record_at(dir.join(R::FILE), id)
}

fn read_record_at<R: Record>(path: PathBuf, id: R::Id) -> Result<Option<(Vec<u8>, R)>> {
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).at(&path),
    };
    match parse::<R>(&bytes) {
        Ok(record) if record.id() == id => Ok(Some((bytes, record))),
        Ok(_) => Err(Error::Changed(path)),
        Err(source) => Err(Error::InvalidRecord { path, source }),
    }
}

/// Holds the lock until the file is closed. Backup tools can still copy the locked file.
#[cfg(windows)]
fn lock(root: &Path) -> Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ: u32 = 1;
    const ERROR_SHARING_VIOLATION: i32 = 32;

    let path = root.join(LOCK);
    let result = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(FILE_SHARE_READ)
        .open(&path);
    match result {
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => {
            Err(Error::InUse(root.to_owned()))
        }
        result => result.at(&path),
    }
}

#[cfg(not(windows))]
fn lock(root: &Path) -> Result<File> {
    use std::fs::TryLockError;

    let path = root.join(LOCK);
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .at(&path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(Error::InUse(root.to_owned())),
        Err(TryLockError::Error(error)) => Err(error).at(&path),
    }
}

pub(crate) fn folder_names(dir: &Path) -> Result<HashSet<String>> {
    fs::read_dir(dir)
        .at(dir)?
        .map(|entry| {
            Ok(entry
                .at(dir)?
                .file_name()
                .to_string_lossy()
                .to_ascii_lowercase())
        })
        .collect()
}

/// Moves a staged file into an item folder. A retry after an interruption finds it there.
fn publish_staged(staged: &Path, target: &Path) -> Result<()> {
    let published = target.try_exists().at(target)?;
    if published && !staged.try_exists().at(staged)? {
        return Ok(());
    }
    if published {
        return Err(Error::Changed(target.to_owned()));
    }
    File::options()
        .write(true)
        .open(staged)
        .and_then(|file| file.sync_all())
        .at(staged)?;
    publish(staged, target)
}

/// Names a new folder for people browsing the Archive. Nothing parses it or renames it later.
fn channel_folder(channel: &Channel) -> String {
    named_folder(&channel.name, channel.id())
}
fn named_folder(name: &str, id: impl std::fmt::Display) -> String {
    // Leaves room for an item path within the 260 characters that some Windows programs accept.
    const NAME_CHARS: usize = 40;

    let name: String = name
        .trim()
        .chars()
        .take(NAME_CHARS)
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("{} [{}]", name.trim_end(), id)
        .trim_start()
        .to_owned()
}

fn temporary(name: &str) -> String {
    format!("{name}.tmp")
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create(path).at(path)?;
    file.write_all(bytes).at(path)?;
    file.sync_all().at(path)
}

/// Moves a complete file to its final name within one volume.
fn publish(from: &Path, to: &Path) -> Result<()> {
    fs::rename(from, to).at(to)?;
    #[cfg(unix)]
    if let Some(dir) = to.parent() {
        File::open(dir).and_then(|dir| dir.sync_all()).at(dir)?;
    }
    Ok(())
}

/// Creates one level only, so a vanished parent is an error.
fn ensure_dir(dir: &Path) -> Result<()> {
    match fs::create_dir(dir) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        result => result.at(dir),
    }
}

fn is_empty(dir: &Path) -> Result<bool> {
    Ok(fs::read_dir(dir).at(dir)?.next().is_none())
}

trait At<T> {
    fn at(self, path: &Path) -> Result<T>;
}

impl<T> At<T> for io::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })
    }
}
