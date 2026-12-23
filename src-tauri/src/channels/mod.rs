mod avatar;
pub mod posts;
mod refresh;
#[cfg(test)]
pub(crate) mod tests;
pub mod thumbnail;

use std::sync::Arc;
use std::thread;

use fermata_core::archive::{Archive, ChannelId, SourceId};
use fermata_core::channels::{
    self, ChannelDetail, ChannelError, ChannelSummary, Home, HomeItem, HomeList, HttpLookup,
    ResolvedChannel,
};
use fermata_core::index::{SourceName, Workspace};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{State, ipc::Channel as Events};

use crate::background::Background;
use crate::live::{self, Recorder};
use crate::media::{Library, Opened, lock};
use crate::youtube::download::Downloads;
pub use refresh::ChannelRuntime;
use refresh::RefreshStatusDto;
pub(crate) use refresh::{ScanEventDto, list_members};

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelLookupDto {
    name: String,
    source: SourceId,
    handle: Option<String>,
    /// Rounded, as YouTube shows it.
    subscribers: Option<u32>,
    avatar_data_url: Option<String>,
    owner: Option<OwnerDto>,
}

/// A YouTube channel that a Fermata channel links, and what YouTube calls it.
#[derive(Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LinkedSourceDto {
    source: SourceId,
    /// `null` until linking or a scan told it.
    name: Option<String>,
    handle: Option<String>,
}

impl LinkedSourceDto {
    pub(crate) fn read(
        workspace: &Workspace,
        source: &SourceId,
    ) -> fermata_core::index::Result<Self> {
        let (name, handle) = match workspace.source_name(source)? {
            Some(SourceName { name, handle }) => (Some(name), handle),
            None => (None, None),
        };
        Ok(Self {
            source: source.clone(),
            name,
            handle,
        })
    }

    /// Keeps the name, if this has one. The source is linked by now, so a failure only leaves the
    /// name to the next scan.
    fn save(self, workspace: &mut Workspace) {
        let Some(name) = self.name else { return };
        let handle = self.handle;
        if let Err(error) = workspace.name_source(&self.source, &SourceName { name, handle }) {
            eprintln!("source name: {error}");
        }
    }
}

/// The channel that a found one already belongs to.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OwnerDto {
    id: ChannelId,
    /// `null` when Fermata made the channel for an uploader and knows only its ID.
    name: Option<String>,
    /// One that is not can be registered again.
    registered: bool,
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

/// The first items of each list that Home shows.
#[tauri::command]
#[specta::specta]
pub async fn home(opened: State<'_, Opened>) -> Result<Home, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        channels::home(&lock(&library.archive), &lock(&library.workspace)).map_err(error)
    })
    .await
    .map_err(error)?
}

/// One list of Home, whole.
#[tauri::command]
#[specta::specta]
pub async fn home_list(list: HomeList, opened: State<'_, Opened>) -> Result<Vec<HomeItem>, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        channels::home_list(&lock(&library.archive), &lock(&library.workspace), list).map_err(error)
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

/// The channels that an address, handle, ID or name stands for. A name sends an anonymous search.
#[tauri::command]
#[specta::specta]
pub async fn find_youtube_channels(
    input: String,
    opened: State<'_, Opened>,
) -> Result<Vec<ChannelLookupDto>, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        let found = channels::find_channels(&input, &mut HttpLookup::default()).map_err(error)?;
        let avatars = avatars(&found);
        let archive = lock(&library.archive);
        let workspace = lock(&library.workspace);
        Ok(found
            .into_iter()
            .zip(avatars)
            .map(|(channel, avatar_data_url)| ChannelLookupDto {
                owner: owner(&archive, &workspace, &channel.source),
                name: channel.name,
                source: channel.source,
                handle: channel.handle,
                subscribers: channel.subscribers,
                avatar_data_url,
            })
            .collect())
    })
    .await
    .map_err(error)?
}

