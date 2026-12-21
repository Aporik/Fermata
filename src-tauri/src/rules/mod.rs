//! The Downloads screen: each channel's ordered rules and one-time batches.

use std::sync::Arc;

use fermata_core::archive::{ChannelId, SourceId};
use fermata_core::channels::{self, ChannelItemView};
use fermata_core::rules::{self, Action, BatchId, Condition, Kind, Rule, RuleId};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use fermata_core::youtube::catalog::members::SignedIn;

use crate::background::Background;
use fermata_core::youtube::playlists;

#[tauri::command]
#[specta::specta]
pub async fn channel_playlists(
    source: SourceId,
    background: State<'_, Arc<Background>>,
) -> Result<Vec<(String, String)>, String> {
    let background = background.inner().clone();
    blocking(move || playlists::choices(&mut background.playlist_transport(None), &source.id)).await
}

fn normalize(condition: &mut Condition) -> Result<(), String> {
    condition.playlists = condition
        .playlists
        .iter()
        .map(|p| playlists::id(p))
        .collect::<Result<_, _>>()?;
    condition.playlists.sort();
    condition.playlists.dedup();
    Ok(())
}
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
    Posts,
}

impl From<KindDto> for Kind {
    fn from(kind: KindDto) -> Self {
        match kind {
            KindDto::Videos => Self::Videos,
            KindDto::Shorts => Self::Shorts,
            KindDto::Live => Self::Live,
            KindDto::Posts => Self::Posts,
        }
    }
}

