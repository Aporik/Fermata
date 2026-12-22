mod home;
mod image;
mod infos;
pub mod lookup;
mod removal;
mod tab;
#[cfg(test)]
mod tests;
pub mod url;

pub use home::{Airing, Home, HomeItem, HomeList, airings, home, home_list};
pub use image::{detect_image_mime, fetch_youtube_image, url_cache_key};
pub use infos::read_infos;
pub use lookup::{
    HttpLookup, LookupError, LookupRequest, LookupTransport, ResolvedChannel, find_channels,
};
pub use removal::{Removed, remove_channel};
pub use tab::{Listed, kind_of};
pub use url::{ChannelInput, parse_channel_input};

use crate::archive::{
    self, Archive, AttachmentKind, Channel, ChannelId, Item, ItemEntry, ItemId, Provider,
    Published, SourceId, Tab,
};
use crate::index::{self, ItemFacts, Workspace};
use crate::library::MediaState;
use crate::queue::{Origin, Purpose, State};
use crate::tags::Tags;
use jiff::Timestamp;
use std::collections::BTreeMap;
use std::fmt;

pub fn now() -> Timestamp {
    Timestamp::now()
}

#[derive(Debug)]
pub enum ChannelError {
    EmptyName,
    DuplicateSource {
        source: SourceId,
        owner: ChannelId,
        owner_name: String,
    },
    AlreadyLinked {
        source: SourceId,
    },
    NotFound(ChannelId),
    Archive(archive::Error),
    Index(index::Error),
    Lookup(LookupError),
}

