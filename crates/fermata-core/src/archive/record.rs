use std::collections::BTreeSet;
use std::fmt;

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::MediaKind;

mod clock;

use clock::ItemFormat;
pub(crate) use clock::ROUNDING;
pub use clock::{Clock, Placement};

macro_rules! permanent_ids {
    ($($name:ident)*) => {$(
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[cfg_attr(feature = "specta", derive(specta::Type))]
        #[cfg_attr(feature = "specta", specta(transparent))]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            pub(super) fn generate() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    )*};
}

permanent_ids! { ArchiveId ChannelId ItemId PlaylistId PostId VersionId ClipId CollectionId }
permanent_ids! { UserSongId AuthoredListId AuthoredRowId TranscriptSegmentId }

/// Identity assigned by a provider. Used for deduplication, never as a Fermata ID.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(deny_unknown_fields)]
pub struct SourceId {
    pub provider: Provider,
    pub id: String,
}

impl SourceId {
    pub fn youtube(id: impl Into<String>) -> Self {
        Self {
            provider: Provider::Youtube,
            id: id.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Youtube,
}

/// Contents of `archive.json`, which marks a folder as an Archive.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Marker {
    format: u64,
    pub(super) id: ArchiveId,
}

impl Marker {
    pub(super) fn new() -> Self {
        Self {
            format: Self::FORMAT,
            id: ArchiveId::generate(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum Tab {
    Videos,
    Shorts,
    Live,
}

/// YouTube video IDs, newest first within a single listing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabOrder {
    pub source: SourceId,
    pub tab: Tab,
    pub videos: Vec<String>,
}

/// Contents of `channel.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    format: Format,
    id: ChannelId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sources: Vec<SourceId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    orders: Vec<TabOrder>,
}

impl Channel {
    pub fn new(name: impl Into<String>, sources: Vec<SourceId>) -> Self {
        Self {
            format: Format,
            id: ChannelId::generate(),
            name: name.into(),
            sources,
            orders: Vec::new(),
        }
    }

    pub fn id(&self) -> ChannelId {
        self.id
    }

    pub fn sources(&self) -> &[SourceId] {
        &self.sources
    }

    pub(super) fn add_source(&mut self, source: SourceId) -> bool {
        if self.sources.contains(&source) {
            return false;
        }
        self.sources.push(source);
        true
    }

    pub fn orders(&self) -> &[TabOrder] {
        &self.orders
    }

    pub fn order(&self, source: &SourceId, tab: Tab) -> &[String] {
        self.orders
            .iter()
            .find(|o| &o.source == source && o.tab == tab)
            .map_or(&[], |o| o.videos.as_slice())
    }

    pub fn set_order(&mut self, source: SourceId, tab: Tab, videos: Vec<String>) {
        self.orders.retain(|o| o.source != source || o.tab != tab);
        if !videos.is_empty() {
            self.orders.push(TabOrder {
                source,
                tab,
                videos,
            });
        }
        self.orders
            .sort_by(|a, b| (&a.source, a.tab).cmp(&(&b.source, b.tab)));
    }
}

/// Contents of `item.json`. The owner is absent because only the containing channel defines it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    format: ItemFormat,
    id: ItemId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<Published>,
    /// The broadcast's actual start, which [`Self::keep_started`] sets once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started: Option<Timestamp>,
    /// Whole seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    /// Every distinct URL observed, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thumbnails: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<SourceId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    representative: Option<VersionId>,
    /// Present only on a live item, which settles once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<Live>,
    /// Discarded versions, in `trash/` until they are restored or deleted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    trash: Vec<Trashed>,
    /// Files in the item folder other than media and records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<Attachment>,
    /// The local files that versions were copied from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<ImportedFile>,
    /// The versions saved from YouTube.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    downloads: Vec<Download>,
}

impl Item {
    pub fn new(title: impl Into<String>, source: Option<SourceId>) -> Self {
        Self {
            format: ItemFormat::FIRST,
            id: ItemId::generate(),
            title: title.into(),
            description: None,
            published: None,
            started: None,
            duration: None,
            thumbnails: Vec::new(),
            discovered: None,
            source,
            versions: Vec::new(),
            representative: None,
            live: None,
            trash: Vec::new(),
            attachments: Vec::new(),
            imports: Vec::new(),
            downloads: Vec::new(),
        }
    }

    pub fn id(&self) -> ItemId {
        self.id
    }

    pub fn source(&self) -> Option<&SourceId> {
        self.source.as_ref()
    }

    /// The YouTube video the item came from.
    pub fn youtube_source(&self) -> Option<&SourceId> {
        self.source()
            .filter(|source| source.provider == Provider::Youtube)
    }

    /// Empty for an item known only by its metadata.
    pub fn versions(&self) -> &[Version] {
        &self.versions
    }

    pub fn representative(&self) -> Option<&Version> {
        let id = self.representative?;
        self.versions.iter().find(|version| version.id == id)
    }

    /// Makes a listed version other than an excerpt the representative. Returns whether it did.
    #[must_use]
    pub fn set_representative(&mut self, id: VersionId) -> bool {
        let eligible = self
            .versions
            .iter()
            .any(|version| version.id == id && version.origin != Origin::Excerpt);
        if eligible {
            self.representative = Some(id);
        }
        eligible
    }

    /// Leaves the item without a representative, which it may only be saved with when every
    /// version is discarded.
    pub fn clear_representative(&mut self) {
        self.representative = None;
    }

    /// Replaces a listed version's map to broadcast time. Returns whether the version is listed.
    #[must_use]
    pub fn set_map(&mut self, id: VersionId, map: Vec<Span>) -> bool {
        match self.versions.iter_mut().find(|version| version.id == id) {
            Some(version) => {
                version.map = map;
                true
            }
            None => false,
        }
    }

    /// Names the listed version's file as `saved` does.
    pub(super) fn set_file(&mut self, saved: &Version) {
        if let Some(version) = self.versions.iter_mut().find(|v| v.id == saved.id) {
            version.file.clone_from(&saved.file);
        }
    }

    /// Versions that a discard moved toward `trash/`, oldest first.
    pub fn trash(&self) -> &[Trashed] {
        &self.trash
    }

    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }

    /// Replaces how Fermata fetched the listed `live_chat` attachment `file`. Returns whether it
    /// is listed.
    #[must_use]
    pub fn set_chat(&mut self, file: &str, chat: ChatSource) -> bool {
        match (self.attachments.iter_mut()).find(|attachment| {
            attachment.file == file && attachment.kind == AttachmentKind::LiveChat
        }) {
            Some(attachment) => {
                attachment.chat = Some(chat);
                true
            }
            None => false,
        }
    }

    pub fn downloads(&self) -> &[Download] {
        &self.downloads
    }

    /// The broadcast's actual start.
    pub fn started(&self) -> Option<Timestamp> {
        self.started
    }

    /// Keeps `at` as the broadcast's actual start unless the record holds one, which stays.
    /// Returns the start the record holds.
    pub fn keep_started(&mut self, at: Timestamp) -> Timestamp {
        *self.started.get_or_insert(at)
    }

    /// The first version becomes the representative. Later ones never replace it.
    pub(super) fn add_version(&mut self, version: &Version) {
        if !self.versions.iter().any(|listed| listed.id == version.id) {
            self.versions.push(version.clone());
        }
        self.representative.get_or_insert(version.id);
    }

    /// Moves a listed version to [`Self::trash`]. A version already there stays as it is.
    pub(super) fn discard(
        &mut self,
        id: VersionId,
        reason: Reason,
        at: Timestamp,
    ) -> Result<(), DiscardError> {
        if self.trash.iter().any(|trashed| trashed.version.id == id) {
            return Ok(());
        }
        let index = self
            .versions
            .iter()
            .position(|version| version.id == id)
            .ok_or(DiscardError::Unknown)?;
        if self.representative == Some(id) {
            return Err(DiscardError::Representative);
        }
        if reason != Reason::Requested && !self.versions[index].origin.is_live() {
            return Err(DiscardError::Protected);
        }
        let version = self.versions.remove(index);
        self.trash.push(Trashed {
            version,
            reason,
            at,
        });
        Ok(())
    }

    /// Lists a trashed version again. The representative stays unless the item had none.
    pub(super) fn restore(&mut self, id: VersionId) -> bool {
        let Some(index) = self.trash.iter().position(|t| t.version.id == id) else {
            return false;
        };
        let version = self.trash.remove(index).version;
        self.add_version(&version);
        true
    }

    /// Forgets a trashed version whose file is deleted, with the import or download it came from.
    pub(super) fn forget(&mut self, id: VersionId) -> bool {
        let before = self.trash.len();
        self.trash.retain(|trashed| trashed.version.id != id);
        self.imports.retain(|import| import.version != id);
        self.downloads.retain(|download| download.version != id);
        self.trash.len() != before
    }

    pub(super) fn remove_attachment(&mut self, at: usize) {
        self.attachments.remove(at);
    }

    pub(super) fn set_attachment(&mut self, at: usize, attachment: Attachment) {
        self.attachments[at] = attachment;
    }

    pub(super) fn add_attachment(&mut self, attachment: &Attachment) {
        if !self.attachments.contains(attachment) {
            self.attachments.push(attachment.clone());
        }
    }

    /// Records where a version came from, once per version.
    pub(super) fn add_download(&mut self, download: Download) {
        if !self.downloads.iter().any(|d| d.version == download.version) {
            self.downloads.push(download);
        }
    }
}

/// When the provider published an item, only as precisely as a source stated it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "precision", rename_all = "lowercase", deny_unknown_fields)]
pub enum Published {
    /// RFC 3339 in UTC, such as `2023-11-14T22:13:20Z`.
    Exact {
        #[cfg_attr(feature = "specta", specta(type = String))]
        at: Timestamp,
    },
    /// A calendar day without a time, such as yt-dlp's `upload_date`, written `2023-11-14`.
    Day {
        #[cfg_attr(feature = "specta", specta(type = String))]
        on: Date,
    },
    /// Relative text such as `3 weeks ago`, read at `observed`.
    Approximate {
        ago: u32,
        unit: TimeUnit,
        #[cfg_attr(feature = "specta", specta(type = String))]
        observed: Timestamp,
    },
}

/// Ordered from finest to coarsest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum TimeUnit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Precision {
    Approximate(std::cmp::Reverse<TimeUnit>),
    Day,
    Exact,
}

impl Published {
    pub(crate) fn precision(&self) -> Precision {
        match self {
            Self::Exact { .. } => Precision::Exact,
            Self::Day { .. } => Precision::Day,
            Self::Approximate { unit, .. } => Precision::Approximate(std::cmp::Reverse(*unit)),
        }
    }
}

/// A file kept beside `item.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    /// Name in the item folder.
    pub file: String,
    pub kind: AttachmentKind,
    /// How Fermata fetched a `live_chat` attachment itself. Absent on chat from yt-dlp or an
    /// import, whose view is unknown, and on every other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<ChatSource>,
}

/// A chat file that Fermata fetched. A replay is always complete.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatSource {
    pub mode: ChatMode,
    pub view: ChatView,
    /// When the last page of a replay arrived, or when a realtime collection last saved the item,
    /// in UTC.
    pub at: Timestamp,
    /// Broadcast-time ranges that a realtime collection may have missed, ascending without
    /// overlap. Only realtime chat has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<Gap>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatMode {
    /// Fetched after the broadcast ended.
    Replay,
    /// Collected while the broadcast ran.
    Realtime,
}

