//! `채널 > 기억`: what a channel said across its broadcasts. It works from what is saved, without
//! a model or the internet. Only a search by meaning needs the embedding model, which the person
//! asks for. All of it lives in the Workspace and can be built again.
//!
//! `offset` is the screen's minutes east of UTC, which sets where a day begins.

pub(crate) mod indexer;
mod sync;
#[cfg(test)]
mod tests;
mod view;

use std::sync::Arc;

use fermata_core::archive::{ChannelId, ItemId};
use fermata_core::memory::{MemoryLine, MomentKind, PeriodFilter, SearchFilter, Today};
use jiff::{Timestamp, tz::Offset};
use tauri::State;

use crate::language::embedder::{Embedder, EmbeddingModelState};
use crate::language::translator::Translator;
use crate::media::{Opened, blocking, error, lock, run_blocking};
use indexer::{MemoryIndexer, Tools};
use view::{
    ChannelMemoryOverview, ChannelMoment, ItemMemoryDetail, MemorySearchResults, MemoryStream,
    MemoryTermAppearance,
};

fn today(offset: i32) -> Result<Today, String> {
    let offset = Offset::from_seconds(offset.saturating_mul(60)).map_err(error)?;
    Ok(Today::new(Timestamp::now(), offset))
}

/// Brings the channel's memory up to date first. A first look at a long channel goes on in the
/// background, which `indexing` tells.
#[tauri::command]
#[specta::specta]
pub async fn channel_memory_overview(
    channel: ChannelId,
    offset: i32,
    opened: State<'_, Opened>,
    embedder: State<'_, Arc<Embedder>>,
    translator: State<'_, Arc<Translator>>,
    indexer: State<'_, Arc<MemoryIndexer>>,
) -> Result<ChannelMemoryOverview, String> {
    let (embedder, translator) = (embedder.inner().clone(), translator.inner().clone());
    let indexer = indexer.inner().clone();
    blocking(opened, move |library| {
        indexer.refresh(&Tools::new(&library, &embedder, &translator), channel)?;
        let progress = indexer.progress(channel);
        view::overview(
            &library,
            channel,
            today(offset)?,
            embedder.status(),
            progress,
        )
    })
    .await
}

/// The channel's broadcasts with memory, newest first, or only those with a moment of `kind`.
#[tauri::command]
#[specta::specta]
pub async fn channel_memory_streams(
    channel: ChannelId,
    period: PeriodFilter,
    kind: Option<MomentKind>,
    offset: i32,
    opened: State<'_, Opened>,
) -> Result<Vec<MemoryStream>, String> {
    blocking(opened, move |library| {
        view::streams(&library, channel, period, kind, today(offset)?)
    })
    .await
}

/// One broadcast to catch up on, or `null` when the item is gone.
#[tauri::command]
#[specta::specta]
pub async fn item_memory_detail(
    item: ItemId,
    offset: i32,
    opened: State<'_, Opened>,
) -> Result<Option<ItemMemoryDetail>, String> {
    blocking(opened, move |library| {
        view::detail(&library, item, today(offset)?)
    })
    .await
}

/// The item's lines, lyrics included, that reach within `window_s` seconds of `center_s`.
#[tauri::command]
#[specta::specta]
pub async fn item_memory_context(
    item: ItemId,
    center_s: f64,
    window_s: f64,
    opened: State<'_, Opened>,
) -> Result<Vec<MemoryLine>, String> {
    blocking(opened, move |library| {
        (lock(&library.workspace).item_memory_context(item, center_s, window_s)).map_err(error)
    })
    .await
}

/// Searches by meaning and words where the channel has vectors, else by words alone. `kind`
/// keeps what was said at a moment of that kind.
#[tauri::command]
#[specta::specta]
pub async fn search_channel_memory(
    channel: ChannelId,
    query: String,
    filter: SearchFilter,
    kind: Option<MomentKind>,
    offset: i32,
    opened: State<'_, Opened>,
    embedder: State<'_, Arc<Embedder>>,
) -> Result<MemorySearchResults, String> {
    let embedder = embedder.inner().clone();
    blocking(opened, move |library| {
        let today = today(offset)?;
        view::search(&library, &embedder, channel, &query, &filter, kind, today)
    })
    .await
}

/// The channel's moments, or those of `kind`, of the newest broadcast first and then in time
/// order.
#[tauri::command]
#[specta::specta]
pub async fn channel_memory_moments(
    channel: ChannelId,
    kind: Option<MomentKind>,
    filter: SearchFilter,
    offset: i32,
    opened: State<'_, Opened>,
) -> Result<Vec<ChannelMoment>, String> {
    blocking(opened, move |library| {
        view::moments(&library, channel, kind, &filter, today(offset)?)
    })
    .await
}

/// Every line of talk that holds `term`, the oldest first.
#[tauri::command]
#[specta::specta]
pub async fn channel_memory_term_appearances(
    channel: ChannelId,
    term: String,
    filter: SearchFilter,
    offset: i32,
    opened: State<'_, Opened>,
) -> Result<Vec<MemoryTermAppearance>, String> {
    blocking(opened, move |library| {
        view::appearances(&library, channel, &term, &filter, today(offset)?)
    })
    .await
}

/// Brings the channel up to date in the background, and gives it vectors when the embedding model
/// is here. The overview's `indexing` follows it.
#[tauri::command]
#[specta::specta]
pub async fn index_channel_memory(
    channel: ChannelId,
    opened: State<'_, Opened>,
    embedder: State<'_, Arc<Embedder>>,
    translator: State<'_, Arc<Translator>>,
    indexer: State<'_, Arc<MemoryIndexer>>,
) -> Result<(), String> {
    let (embedder, translator) = (embedder.inner().clone(), translator.inner().clone());
    let indexer = indexer.inner().clone();
    blocking(opened, move |library| {
        indexer.start(&Tools::new(&library, &embedder, &translator), channel, true);
        Ok(())
    })
    .await
}

/// What got vectors keeps them.
#[tauri::command]
#[specta::specta]
pub fn cancel_memory_indexing(channel: ChannelId, indexer: State<'_, Arc<MemoryIndexer>>) {
    indexer.cancel(channel);
}

/// Downloads the embedding model if it is missing. Nothing else does.
#[tauri::command]
#[specta::specta]
pub async fn prepare_embedding_model(
    embedder: State<'_, Arc<Embedder>>,
) -> Result<EmbeddingModelState, String> {
    let embedder = embedder.inner().clone();
    // Can touch the disk.
    run_blocking(move || {
        embedder.request();
        embedder.status()
    })
    .await
}

/// Tries a failed download or start again now.
#[tauri::command]
#[specta::specta]
pub async fn retry_embedding_model(
    embedder: State<'_, Arc<Embedder>>,
) -> Result<EmbeddingModelState, String> {
    let embedder = embedder.inner().clone();
    run_blocking(move || embedder.retry().map(|()| embedder.status()))
        .await?
        .map_err(error)
}
