mod refresh;
#[cfg(test)]
mod tests;
pub mod thumbnail;

use std::sync::Arc;

use fermata_core::archive::{Archive, ChannelId, ItemId, Published, SourceId};
use fermata_core::channels::{self, ChannelError, ChannelSummary, HttpLookup};
use fermata_core::index::Workspace;
use serde::Serialize;
use specta::Type;
use tauri::{State, ipc::Channel as Events};

use crate::media::{Library, Opened, lock};
pub use refresh::ChannelRuntime;
use refresh::{RefreshStatusDto, ScanEventDto};

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelSummaryDto {
    id: ChannelId,
    name: String,
    sources: Vec<SourceId>,
    subscribed: bool,
    item_count: u32,
    saved_count: u32,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelDetailDto {
    id: ChannelId,
    name: String,
    sources: Vec<SourceId>,
    subscribed: bool,
    items: Vec<ChannelItemDto>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelItemDto {
    id: ItemId,
    title: String,
    description: Option<String>,
    published: Option<Published>,
    duration_seconds: Option<u32>,
    source: Option<SourceId>,
    has_media: bool,
    missing_media: bool,
    has_thumbnail: bool,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelLookupDto {
    name: String,
    source: SourceId,
    handle: Option<String>,
    avatar_data_url: Option<String>,
    already_registered: Option<ExistingOwnerDto>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExistingOwnerDto {
    id: ChannelId,
    name: String,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn error(e: impl ToString) -> String {
    e.to_string()
}

impl From<ChannelSummary> for ChannelSummaryDto {
    fn from(summary: ChannelSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            sources: summary.sources,
            subscribed: summary.subscribed,
            item_count: count(summary.item_count),
            saved_count: count(summary.saved_count),
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn list_channels(opened: State<'_, Opened>) -> Result<Vec<ChannelSummaryDto>, String> {
    let library = opened.inner().clone()?;
    let summaries = channels::list_channels(&lock(&library.archive), &lock(&library.workspace))
        .map_err(error)?;
    Ok(summaries.into_iter().map(Into::into).collect())
}

fn detail(library: &Library, id: ChannelId) -> Result<ChannelDetailDto, String> {
    let detail = channels::channel_detail(&lock(&library.archive), &lock(&library.workspace), id)
        .map_err(error)?;
    Ok(ChannelDetailDto {
        id,
        name: detail.name,
        sources: detail.sources,
        subscribed: detail.subscribed,
        items: detail
            .items
            .into_iter()
            .map(|item| ChannelItemDto {
                id: item.id,
                title: item.title,
                description: item.description,
                published: item.published,
                duration_seconds: item.duration_seconds,
                source: item.source,
                has_media: item.has_media,
                missing_media: item.missing_media,
                has_thumbnail: item.local_thumbnail.is_some() || item.thumbnail_url.is_some(),
            })
            .collect(),
    })
}

#[tauri::command]
#[specta::specta]
pub fn get_channel(id: ChannelId, opened: State<'_, Opened>) -> Result<ChannelDetailDto, String> {
    detail(opened.inner().as_deref().map_err(Clone::clone)?, id)
}

fn avatar_data_url(bytes: &[u8], mime: &str) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut result = format!("data:{mime};base64,");
    result.reserve(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let [a, b, c] = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let digit = |index: u8| TABLE[usize::from(index & 63)] as char;
        result.push(digit(a >> 2));
        result.push(digit((a << 4) | (b >> 4)));
        result.push(if chunk.len() > 1 {
            digit((b << 2) | (c >> 6))
        } else {
            '='
        });
        result.push(if chunk.len() > 2 { digit(c) } else { '=' });
    }
    result
}

#[tauri::command]
#[specta::specta]
pub async fn lookup_youtube_channel(
    input: String,
    opened: State<'_, Opened>,
) -> Result<ChannelLookupDto, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        let resolved =
            channels::resolve_channel(&input, &mut HttpLookup::default()).map_err(error)?;
        let avatar_data_url = resolved
            .avatar_url
            .as_deref()
            .and_then(|url| channels::fetch_youtube_image(url).ok())
            .map(|(bytes, mime)| avatar_data_url(&bytes, mime));
        let archive = lock(&library.archive);
        let catalog = archive.catalog();
        let already_registered = catalog.channel_by_source(&resolved.source).and_then(|id| {
            Some(ExistingOwnerDto {
                id,
                name: catalog.channels.get(&id)?.record.name.clone(),
            })
        });
        Ok(ChannelLookupDto {
            name: resolved.name,
            source: resolved.source,
            handle: resolved.handle,
            avatar_data_url,
            already_registered,
        })
    })
    .await
    .map_err(error)?
}

fn change(
    library: &Library,
    update: impl FnOnce(&mut Archive, &mut Workspace) -> Result<ChannelId, ChannelError>,
) -> Result<ChannelSummaryDto, String> {
    let mut archive = lock(&library.archive);
    let mut workspace = lock(&library.workspace);
    let id = update(&mut archive, &mut workspace).map_err(error)?;
    channels::list_channels(&archive, &workspace)
        .map_err(error)?
        .into_iter()
        .find(|s| s.id == id)
        .map(Into::into)
        .ok_or_else(|| ChannelError::NotFound(id).to_string())
}

fn validate_source(source: &SourceId) -> Result<(), String> {
    match channels::parse_channel_input(&source.id) {
        Ok(channels::ChannelInput::Id(id)) if id == source.id => Ok(()),
        _ => Err("Invalid YouTube channel ID".into()),
    }
}

#[tauri::command]
#[specta::specta]
pub fn register_channel(
    name: String,
    source: Option<SourceId>,
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
) -> Result<ChannelSummaryDto, String> {
    let library = opened.inner().clone()?;
    let Some(source) = source else {
        return change(&library, |a, w| {
            channels::register_local_channel(a, w, &name)
        });
    };
    validate_source(&source)?;
    let summary = change(&library, |a, w| {
        channels::register_youtube_channel(a, w, source.clone(), &name, channels::now())
    })?;
    runtime.spawn_channel_scan(library, summary.id, vec![source], true);
    Ok(summary)
}

#[tauri::command]
#[specta::specta]
pub fn rename_channel(
    id: ChannelId,
    name: String,
    opened: State<'_, Opened>,
) -> Result<ChannelSummaryDto, String> {
    let library = opened.inner().clone()?;
    change(&library, |a, w| {
        channels::rename_channel(a, w, id, &name)?;
        Ok(id)
    })
}

#[tauri::command]
#[specta::specta]
pub fn link_channel_source(
    id: ChannelId,
    source: SourceId,
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
) -> Result<ChannelSummaryDto, String> {
    validate_source(&source)?;
    let library = opened.inner().clone()?;
    let summary = change(&library, |a, w| {
        channels::link_youtube_source(a, w, id, source.clone(), channels::now())?;
        Ok(id)
    })?;
    runtime.spawn_channel_scan(library, id, vec![source], true);
    Ok(summary)
}

#[tauri::command]
#[specta::specta]
pub fn refresh_channel(
    id: ChannelId,
    full: bool,
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let sources = lock(&library.archive)
        .catalog()
        .channels
        .get(&id)
        .ok_or_else(|| ChannelError::NotFound(id).to_string())?
        .record
        .sources()
        .to_vec();
    runtime.spawn_channel_scan(library, id, sources, full);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn refresh_subscribed(
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
) -> Result<u32, String> {
    runtime.refresh_subscribed(opened.inner().clone()?)
}

#[tauri::command]
#[specta::specta]
pub fn set_refresh_paused(
    paused: bool,
    runtime: State<'_, Arc<ChannelRuntime>>,
) -> Result<bool, String> {
    runtime.set_paused(paused);
    Ok(paused)
}

#[tauri::command]
#[specta::specta]
pub fn refresh_status(runtime: State<'_, Arc<ChannelRuntime>>) -> Result<RefreshStatusDto, String> {
    Ok(runtime.status())
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_channel_events(
    on_event: Events<ScanEventDto>,
    runtime: State<'_, Arc<ChannelRuntime>>,
) -> Result<(), String> {
    runtime.subscribe(on_event);
    Ok(())
}
