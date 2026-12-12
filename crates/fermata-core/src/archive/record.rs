use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::MediaKind;

macro_rules! permanent_ids {
    ($($name:ident)*) => {$(
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            pub(super) fn generate() -> Self {
                Self(Uuid::new_v4())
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

/// Contents of `channel.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    format: Format,
    id: ChannelId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sources: Vec<SourceId>,
}

impl Channel {
    pub fn new(name: impl Into<String>, sources: Vec<SourceId>) -> Self {
        Self {
            format: Format,
            id: ChannelId::generate(),
            name: name.into(),
            sources,
        }
    }

    pub fn id(&self) -> ChannelId {
        self.id
    }

    pub fn sources(&self) -> &[SourceId] {
        &self.sources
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
    source: Option<SourceId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    representative: Option<VersionId>,
}

impl Item {
    pub fn new(title: impl Into<String>, source: Option<SourceId>) -> Self {
        Self {
            format: Format,
            id: ItemId::generate(),
            title: title.into(),
            source,
            versions: Vec::new(),
            representative: None,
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

    pub fn representative(&self) -> Option<VersionId> {
        self.representative
    }

    /// The first version becomes the representative. Later ones never replace it.
    pub(super) fn add_version(&mut self, version: Version) {
        if !self.versions.contains(&version) {
            self.versions.push(version);
        }
        self.representative.get_or_insert(version.id);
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
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("media versions and the representative are inconsistent")]
    Versions,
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
        let ids: BTreeSet<_> = self.versions.iter().map(|version| version.id).collect();
        let representative_exists = match self.representative {
            Some(id) => ids.contains(&id),
            None => ids.is_empty(),
        };
        if ids.len() == self.versions.len() && representative_exists {
            Ok(())
        } else {
            Err(RecordError::Versions)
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