/// A range of the broadcast clock, in seconds since the stream's actual start.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    pub from: f64,
    pub to: f64,
}

impl Gap {
    fn is_valid_list(gaps: &[Self]) -> bool {
        let mut end = f64::NEG_INFINITY;
        gaps.iter().all(|gap| {
            let valid = gap.from.is_finite() && gap.to.is_finite() && gap.from >= end;
            end = gap.to;
            valid && gap.to > gap.from
        })
    }
}

impl ChatSource {
    fn is_valid(&self) -> bool {
        Gap::is_valid_list(&self.gaps) && (self.gaps.is_empty() || self.mode == ChatMode::Realtime)
    }
}

/// Which chat view YouTube served.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatView {
    /// Every message YouTube still serves.
    Full,
    /// YouTube's filtered Top chat.
    Top,
}

impl Attachment {
    /// A plain file name that cannot replace a record, a media version, or the history folder.
    pub fn is_valid_name(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        let reserved = [
            Item::FILE,
            Channel::FILE,
            Marker::FILE,
            super::UserWork::FILE,
            super::music::Setlist::FILE,
            super::music::SetlistSources::FILE,
            super::GeneratedTranscript::FILE,
            super::TranscriptEdits::FILE,
            super::summary::Summary::FILE,
            "history",
        ];
        !name.is_empty()
            && name.len() <= 255
            && !name.starts_with('.')
            && !name.ends_with(['.', ' '])
            && !lower.ends_with(".tmp")
            && !lower.ends_with(".mkv")
            && !lower.ends_with(".mka")
            && !reserved.contains(&lower.as_str())
            && !name
                .chars()
                .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    }
}

