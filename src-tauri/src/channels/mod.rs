pub mod posts;
mod refresh;
#[cfg(test)]
pub(crate) mod tests;
pub mod thumbnail;

use std::sync::Arc;

use fermata_core::archive::{Archive, ChannelId, SourceId};
use fermata_core::channels::{
    self, ChannelDetail, ChannelError, ChannelSummary, FeedItem, HttpLookup,
};
use fermata_core::index::Workspace;
use serde::Serialize;
use specta::Type;
use tauri::{State, ipc::Channel as Events};

use crate::background::Background;
use crate::media::{Library, Opened, lock};
pub use refresh::ChannelRuntime;
use refresh::RefreshStatusDto;
pub(crate) use refresh::{ScanEventDto, list_members};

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

#[tauri::command]
#[specta::specta]
pub async fn list_channels(opened: State<'_, Opened>) -> Result<Vec<ChannelSummary>, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        channels::list_channels(&lock(&library.archive), &lock(&library.workspace)).map_err(error)
    })
    .await
    .map_err(error)?
}

fn detail(library: &Library, id: ChannelId) -> Result<ChannelDetail, String> {
    channels::channel_detail(&lock(&library.archive), &lock(&library.workspace), id).map_err(error)
}

#[tauri::command]
#[specta::specta]
pub async fn get_channel(
    id: ChannelId,
    opened: State<'_, Opened>,
) -> Result<ChannelDetail, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || detail(&library, id))
        .await
        .map_err(error)?
}

/// New items across channels, newest first.
#[tauri::command]
#[specta::specta]
pub async fn list_feed(opened: State<'_, Opened>) -> Result<Vec<FeedItem>, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        channels::feed(&lock(&library.archive), &lock(&library.workspace)).map_err(error)
    })
    .await
    .map_err(error)?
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
        let already_registered = catalog
            .channel_by_source(&resolved.source)
            .filter(|id| {
                !channels::unnamed_uploader(&archive, &resolved.source, *id)
                    || lock(&library.workspace).is_subscribed(*id).unwrap_or(true)
            })
            .map(|id| ExistingOwnerDto {
                id,
                name: catalog
                    .channels
                    .get(&id)
                    .map_or_else(|| id.to_string(), |entry| entry.record.name.clone()),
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
) -> Result<ChannelSummary, String> {
    let mut archive = lock(&library.archive);
    let mut workspace = lock(&library.workspace);
    let id = update(&mut archive, &mut workspace).map_err(error)?;
    channels::channel_summary(&archive, &workspace, id).map_err(error)
}

#[tauri::command]
#[specta::specta]
pub async fn register_channel(
    name: String,
    source: Option<SourceId>,
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
    background: State<'_, Arc<Background>>,
) -> Result<ChannelSummary, String> {
    let library = opened.inner().clone()?;
    let runtime = runtime.inner().clone();
    let background = background.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(source) = source else {
            return change(&library, |a, w| {
                channels::register_local_channel(a, w, &name)
            });
        };
        let summary = change(&library, |a, w| {
            channels::register_youtube_channel(a, w, source.clone(), &name, channels::now())
        })?;
        runtime.spawn_channel_scan(library, summary.id, vec![source], true);
        background.wake();
        Ok(summary)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
#[specta::specta]
pub async fn rename_channel(
    id: ChannelId,
    name: String,
    opened: State<'_, Opened>,
) -> Result<ChannelSummary, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        change(&library, |a, w| {
            channels::rename_channel(a, w, id, &name)?;
            Ok(id)
        })
    })
    .await
    .map_err(error)?
}

#[tauri::command]
#[specta::specta]
pub async fn link_channel_source(
    id: ChannelId,
    source: SourceId,
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
    background: State<'_, Arc<Background>>,
) -> Result<ChannelSummary, String> {
    let library = opened.inner().clone()?;
    let runtime = runtime.inner().clone();
    let background = background.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let summary = change(&library, |a, w| {
            channels::link_youtube_source(a, w, id, source.clone(), channels::now())?;
            Ok(id)
        })?;
        runtime.spawn_channel_scan(library, id, vec![source], true);
        background.wake();
        Ok(summary)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
#[specta::specta]
pub async fn refresh_channel(
    id: ChannelId,
    full: bool,
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let runtime = runtime.inner().clone();
    if !library.connected() {
        return Err("the Archive is disconnected, so scans wait".to_owned());
    }
    tauri::async_runtime::spawn_blocking(move || {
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
    })
    .await
    .map_err(error)?
}

#[tauri::command]
#[specta::specta]
pub fn refresh_status(
    runtime: State<'_, Arc<ChannelRuntime>>,
    background: State<'_, Arc<Background>>,
) -> Result<RefreshStatusDto, String> {
    Ok(runtime.status(background.automation(), background.requests()))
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