impl fmt::Display for ChannelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => f.write_str("Enter a channel name"),
            Self::DuplicateSource {
                source, owner_name, ..
            } => write!(f, "{} already belongs to {owner_name}", source.id),
            Self::AlreadyLinked { source } => write!(f, "{} is already linked", source.id),
            Self::NotFound(id) => write!(f, "Channel {id} not found"),
            Self::Archive(e) => e.fmt(f),
            Self::Index(e) => e.fmt(f),
            Self::Lookup(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ChannelError {}
impl From<archive::Error> for ChannelError {
    fn from(e: archive::Error) -> Self {
        Self::Archive(e)
    }
}
impl From<index::Error> for ChannelError {
    fn from(e: index::Error) -> Self {
        Self::Index(e)
    }
}
impl From<LookupError> for ChannelError {
    fn from(e: LookupError) -> Self {
        Self::Lookup(e)
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelSummary {
    pub id: ChannelId,
    pub name: String,
    pub sources: Vec<SourceId>,
    pub subscribed: bool,
    /// Names the profile image that the channel has, and changes with it.
    pub avatar: Option<String>,
    /// Without what the person hid, as `saved_count` is.
    pub item_count: u32,
    pub saved_count: u32,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelDetail {
    pub id: ChannelId,
    pub name: String,
    pub sources: Vec<SourceId>,
    pub subscribed: bool,
    pub items: Vec<ChannelItemView>,
    /// The tags of each item that has any, built-in ones by their keys, then the person's own.
    pub tags: BTreeMap<ItemId, Vec<String>>,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelItemView {
    pub id: ItemId,
    pub title: String,
    /// A broadcast's actual or scheduled start when the Workspace knows one, else the publication
    /// date. The item sorts by it.
    pub published: Option<Published>,
    pub duration_seconds: Option<u32>,
    pub source: Option<SourceId>,
    pub has_media: bool,
    /// The representative version's file is missing.
    pub missing_media: bool,
    pub has_thumbnail: bool,
    /// The stream's state as the last tab listing showed it.
    pub airing: Option<Airing>,
    /// The channel's tab that the item belongs to, as [`Listed::kind`] says.
    pub tab: Tab,
    /// YouTube shows it to members only.
    pub members: bool,
    /// The channel made it with other channels.
    pub collaboration: bool,
    /// The percentage watched, while the next play resumes there.
    pub watched: Option<u8>,
}

fn name(display_name: &str) -> Result<&str, ChannelError> {
    let name = display_name.trim();
    if name.is_empty() {
        return Err(ChannelError::EmptyName);
    }
    Ok(name)
}

fn channel(archive: &Archive, id: ChannelId) -> Result<&Channel, ChannelError> {
    archive
        .catalog()
        .channels
        .get(&id)
        .map(|entry| &entry.record)
        .ok_or(ChannelError::NotFound(id))
}

fn avatar(archive: &Archive, id: ChannelId) -> Option<String> {
    let entry = archive.catalog().channels.get(&id)?;
    Some(entry.avatar.as_ref()?.stamp.clone())
}

fn check_source(archive: &Archive, source: &SourceId) -> Result<(), ChannelError> {
    if source.provider != Provider::Youtube || !url::is_channel_id(&source.id) {
        return Err(LookupError::InvalidInput.into());
    }
    if let Some(owner) = archive.catalog().channel_by_source(source) {
        return Err(ChannelError::DuplicateSource {
            source: source.clone(),
            owner,
            owner_name: archive
                .catalog()
                .channels
                .get(&owner)
                .map_or_else(|| owner.to_string(), |entry| entry.record.name.clone()),
        });
    }
    Ok(())
}

/// Subscribes `id` unless it is. Its sources start over as if first registered, so nothing that
/// they published while Fermata did not look counts as new, and a batch takes again what a rule or
/// batch had queued and [`remove_channel`] cancelled.
fn subscribe(
    archive: &Archive,
    workspace: &mut Workspace,
    id: ChannelId,
    now: Timestamp,
) -> Result<(), ChannelError> {
    if !workspace.is_subscribed(id)? {
        for source in channel(archive, id)?.sources() {
            workspace.restart_source(source, now)?;
        }
        let items = &archive.catalog().items;
        for job in workspace.jobs_in(&[State::Cancelled])? {
            if matches!(job.purpose, Purpose::Media | Purpose::Record)
                && job.origin != Origin::User
                && (items.get(&job.item)).is_some_and(|item| item.owner == id)
            {
                workspace.delete_job(job.id)?;
            }
        }
        workspace.subscribe(id, now)?;
    }
    Ok(())
}

/// Registers the channel of `source` under `display_name`. One that Fermata kept without a
/// subscription, as after [`remove_channel`] or for an uploader, is registered as it is.
pub fn register_youtube_channel(
    archive: &mut Archive,
    workspace: &mut Workspace,
    source: SourceId,
    display_name: &str,
    now: Timestamp,
) -> Result<ChannelId, ChannelError> {
    let name = name(display_name)?;
    if let Some(owner) = archive.catalog().channel_by_source(&source)
        && !workspace.is_subscribed(owner)?
    {
        if channel(archive, owner)?.name != name {
            rename_channel(archive, workspace, owner, name)?;
        }
        subscribe(archive, workspace, owner, now)?;
        return Ok(owner);
    }
    check_source(archive, &source)?;
    workspace.watch_source(&source, now)?;
    let record = Channel::new(name, vec![source]);
    let _saved = archive.create_channel(&record, workspace)?;
    workspace.subscribe(record.id(), now)?;
    Ok(record.id())
}

pub fn register_local_channel(
    archive: &mut Archive,
    workspace: &mut Workspace,
    display_name: &str,
) -> Result<ChannelId, ChannelError> {
    let record = Channel::new(name(display_name)?, vec![]);
    let _saved = archive.create_channel(&record, workspace)?;
    Ok(record.id())
}

pub fn rename_channel(
    archive: &mut Archive,
    workspace: &mut Workspace,
    id: ChannelId,
    display_name: &str,
) -> Result<(), ChannelError> {
    let name = name(display_name)?;
    channel(archive, id)?;
    let _saved = archive.update_channel(id, workspace, |record| record.name = name.into())?;
    Ok(())
}

pub fn link_youtube_source(
    archive: &mut Archive,
    workspace: &mut Workspace,
    id: ChannelId,
    source: SourceId,
    now: Timestamp,
) -> Result<(), ChannelError> {
    if channel(archive, id)?.sources().contains(&source) {
        return Err(ChannelError::AlreadyLinked { source });
    }
    check_source(archive, &source)?;
    workspace.watch_source(&source, now)?;
    let _saved = archive.link_channel_source(id, source, workspace)?;
    subscribe(archive, workspace, id, now)
}

/// Every item that the person did not hide.
fn listed(archive: &Archive) -> impl Iterator<Item = &ItemEntry> {
    let catalog = archive.catalog();
    (catalog.items.values()).filter(|entry| !catalog.is_hidden(entry.record.id()))
}

pub fn channel_summary(
    archive: &Archive,
    workspace: &Workspace,
    id: ChannelId,
) -> Result<ChannelSummary, ChannelError> {
    let record = channel(archive, id)?;
    let mut summary = ChannelSummary {
        id,
        name: record.name.clone(),
        sources: record.sources().to_vec(),
        subscribed: workspace.is_subscribed(id)?,
        avatar: avatar(archive, id),
        item_count: 0,
        saved_count: 0,
    };
    for entry in listed(archive).filter(|entry| entry.owner == id) {
        summary.item_count += 1;
        summary.saved_count += u32::from(!entry.record.versions().is_empty());
    }
    Ok(summary)
}

pub fn list_channels(
    archive: &Archive,
    workspace: &Workspace,
) -> Result<Vec<ChannelSummary>, ChannelError> {
    let subscribed = workspace.subscribed_channels()?;
    let mut counts = BTreeMap::new();
    for entry in listed(archive) {
        let (total, saved) = counts.entry(entry.owner).or_insert((0, 0));
        *total += 1;
        *saved += u32::from(!entry.record.versions().is_empty());
    }
    let mut summaries = Vec::new();
    for (&id, entry) in &archive.catalog().channels {
        let (item_count, saved_count) = counts.get(&id).copied().unwrap_or_default();
        summaries.push(ChannelSummary {
            id,
            name: entry.record.name.clone(),
            sources: entry.record.sources().to_vec(),
            subscribed: subscribed.contains(&id),
            avatar: avatar(archive, id),
            item_count,
            saved_count,
        });
    }
    summaries.sort_by_cached_key(|c| (c.name.to_lowercase(), c.name.clone(), c.id));
    Ok(summaries)
}

pub fn channel_detail(
    archive: &Archive,
    workspace: &Workspace,
    id: ChannelId,
) -> Result<ChannelDetail, ChannelError> {
    let record = channel(archive, id)?;
    let mut entries: Vec<_> = archive
        .catalog()
        .items
        .values()
        .filter(|e| e.owner == id)
        .collect();
    let facts = workspace.item_facts()?;
    archive::order::sort_newest_first(record, &mut entries, |e| &e.record, &facts.dates);
    let airings = airings(workspace)?;
    let infos = workspace.info_tabs()?;
    let listed = Listed::index(record);
    let known = Tags::of_archive(archive, workspace)?;
    let mut tags = BTreeMap::new();
    let items = (entries.into_iter())
        .map(|entry| {
            let id = entry.record.id();
            let airing = airings.get(&id).copied();
            let tab = listed.kind(&entry.record, airing, infos.get(&id).copied());
            let found = known.of(&entry.record, tab);
            if !found.is_empty() {
                tags.insert(id, found);
            }
            item_view(entry, tab, airing, &facts)
        })
        .collect();
    Ok(ChannelDetail {
        id,
        name: record.name.clone(),
        sources: record.sources().to_vec(),
        subscribed: workspace.is_subscribed(id)?,
        items,
        tags,
    })
}

pub fn item_view(
    entry: &ItemEntry,
    tab: Tab,
    airing: Option<Airing>,
    facts: &ItemFacts,
) -> ChannelItemView {
    let item = &entry.record;
    let marks = facts.marks(item.id());
    ChannelItemView {
        id: item.id(),
        title: item.title.clone(),
        published: facts.dates.of(item),
        duration_seconds: item.duration,
        source: item.source().cloned(),
        has_media: !item.versions().is_empty(),
        missing_media: MediaState::of(entry) == MediaState::FileMissing,
        has_thumbnail: local_thumbnail_file(item).is_some() || !item.thumbnails.is_empty(),
        airing,
        tab,
        members: marks.members,
        collaboration: marks.collaboration,
        watched: facts.watched(item),
    }
}

/// Whether one item of `channel` can have a chat replay: Fermata recorded it, it holds chat, or a
/// Live tab lists it.
pub fn is_broadcast(channel: &Channel, item: &Item) -> bool {
    item.live.is_some()
        || (item.attachments().iter()).any(|attachment| attachment.kind == AttachmentKind::LiveChat)
        || item.source().is_some_and(|video| {
            (channel.orders().iter())
                .filter(|order| order.tab == Tab::Live)
                .any(|order| order.videos.contains(&video.id))
        })
}

pub fn preferred_thumbnail(item: &Item) -> Option<&str> {
    let priorities = ["hq720", "sddefault", "hqdefault", "mqdefault"];
    item.thumbnails
        .iter()
        .rev()
        .min_by_key(|url| {
            priorities
                .iter()
                .position(|quality| url.contains(quality))
                .unwrap_or(priorities.len())
        })
        .map(String::as_str)
}

pub fn local_thumbnail_file(item: &Item) -> Option<&str> {
    item.attachments()
        .iter()
        .find(|a| a.kind == AttachmentKind::Thumbnail)
        .map(|a| a.file.as_str())
}