/// What an attachment holds. Named after yt-dlp's output files.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AttachmentKind {
    /// A provider's metadata as yt-dlp wrote it, kept unchanged.
    Info,
    Description,
    Thumbnail,
    /// Subtitles or lyrics, with the language from the file name when it had one.
    Subtitles(Option<String>),
    /// YouTube's automatic captions in the original language.
    AutomaticCaptions(String),
    /// One served chat action per line, as yt-dlp writes `live_chat.json`.
    LiveChat,
    Annotations,
}

/// The local file that a version was copied from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedFile {
    pub version: VersionId,
    /// File name without its folder.
    pub name: String,
    pub size: u64,
    /// Lowercase hex.
    pub sha256: String,
}

/// A version that yt-dlp saved from YouTube.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub version: VersionId,
    /// yt-dlp format IDs joined by `+`, such as `137+251`.
    pub formats: String,
    /// Bytes of the saved file.
    pub size: u64,
    /// Lowercase hex SHA-256 of the saved file.
    pub sha256: String,
    /// When the save completed, in UTC.
    pub at: Timestamp,
}

/// Whether `value` is a SHA-256 digest in lowercase hex.
pub(crate) fn is_sha256(value: &str) -> bool {
    value.len() == 64 && (value.bytes()).all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Download {
    fn is_valid(&self) -> bool {
        !self.formats.is_empty() && is_sha256(&self.sha256)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Version {
    pub id: VersionId,
    /// Set once, at its save. A version in the trash keeps it for a restore.
    file: String,
    pub kind: MediaKind,
    pub origin: Origin,
    /// Where this version's time falls on its item's clock, as [`Item::clock_map`] reads it.
    /// Ascending by `at` without overlap. Empty until something measures it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub map: Vec<Span>,
    /// On an excerpt, what the representative lacks over the excerpt's broadcast range, which
    /// says how a player splices it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defect: Option<DefectKind>,
}

/// What a version lacks against another over a broadcast range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefectKind {
    /// It starts after the other's first audible sound.
    MissingStart,
    /// It ends before the other's last audible sound.
    MissingEnd,
    /// It skips sound the other holds.
    Cut,
    /// It holds this range elsewhere in its time, out of broadcast order.
    Reorder,
    /// It is silent here, or far quieter, while the other is audible.
    Silence,
    /// It holds different sound here.
    Mismatch,
}

impl Version {
    pub(super) fn new(kind: MediaKind, origin: Origin) -> Self {
        let id = VersionId::generate();
        Self {
            id,
            file: id_name(id, kind),
            kind,
            origin,
            map: Vec::new(),
            defect: None,
        }
    }

    /// Media path relative to the item folder.
    pub fn file_name(&self) -> &str {
        &self.file
    }

    pub(super) fn set_file(&mut self, file: String) {
        self.file = file;
    }

    /// Name in `staging/` and `trash/`, which hold files of every item.
    pub fn id_name(&self) -> String {
        id_name(self.id, self.kind)
    }

    /// Whether `file` is a plain name with the kind's extension.
    fn names_media(&self) -> bool {
        self.file
            .strip_suffix(self.kind.extension())
            .and_then(|name| name.strip_suffix('.'))
            .is_some_and(|stem| {
                let forbidden = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
                !stem.is_empty() && !stem.contains(forbidden)
            })
    }
}

fn id_name(id: VersionId, kind: MediaKind) -> String {
    format!("{id}.{}", kind.extension())
}

/// How a version was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Recorded while the broadcast was live.
    Recording,
    /// Saved from the replay YouTube serves right after a broadcast ends.
    PostLive,
    /// Saved from a broadcast's processed archive.
    Vod,
    /// Ranges cut from another version of the same broadcast.
    Excerpt,
    /// Saved from YouTube by the person, or by a rule, as a whole file.
    Download,
    /// Copied from a local file.
    Import,
}

impl Origin {
    /// Only a live item has these, and only these can be discarded without the person asking.
    pub fn is_live(self) -> bool {
        matches!(
            self,
            Self::Recording | Self::PostLive | Self::Vod | Self::Excerpt
        )
    }
}

/// `length` seconds of a version starting at its second `at` hold its item's clock from second
/// `broadcast`: on a live item counted from the stream's actual start, and on any other item in
/// the first representative's own time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub at: f64,
    pub broadcast: f64,
    pub length: f64,
    /// Nothing measured where this span falls, as when an alignment extrapolates past the sound
    /// it matched or a recording falls back to the wall clock. A player splices nothing here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
}