/// The picture of each channel, fetched side by side.
fn avatars(found: &[ResolvedChannel]) -> Vec<Option<String>> {
    let fetch = |channel: &ResolvedChannel| {
        let (bytes, mime) = channels::fetch_youtube_image(channel.avatar_url.as_deref()?).ok()?;
        Some(avatar_data_url(&bytes, mime))
    };
    thread::scope(|scope| {
        let fetches: Vec<_> = found
            .iter()
            .map(|channel| scope.spawn(move || fetch(channel)))
            .collect();
        fetches
            .into_iter()
            .map(|fetch| fetch.join().ok().flatten())
            .collect()
    })
}

fn owner(archive: &Archive, workspace: &Workspace, source: &SourceId) -> Option<OwnerDto> {
    let catalog = archive.catalog();
    let id = catalog.channel_by_source(source)?;
    let name = &catalog.channels.get(&id)?.record.name;
    Some(OwnerDto {
        id,
        name: (*name != source.id).then(|| name.clone()),
        registered: workspace.is_subscribed(id).unwrap_or(true),
    })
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

fn register(
    library: &Library,
    name: &str,
    linked: LinkedSourceDto,
) -> Result<ChannelSummary, String> {
    change(library, |a, w| {
        let source = linked.source.clone();
        let id = channels::register_youtube_channel(a, w, source, name, channels::now())?;
        linked.save(w);
        Ok(id)
    })
}

fn link(
    library: &Library,
    id: ChannelId,
    linked: LinkedSourceDto,
) -> Result<ChannelSummary, String> {
    change(library, |a, w| {
        let source = linked.source.clone();
        channels::link_youtube_source(a, w, id, source, channels::now())?;
        linked.save(w);
        Ok(id)
    })
}

#[tauri::command]
#[specta::specta]
pub async fn register_channel(
    name: String,
    source: Option<LinkedSourceDto>,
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
        let summary = register(&library, &name, source)?;
        runtime.spawn_first_scan(library, summary.id, summary.sources.clone());
        background.wake();
        Ok(summary)
    })
    .await
    .map_err(error)?
}

/// Stops collecting a channel, and keeps everything that Fermata has of it.
#[tauri::command]
#[specta::specta]
pub async fn remove_channel(
    id: ChannelId,
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
    background: State<'_, Arc<Background>>,
    downloads: State<'_, Arc<Downloads>>,
    recorder: State<'_, Arc<Recorder>>,
) -> Result<(), String> {
    let library = opened.inner().clone()?;
    let (runtime, background) = (runtime.inner().clone(), background.inner().clone());
    let (downloads, recorder) = (downloads.inner().clone(), recorder.inner().clone());
    tauri::async_runtime::spawn_blocking(move || {
        let cancelled = {
            let archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            let removed = channels::remove_channel(&archive, &mut workspace, id).map_err(error)?;
            for item in removed.recordings {
                live::cancel(&workspace, &recorder, item).map_err(error)?;
            }
            removed.cancelled
        };
        runtime.stop(id);
        background.wake();
        for job in cancelled {
            downloads.ended(&library, job);
        }
        Ok(())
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
    source: LinkedSourceDto,
    opened: State<'_, Opened>,
    runtime: State<'_, Arc<ChannelRuntime>>,
    background: State<'_, Arc<Background>>,
) -> Result<ChannelSummary, String> {
    let library = opened.inner().clone()?;
    let runtime = runtime.inner().clone();
    let background = background.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let linked = source.source.clone();
        let summary = link(&library, id, source)?;
        // A removed channel comes back with its earlier sources, which start over too.
        let unscanned = {
            let workspace = lock(&library.workspace);
            (summary.sources.iter())
                .filter(|known| {
                    **known == linked || !workspace.is_source_scanned(known).unwrap_or(true)
                })
                .cloned()
                .collect()
        };
        runtime.spawn_first_scan(library, id, unscanned);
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
