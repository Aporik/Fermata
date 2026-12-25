//! `채널 > 기억`: what a channel said across its broadcasts. It works from what is saved, without
//! a model or the internet. Only what the person asks for uses either: a search by meaning, a
//! summary of what a search found, the talk after songs, and captions of items without a
//! transcript. All but that summary lives in the Workspace and can be built again.
//!
//! `offset` is the screen's minutes east of UTC, which sets where a day begins.

mod backfill;
mod fetcher;
pub(crate) mod indexer;
mod queue;
pub(crate) mod rag;
mod song_talk;
mod songs;
mod sync;
#[cfg(test)]
mod tests;
mod tools;
mod view;

use std::sync::Arc;

use fermata_core::archive::{ChannelId, ItemId};
use fermata_core::memory::{PeriodFilter, SearchFilter, Today};
use jiff::{Timestamp, tz::Offset};
use tauri::{AppHandle, State};

use crate::language::embedder::{Embedder, EmbeddingModelState};
use crate::media::{Opened, blocking, error, run_blocking};
use indexer::{Effort, MemoryIndexer};
use rag::{MemoryRagOutcome, Question, RagRuns};
use tools::Tools;
use view::{
    ChannelMemoryOverview, ChannelMoment, ItemMemoryDetail, MemoryContext, MemorySearchResults,
    MemoryStream, MemoryTermAppearance, Work,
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
    app: AppHandle,
    opened: State<'_, Opened>,
    indexer: State<'_, Arc<MemoryIndexer>>,
) -> Result<ChannelMemoryOverview, String> {
    let indexer = indexer.inner().clone();
    blocking(opened, move |library| {
        let tools = Tools::new(&app, &library);
        indexer.refresh(&tools, channel)?;
        let work = Work::of(&indexer, &tools, channel);
        view::overview(&library, channel, today(offset)?, work)
    })
    .await
}

/// The channel's broadcasts with memory, newest first.
#[tauri::command]
#[specta::specta]
pub async fn channel_memory_streams(
    channel: ChannelId,
    period: PeriodFilter,
    offset: i32,
    opened: State<'_, Opened>,
) -> Result<Vec<MemoryStream>, String> {
    blocking(opened, move |library| {
        view::streams(&library, channel, period, today(offset)?)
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

/// The item's lines, lyrics included, and songs that reach within `window_s` seconds of `center_s`.
#[tauri::command]
#[specta::specta]
pub async fn item_memory_context(
    item: ItemId,
    center_s: f64,
    window_s: f64,
    opened: State<'_, Opened>,
) -> Result<MemoryContext, String> {
    blocking(opened, move |library| {
        view::context(&library, item, center_s, window_s)
    })
    .await
}

/// Searches by meaning and words where the channel has vectors, else by words alone. A
/// newer search ends the wait of this one for the model.
#[tauri::command]
#[specta::specta]
pub async fn search_channel_memory(
    channel: ChannelId,
    query: String,
    filter: SearchFilter,
    offset: i32,
    opened: State<'_, Opened>,
    embedder: State<'_, Arc<Embedder>>,
) -> Result<MemorySearchResults, String> {
    let embedder = embedder.inner().clone();
    blocking(opened, move |library| {
        let today = today(offset)?;
        let turn = embedder.next_search();
        view::search(&library, &embedder, channel, &query, &filter, today, &turn)
    })
    .await
}

/// Answers `query` from the best hits of the same search, where the overview has `canSummarize`. A
/// newer call for the channel cancels this one.
#[tauri::command]
#[specta::specta]
pub async fn summarize_memory_search(
    channel: ChannelId,
    query: String,
    filter: SearchFilter,
    offset: i32,
    app: AppHandle,
    opened: State<'_, Opened>,
    rag_runs: State<'_, Arc<RagRuns>>,
) -> Result<MemoryRagOutcome, String> {
    // Before any wait, so that a cancel that comes soon finds it.
    let cancel = rag_runs.start(channel);
    blocking(opened, move |library| {
        let tools = Tools::new(&app, &library);
        let question = Question {
            channel,
            query: &query,
            filter: &filter,
            today: today(offset)?,
        };
        rag::summarize(&library, &tools.embedder, &*tools.rag, &cancel, &question)
    })
    .await
}

/// Ends the channel's running [`summarize_memory_search`].
#[tauri::command]
#[specta::specta]
pub fn cancel_memory_rag(channel: ChannelId, rag_runs: State<'_, Arc<RagRuns>>) {
    rag_runs.cancel(channel);
}

/// The channel's moments that `filter` allows, of the newest broadcast first and then in time
/// order.
#[tauri::command]
#[specta::specta]
pub async fn channel_memory_moments(
    channel: ChannelId,
    filter: SearchFilter,
    offset: i32,
    opened: State<'_, Opened>,
) -> Result<Vec<ChannelMoment>, String> {
    blocking(opened, move |library| {
        view::moments(&library, channel, &filter, today(offset)?)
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

/// Brings the channel up to date in the background with all saved Korean, and gives it vectors
/// when the embedding model is here. A summary model that suits then reads the talk after songs. The
/// overview's `indexing` follows it.
#[tauri::command]
#[specta::specta]
pub async fn index_channel_memory(
    channel: ChannelId,
    app: AppHandle,
    opened: State<'_, Opened>,
    indexer: State<'_, Arc<MemoryIndexer>>,
) -> Result<(), String> {
    let indexer = indexer.inner().clone();
    blocking(opened, move |library| {
        indexer.start(&Tools::new(&app, &library), channel, Effort::Full);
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

/// Fetches captions and top comments of the channel's YouTube items without a transcript, newest
/// first, in the background. The overview's `fetching` follows it.
#[tauri::command]
#[specta::specta]
pub async fn fetch_channel_memory_captions(
    channel: ChannelId,
    app: AppHandle,
    opened: State<'_, Opened>,
    indexer: State<'_, Arc<MemoryIndexer>>,
) -> Result<(), String> {
    let indexer = indexer.inner().clone();
    blocking(opened, move |library| {
        indexer.fetch(&Tools::new(&app, &library), channel);
        Ok(())
    })
    .await
}

/// What was fetched stays.
#[tauri::command]
#[specta::specta]
pub fn cancel_memory_caption_fetch(channel: ChannelId, indexer: State<'_, Arc<MemoryIndexer>>) {
    indexer.cancel_fetch(channel);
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
