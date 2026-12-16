use std::collections::BTreeSet;
use std::fmt;

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::MediaKind;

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

permanent_ids! { ArchiveId ChannelId ItemId VersionId }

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
    format: Format,
    pub(super) id: ArchiveId,
}

impl Marker {
    pub(super) fn new() -> Self {
        Self {
            format: Format,
            id: ArchiveId::generate(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    format: Format,
    id: ItemId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<Published>,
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
            format: Format,
            id: ItemId::generate(),
            title: title.into(),
            description: None,
            published: None,
            duration: None,
            thumbnails: Vec::new(),
            discovered: None,
            source,
            versions: Vec::new(),
            representative: None,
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

    /// Empty for an item known only by its metadata.
    pub fn versions(&self) -> &[Version] {
        &self.versions
    }

    pub fn representative(&self) -> Option<Version> {
        let id = self.representative?;
        self.versions
            .iter()
            .copied()
            .find(|version| version.id == id)
    }

    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }

    pub fn downloads(&self) -> &[Download] {
        &self.downloads
    }

    /// The first version becomes the representative. Later ones never replace it.
    pub(super) fn add_version(&mut self, version: Version) {
        if !self.versions.contains(&version) {
            self.versions.push(version);
        }
        self.representative.get_or_insert(version.id);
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

/// A chat file that Fermata fetched, which is always complete.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatSource {
    pub mode: ChatMode,
    pub view: ChatView,
    /// When the last page arrived, in UTC.
    pub at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatMode {
    /// Fetched after the broadcast ended.
    Replay,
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
        let reserved = [Item::FILE, Channel::FILE, Marker::FILE, "history"];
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

impl Download {
    fn is_valid(&self) -> bool {
        !self.formats.is_empty()
            && self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Version {
    pub id: VersionId,
    pub kind: MediaKind,
}

impl Version {
    /// Media path relative to the item folder.
    pub fn file_name(self) -> String {
        format!("{}.{}", self.id, self.kind.extension())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
struct Format;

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
    #[error("unknown publication unit requires zero count")]
    UnknownCount,
    #[error("duplicate channel source")]
    DuplicateSource,
    #[error("invalid channel tab order")]
    TabOrder,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("media versions and the representative are inconsistent")]
    Versions,
    #[error("attachment names are invalid or repeated, or chat details are on a non-chat file")]
    Attachments,
    #[error("a download is invalid, repeated, or names no version")]
    Downloads,
}

/// A JSON file that holds the permanent ID of its folder.
pub(super) trait Record: Serialize + DeserializeOwned {
    type Id: Copy + Eq + Ord;
    const FILE: &str;

    fn id(&self) -> Self::Id;

    fn validate(&self) -> Result<(), RecordError> {
        Ok(())
    }
}

impl Record for Marker {
    type Id = ArchiveId;
    const FILE: &str = "archive.json";

    fn id(&self) -> ArchiveId {
        self.id
    }
}

impl Record for Channel {
    type Id = ChannelId;
    const FILE: &str = "channel.json";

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
    const FILE: &str = "item.json";

    fn id(&self) -> ItemId {
        self.id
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
        let ids: BTreeSet<_> = self.versions.iter().map(|version| version.id).collect();
        let representative_exists = match self.representative {
            Some(id) => ids.contains(&id),
            None => ids.is_empty(),
        };
        if ids.len() != self.versions.len() || !representative_exists {
            return Err(RecordError::Versions);
        }
        let mut downloaded = BTreeSet::new();
        if !self.downloads.iter().all(|download| {
            download.is_valid()
                && ids.contains(&download.version)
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
                attachment.chat.is_none() || attachment.kind == AttachmentKind::LiveChat
            });
        if valid && names.len() == self.attachments.len() {
            Ok(())
        } else {
            Err(RecordError::Attachments)
        }
    }
}

pub(super) fn parse<R: Record>(bytes: &[u8]) -> Result<R, RecordError> {
    let record: R = serde_json::from_slice(bytes)?;
    record.validate()?;
    Ok(record)
}

pub(super) fn serialize<R: Record>(record: &R) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(record).expect("records have string keys");
    bytes.push(b'\n');
    bytes
}