impl From<Kind> for KindDto {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Videos => Self::Videos,
            Kind::Shorts => Self::Shorts,
            Kind::Live => Self::Live,
            Kind::Posts => Self::Posts,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConditionDto {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    playlists: Vec<String>,
    /// `null` takes every linked YouTube channel, including ones linked later.
    sources: Option<Vec<SourceId>>,
    /// Empty takes every kind.
    kinds: Vec<KindDto>,
    /// The title contains at least one of these. Empty takes every title.
    words: Vec<String>,
}

impl From<ConditionDto> for Condition {
    fn from(condition: ConditionDto) -> Self {
        let mut kinds: Vec<Kind> = condition.kinds.into_iter().map(Kind::from).collect();
        kinds.sort();
        kinds.dedup();
        Self {
            playlists: condition.playlists,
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
            playlists: condition.playlists.clone(),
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
    /// The saved posts of the channel when the condition takes posts.
    posts: Option<u32>,
    /// Each playlist that the condition names, by ID.
    playlists: Vec<PlaylistStateDto>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistStateDto {
    id: String,
    /// The name as last read, `null` before the first read.
    name: Option<String>,
    /// Whether a complete read was recorded. The preview counts only what reads found.
    read: bool,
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
        for rule in &mut rules {
            normalize(&mut rule.condition)?;
        }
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
        let mut condition = Condition::from(condition);
        normalize(&mut condition)?;
        let preview = rules::preview(&archive, &workspace, channel, &condition).map_err(error)?;
        let catalog = archive.catalog();
        let airings = channels::airings(&workspace).map_err(error)?;
        let dates = workspace.dates().map_err(error)?;
        let listed = (catalog.channels.get(&channel))
            .map(|entry| channels::Listed::index(&entry.record))
            .unwrap_or_default();
        let posts = condition.takes_posts().then(|| {
            count(
                (catalog.posts.values())
                    .filter(|entry| entry.owner == channel)
                    .count(),
            )
        });
        let playlists = (condition.playlists.iter())
            .map(|id| {
                let record = playlists::current(&archive, &SourceId::youtube(id));
                PlaylistStateDto {
                    id: id.clone(),
                    name: record.map(|playlist| playlist.name.clone()),
                    read: record.is_some_and(|playlist| playlist.observed().is_some()),
                }
            })
            .collect();
        Ok(PreviewDto {
            posts,
            playlists,
            matched: count(preview.matched.len() + preview.unregistered),
            queueable: count(preview.queueable.len() + preview.unregistered),
            items: preview
                .matched
                .iter()
                .take(PREVIEW_LIMIT)
                .filter_map(|id| catalog.items.get(id))
                .map(|entry| {
                    let airing = airings.get(&entry.record.id()).copied();
                    channels::item_view(entry, &listed, airing, &dates)
                })
                .collect(),
        })
    })
    .await
}

/// Queues every item of a channel that meets `condition`, has no media, and was never queued, or
/// those among the `recent` newest matches.
/// While signed in, first lists the members-only uploads that the account can see.
#[tauri::command]
#[specta::specta]
#[expect(clippy::too_many_arguments, reason = "one per input and managed state")]
pub async fn start_batch(
    channel: ChannelId,
    condition: ConditionDto,
    quality: QualityDto,
    recent: Option<u32>,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
    signed_in: State<'_, Arc<SignedIn>>,
) -> Result<ChannelPlanDto, String> {
    let library = opened.inner().clone()?;
    let (downloads, background) = (downloads.inner().clone(), background.inner().clone());
    let signed_in = signed_in.inner().clone();
    blocking(move || {
        let mut condition: Condition = condition.into();
        normalize(&mut condition)?;
        if condition.takes_items() {
            list_members(&library, &signed_in, channel, &condition);
        } else {
            for id in &condition.playlists {
                background.read_playlist(&library, &downloads, id, Some(&condition))?;
            }
        }
        let (_, jobs) = {
            let archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            rules::start_batch(
                &archive,
                &mut workspace,
                channel,
                condition,
                quality.into(),
                recent.map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
                Timestamp::now(),
            )
            .map_err(error)?
        };
        for job in jobs {
            crate::diagnostics::queued(&job);
            downloads.ended(&library, job);
        }
        background.wake();
        plan(&library, channel)
    })
    .await
}

/// Lists the members-only uploads of the channel's sources that `condition` takes. A listing
/// that fails leaves the batch to the items already known.
fn list_members(
    library: &Library,
    signed_in: &SignedIn,
    channel: ChannelId,
    condition: &Condition,
) {
    let sources: Vec<SourceId> = lock(&library.archive)
        .catalog()
        .channels
        .get(&channel)
        .map(|entry| entry.record.sources().to_vec())
        .unwrap_or_default();
    for source in sources.iter().filter(|source| {
        condition
            .sources
            .as_ref()
            .is_none_or(|taken| taken.contains(source))
    }) {
        crate::channels::list_members(signed_in, library, channel, source, |_| {});
    }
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
        let (channel, cancelled) = {
            let mut workspace = lock(&library.workspace);
            let batch = workspace
                .batch(batch)
                .map_err(error)?
                .ok_or("the batch no longer exists")?;
            let cancelled = rules::stop_batch(&mut workspace, &batch).map_err(error)?;
            (batch.channel, cancelled)
        };
        for job in cancelled {
            downloads.ended(&library, job);
        }
        plan(&library, channel)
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

#[cfg(test)]
mod tests {
    use fermata_core::diagnostics::{Event, PollOutcome, Source};
    use fermata_core::youtube::account::SignedOut;

    use super::*;
    use crate::channels::tests::{MEMBERS_ONLY, Member, open, registered};

    #[test]
    fn a_batch_lists_members_only_uploads_of_the_sources_it_takes() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let known = |library: &Library| {
            let archive = lock(&library.archive);
            MEMBERS_ONLY
                .iter()
                .filter(|video| {
                    archive
                        .catalog()
                        .item_by_source(&SourceId::youtube(**video))
                        .is_some()
                })
                .count()
        };
        let other_source = Condition {
            sources: Some(vec![SourceId::youtube("UCsomeoneelse000000000000")]),
            ..Condition::default()
        };
        let member = Arc::new(Member::default());
        let signed_in = SignedIn::new(member.clone());
        list_members(&library, &signed_in, summary.id, &other_source);
        assert_eq!(
            member.requests.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        let signed_out = SignedIn::new(Arc::new(SignedOut));
        list_members(&library, &signed_out, summary.id, &Condition::default());
        assert_eq!(known(&library), 0);

        let logged = crate::diagnostics::capture(|| {
            list_members(&library, &signed_in, summary.id, &Condition::default());
        });
        assert_eq!(known(&library), MEMBERS_ONLY.len());
        // Each page logs as the members listing.
        let polls: Vec<_> = logged
            .iter()
            .filter_map(|event| match event {
                Event::Poll(poll) => Some((poll.source, poll.outcome, poll.requests)),
                _ => None,
            })
            .collect();
        assert_eq!(
            polls,
            [(Source::MembersScan, PollOutcome::Ok, 1); 2],
            "{logged:?}"
        );
        let (batch, _) = rules::start_batch(
            &lock(&library.archive),
            &mut lock(&library.workspace),
            summary.id,
            Condition::default(),
            QualityDto::Best.into(),
            None,
            Timestamp::now(),
        )
        .unwrap();
        assert_eq!(batch.items.len(), MEMBERS_ONLY.len());
    }
}