impl Span {
    pub(crate) fn is_valid_map(map: &[Self]) -> bool {
        let mut end = 0.0;
        map.iter().all(|span| {
            let valid = span.broadcast.is_finite()
                && span.at.is_finite()
                && span.length.is_finite()
                && span.at >= end
                && span.length > 0.0;
            end = span.at + span.length;
            valid
        })
    }
}

/// Where a live item stands with its versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Live {
    /// A later version may still replace or discard a version.
    Provisional,
    /// Its versions are final, and work that waits on them may start.
    Settled,
}

/// A discarded version. Its file is in `trash/` or, after an interrupted discard or restore,
/// still in the item folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trashed {
    pub version: Version,
    pub reason: Reason,
    /// When the discard was saved, in UTC. The file is deleted 7 days later.
    pub at: Timestamp,
}

/// Why a version was discarded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Another version proved to hold all of its content.
    Covered,
    /// Excerpts kept the ranges that only it held.
    Excerpted,
    /// The person discarded it.
    Requested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiscardError {
    Unknown,
    Representative,
    /// Only [`Reason::Requested`] discards a version that is not from a live capture.
    Protected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub(super) struct Format;

impl TryFrom<u32> for Format {
    type Error = String;

    fn try_from(format: u32) -> Result<Self, String> {
        match format {
            1 => Ok(Self),
            other => Err(format!("unsupported record format {other}")),
        }
    }
}

impl From<Format> for u32 {
    fn from(_: Format) -> Self {
        1
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("written by a newer version of Fermata, in record format {0}")]
    Newer(u64),
    #[error("unknown record format {0}")]
    UnknownFormat(u64),
    #[error("unknown publication unit requires zero count")]
    UnknownCount,
    #[error("a chat picture without a name or a valid file name")]
    ChatPictures,
    #[error("duplicate channel source")]
    DuplicateSource,
    #[error("invalid channel tab order")]
    TabOrder,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("media versions, their maps, the trash, or the representative are inconsistent")]
    Versions,
    #[error("attachment names are invalid or repeated, or chat details are on a non-chat file")]
    Attachments,
    #[error(
        "a post has an inconsistent format, an empty ID, an invalid image name, an invalid poll, or a nested repost"
    )]
    Post,
    #[error(
        "a playlist has an empty ID, a repeated or empty entry, or a removal after its last read"
    )]
    Playlist,
    #[error("a download is invalid, repeated, or names no version")]
    Downloads,
    #[error("a tag is blank, padded, or repeated, or a clip is repeated or has no length")]
    UserWork,
    #[error("invalid setlist snapshot, stamp or source state")]
    SetlistSources,
    #[error("invalid setlist choice, correction or authored list")]
    Setlist,
    #[error("a user song needs a title and artist")]
    UserSong,
    #[error(
        "an item is listed twice, or the times items were added do not match the items or the format"
    )]
    Collection,
    #[error("a transcript time, span, segment, model or run time is invalid")]
    Transcript,
    #[error("invalid summary: {0}")]
    Summary(String),
}

