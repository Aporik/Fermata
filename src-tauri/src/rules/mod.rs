//! The Downloads screen: each channel's ordered rules and one-time batches.

use std::sync::Arc;

use fermata_core::archive::{ChannelId, SourceId, Tab};
use fermata_core::channels::{self, ChannelItemView};
use fermata_core::queue::{Job, Origin, Purpose, State as JobState};
use fermata_core::rules::{self, Action, Batch, BatchId, Condition, Rule, RuleId};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::background::Background;
use crate::media::{Library, Opened, lock};
use crate::youtube::download::{Downloads, QualityDto};

/// The preview lists at most this many items, and counts the rest.
const PREVIEW_LIMIT: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum KindDto {
    Videos,
    Shorts,
    Live,
}

impl From<KindDto> for Tab {
    fn from(kind: KindDto) -> Self {
        match kind {
            KindDto::Videos => Self::Videos,
            KindDto::Shorts => Self::Shorts,
            KindDto::Live => Self::Live,
        }
    }
}

impl From<Tab> for KindDto {
    fn from(tab: Tab) -> Self {
        match tab {
            Tab::Videos => Self::Videos,
            Tab::Shorts => Self::Shorts,
            Tab::Live => Self::Live,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConditionDto {
    /// `null` takes every linked YouTube channel, including ones linked later.
    sources: Option<Vec<SourceId>>,
    /// Empty takes every kind.
    kinds: Vec<KindDto>,
    /// The title contains at least one of these. Empty takes every title.
    words: Vec<String>,
}

impl From<ConditionDto> for Condition {
    fn from(condition: ConditionDto) -> Self {
        let mut kinds: Vec<Tab> = condition.kinds.into_iter().map(Tab::from).collect();
        kinds.sort();
        kinds.dedup();
        Self {
            sources: condition.sources,
            kinds,
            words: condition
                .words
                .into_iter()
                .map(|word| word.trim().to_owned())
                .filter(|word| !word.is_empty())
                .collect(),
        }
    }
}

impl From<&Condition> for ConditionDto {
    fn from(condition: &Condition) -> Self {
        Self {
            sources: condition.sources.clone(),
            kinds: condition.kinds.iter().copied().map(KindDto::from).collect(),
            words: condition.words.clone(),
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ActionDto {
    Save { quality: QualityDto },
    Skip,
}

impl From<ActionDto> for Action {
    fn from(action: ActionDto) -> Self {
        match action {
            ActionDto::Save { quality } => Self::Save(quality.into()),
            ActionDto::Skip => Self::Skip,
        }
    }
}

impl From<Action> for ActionDto {
    fn from(action: Action) -> Self {
        match action {
            Action::Save(quality) => Self::Save {
                quality: quality.into(),
            },
            Action::Skip => Self::Skip,
        }
    }
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RuleDto {
    id: RuleId,
    condition: ConditionDto,
    action: ActionDto,
}

/// A rule to keep. `id` is `null` for a new rule.
#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RuleInputDto {
    id: Option<RuleId>,
    condition: ConditionDto,
    action: ActionDto,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BatchDto {
    id: BatchId,
    condition: ConditionDto,
    quality: QualityDto,
    created: String,
    total: u32,
    done: u32,
    /// Ended or cancelled.
    failed: u32,
    /// Waiting, running, or blocked.
    open: u32,
}

/// One entry of the Downloads screen.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPlanDto {
    id: ChannelId,
    name: String,
    sources: Vec<SourceId>,
    rules: Vec<RuleDto>,
    /// Newest first.
    batches: Vec<BatchDto>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewDto {
    matched: u32,
    /// Matched items without media that were never queued, which a batch would queue.
    queueable: u32,
    /// The first matched items, newest first.
    items: Vec<ChannelItemView>,
}

fn error(e: impl ToString) -> String {
    e.to_string()
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn plan(library: &Library, channel: ChannelId) -> Result<ChannelPlanDto, String> {
    let archive = lock(&library.archive);
    let workspace = lock(&library.workspace);
    let record = &archive
        .catalog()
        .channels
        .get(&channel)
        .ok_or_else(|| format!("channel {channel} not found"))?
        .record;
    let rules = workspace.rules(channel).map_err(error)?;
    let batches = workspace.batches(channel).map_err(error)?;
    Ok(ChannelPlanDto {
        id: channel,
        name: record.name.clone(),
        sources: record.sources().to_vec(),
        rules: rules
            .into_iter()
            .map(|rule| RuleDto {
                id: rule.id,
                condition: (&rule.condition).into(),
                action: rule.action.into(),
            })
            .collect(),
        batches: batches
            .iter()
            .map(|batch| {
                let progress = rules::progress(&workspace, batch).map_err(error)?;
                Ok(BatchDto {
                    id: batch.id,
                    condition: (&batch.condition).into(),
                    quality: batch.quality.into(),
                    created: batch.created.to_string(),
                    total: count(batch.items.len()),
                    done: progress.done,
                    failed: progress.failed,
                    open: progress.open,
                })
            })
            .collect::<Result<_, String>>()?,
    })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(error)?
}

/// Every channel with a linked YouTube channel, by name, with its rules and batches.
#[tauri::command]
#[specta::specta]
pub async fn download_plans(opened: State<'_, Opened>) -> Result<Vec<ChannelPlanDto>, String> {
    let library = opened.inner().clone()?;
    blocking(move || {
        let ids: Vec<ChannelId> = {
            let archive = lock(&library.archive);
            let workspace = lock(&library.workspace);
            channels::list_channels(&archive, &workspace)
                .map_err(error)?
                .into_iter()
                .filter(|channel| !channel.sources.is_empty())
                .map(|channel| channel.id)
                .collect()
        };
        ids.into_iter().map(|id| plan(&library, id)).collect()
    })
    .await
}

/// Replaces the rules of a channel, in order. The first rule that matches a new item decides it.
#[tauri::command]
#[specta::specta]
pub async fn set_rules(
    channel: ChannelId,
    rules: Vec<RuleInputDto>,
    opened: State<'_, Opened>,
    background: State<'_, Arc<Background>>,
) -> Result<ChannelPlanDto, String> {
    let library = opened.inner().clone()?;
    let background = background.inner().clone();
    blocking(move || {
        let mut rules: Vec<Rule> = rules
            .into_iter()
            .map(|rule| Rule {
                id: rule.id.unwrap_or(RuleId(0)),
                condition: rule.condition.into(),
                action: rule.action.into(),
            })
            .collect();
        lock(&library.workspace)
            .set_rules(channel, &mut rules)
            .map_err(error)?;
        background.wake();
        plan(&library, channel)
    })
    .await
}

/// The items of a channel that meet `condition` now.
#[tauri::command]
#[specta::specta]
pub async fn preview_condition(
    channel: ChannelId,
    condition: ConditionDto,
    opened: State<'_, Opened>,
) -> Result<PreviewDto, String> {
    let library = opened.inner().clone()?;
    blocking(move || {
        let archive = lock(&library.archive);
        let workspace = lock(&library.workspace);
        let preview =
            rules::preview(&archive, &workspace, channel, &condition.into()).map_err(error)?;
        let catalog = archive.catalog();
        Ok(PreviewDto {
            matched: count(preview.matched.len()),
            queueable: count(preview.queueable.len()),
            items: preview
                .matched
                .iter()
                .take(PREVIEW_LIMIT)
                .filter_map(|id| catalog.items.get(id))
                .map(channels::item_view)
                .collect(),
        })
    })
    .await
}

/// Queues every item of a channel that meets `condition`, has no media, and was never queued.
#[tauri::command]
#[specta::specta]
pub async fn start_batch(
    channel: ChannelId,
    condition: ConditionDto,
    quality: QualityDto,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
) -> Result<ChannelPlanDto, String> {
    let library = opened.inner().clone()?;
    let (downloads, background) = (downloads.inner().clone(), background.inner().clone());
    blocking(move || {
        let batch = {
            let archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            rules::start_batch(
                &archive,
                &mut workspace,
                channel,
                condition.into(),
                quality.into(),
                Timestamp::now(),
            )
            .map_err(error)?
        };
        background.wake();
        report(&library, &downloads, &batch)?;
        plan(&library, channel)
    })
    .await
}

/// Cancels the jobs of a batch that have not started.
#[tauri::command]
#[specta::specta]
pub async fn stop_batch(
    batch: BatchId,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
) -> Result<ChannelPlanDto, String> {
    let library = opened.inner().clone()?;
    let downloads = downloads.inner().clone();
    blocking(move || {
        let batch = {
            let mut workspace = lock(&library.workspace);
            let batch = workspace
                .batch(batch)
                .map_err(error)?
                .ok_or("the batch no longer exists")?;
            rules::stop_batch(&mut workspace, &batch).map_err(error)?;
            batch
        };
        report(&library, &downloads, &batch)?;
        plan(&library, batch.channel)
    })
    .await
}

/// Takes a batch off the list. Its saves stay.
#[tauri::command]
#[specta::specta]
pub async fn remove_batch(
    batch: BatchId,
    opened: State<'_, Opened>,
) -> Result<ChannelPlanDto, String> {
    let library = opened.inner().clone()?;
    blocking(move || {
        let channel = {
            let mut workspace = lock(&library.workspace);
            let channel = workspace
                .batch(batch)
                .map_err(error)?
                .ok_or("the batch no longer exists")?
                .channel;
            workspace.remove_batch(batch).map_err(error)?;
            channel
        };
        plan(&library, channel)
    })
    .await
}

/// Sends the state of each waiting or ended job that `batch` still owns to every window.
fn report(library: &Library, downloads: &Downloads, batch: &Batch) -> Result<(), String> {
    for item in &batch.items {
        let job = lock(&library.workspace)
            .job(*item, Purpose::Media)
            .map_err(error)?;
        // A running save reports itself, and `ended` would drop a cancel the person asked for.
        let owned =
            |job: &Job| job.origin == Origin::Batch(batch.id) && job.state != JobState::Running;
        if let Some(job) = job.filter(owned) {
            downloads.ended(&library.workspace, job);
        }
    }
    Ok(())
}