/// A JSON file that holds a permanent ID.
pub(crate) trait Record: Serialize + DeserializeOwned {
    type Id: Copy + Eq + Ord;
    /// The newest `format` this build reads.
    const FORMAT: u64 = 1;
    const MIN_FORMAT: u64 = 0;
    /// Whether [`parse`] may read the JSON straight into the type. Only where that accepts
    /// nothing that a [`serde_json::Value`] in between would refuse or read as another value.
    const DIRECT: bool = true;

    fn id(&self) -> Self::Id;

    fn validate(&self) -> Result<(), RecordError> {
        Ok(())
    }

    /// Fills fields that older records of the same format leave out.
    fn upgrade(_record: &mut serde_json::Value) {}
}

/// A record with a fixed name in the folder whose permanent ID it holds.
pub(super) trait FolderRecord: Record {
    const FILE: &str;
    /// Where replaced records go, relative to the folder.
    const HISTORY: &str = "history";
}

impl FolderRecord for Marker {
    const FILE: &str = "archive.json";
}

impl FolderRecord for Channel {
    const FILE: &str = "channel.json";
}

impl FolderRecord for Item {
    const FILE: &str = "item.json";
}

impl Record for Marker {
    type Id = ArchiveId;
    /// Format 1 named every folder and media file by an ID.
    const FORMAT: u64 = 2;
    const MIN_FORMAT: u64 = 2;

    fn id(&self) -> ArchiveId {
        self.id
    }

    /// `format` is a plain number here, so nothing else refuses another one.
    fn validate(&self) -> Result<(), RecordError> {
        match self.format {
            Self::FORMAT => Ok(()),
            newer @ Self::FORMAT.. => Err(RecordError::Newer(newer)),
            unknown => Err(RecordError::UnknownFormat(unknown)),
        }
    }
}

impl Record for Channel {
    type Id = ChannelId;

    fn validate(&self) -> Result<(), RecordError> {
        let mut sources = BTreeSet::new();
        if self.sources.iter().any(|source| !sources.insert(source)) {
            return Err(RecordError::DuplicateSource);
        }
        let mut tabs = BTreeSet::new();
        for order in &self.orders {
            let mut ids = BTreeSet::new();
            if !self.sources.contains(&order.source)
                || !tabs.insert((&order.source, order.tab))
                || order.videos.is_empty()
                || order
                    .videos
                    .iter()
                    .any(|id| id.is_empty() || !ids.insert(id))
            {
                return Err(RecordError::TabOrder);
            }
        }
        Ok(())
    }

    fn id(&self) -> ChannelId {
        self.id
    }
}

impl Record for Item {
    type Id = ItemId;
    const FORMAT: u64 = ItemFormat::CLOCK.0 as u64;

    fn id(&self) -> ItemId {
        self.id
    }

    /// Records saved before versions had an origin list imported versions under `imports`, and
    /// every other version came from a download.
    fn upgrade(record: &mut serde_json::Value) {
        use serde_json::Value;

        let imported: Vec<Value> = record
            .get("imports")
            .and_then(Value::as_array)
            .map(|imports| imports.iter().filter_map(|i| i.get("version")).cloned())
            .into_iter()
            .flatten()
            .collect();
        let Some(versions) = record.get_mut("versions").and_then(Value::as_array_mut) else {
            return;
        };
        for version in versions.iter_mut().filter_map(Value::as_object_mut) {
            if !version.contains_key("origin") {
                let id = version.get("id");
                let origin = if id.is_some_and(|id| imported.contains(id)) {
                    "import"
                } else {
                    "download"
                };
                version.insert("origin".into(), origin.into());
            }
        }
    }

    fn validate(&self) -> Result<(), RecordError> {
        if matches!(
            self.published,
            Some(Published::Approximate {
                unit: TimeUnit::Unknown,
                ago: 1..,
                ..
            })
        ) {
            return Err(RecordError::UnknownCount);
        }
        let representative_valid = match self.representative() {
            Some(version) => version.origin != Origin::Excerpt,
            None => self.representative.is_none() && self.versions.is_empty(),
        };
        let mut known = BTreeSet::new();
        let mut files = BTreeSet::new();
        let consistent = (self.versions.iter())
            .chain(self.trash.iter().map(|trashed| &trashed.version))
            .all(|version| {
                known.insert(version.id)
                    && version.names_media()
                    && files.insert(super::names::folded(&version.file))
                    && Span::is_valid_map(&version.map)
                    && match version.defect {
                        None => true,
                        // An excerpt never fills a reorder, which the representative holds.
                        Some(defect) => {
                            version.origin == Origin::Excerpt && defect != DefectKind::Reorder
                        }
                    }
                    && (self.live.is_some()
                        || (!version.origin.is_live()
                            && (version.map.is_empty() || self.format >= ItemFormat::CLOCK)))
            });
        let asked = self
            .trash
            .iter()
            .all(|trashed| trashed.reason == Reason::Requested || trashed.version.origin.is_live());
        if !consistent || !representative_valid || !asked {
            return Err(RecordError::Versions);
        }
        let mut downloaded = BTreeSet::new();
        if !self.downloads.iter().all(|download| {
            download.is_valid()
                && known.contains(&download.version)
                && downloaded.insert(download.version)
        }) {
            return Err(RecordError::Downloads);
        }
        let names: BTreeSet<_> = self
            .attachments
            .iter()
            .map(|a| a.file.to_ascii_lowercase())
            .collect();
        let valid = names.iter().all(|name| Attachment::is_valid_name(name))
            && self.attachments.iter().all(|attachment| {
                attachment.chat.as_ref().is_none_or(|chat| {
                    attachment.kind == AttachmentKind::LiveChat && chat.is_valid()
                })
            });
        if valid && names.len() == self.attachments.len() {
            Ok(())
        } else {
            Err(RecordError::Attachments)
        }
    }
}

/// Reads a record straight into its type. One that fails there goes through a JSON value, which
/// tells another format apart, upgrades an older record, and words every error.
pub(super) fn parse<R: Record>(bytes: &[u8]) -> Result<R, RecordError> {
    if R::DIRECT
        && let Ok(record) = serde_json::from_slice::<R>(bytes)
        && record.validate().is_ok()
    {
        return Ok(record);
    }
    parse_value(bytes)
}

/// What [`parse`] does without the short way.
pub(super) fn parse_value<R: Record>(bytes: &[u8]) -> Result<R, RecordError> {
    let mut value: serde_json::Value = serde_json::from_slice(bytes)?;
    if let Some(format) = value.get("format").and_then(serde_json::Value::as_u64) {
        if format < R::MIN_FORMAT {
            return Err(RecordError::UnknownFormat(format));
        }
        if format > R::FORMAT {
            return Err(RecordError::Newer(format));
        }
    }
    R::upgrade(&mut value);
    let record: R = serde_json::from_value(value)?;
    record.validate()?;
    Ok(record)
}

pub(super) fn serialize<R: Record>(record: &R) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(record).expect("records have string keys");
    bytes.push(b'\n');
    bytes
}
