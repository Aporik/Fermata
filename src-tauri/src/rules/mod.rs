//! The Downloads screen: each channel's ordered rules and one-time batches.

use std::sync::Arc;

use fermata_core::archive::{ChannelId, SourceId};
use fermata_core::channels::{self, ChannelItemView};
use fermata_core::index::ChannelPlaylist;
use fermata_core::rules::{self, Action, BatchId, Condition, Kind, Rule, RuleId};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use fermata_core::youtube::catalog::members::SignedIn;

use crate::background::Background;
use fermata_core::youtube::playlists;

/// One playlist on a linked YouTube channel's Playlists tab.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPlaylistDto {
    id: String,
    name: String,
    /// The videos that the tab counts.
    videos: Option<u32>,
    /// Names the image that the tab showed, which `thumb` serves under `/channel-playlist/<id>`.
    /// `null` when it showed none.
    image: Option<String>,
}

impl From<ChannelPlaylist> for ChannelPlaylistDto {
    fn from(playlist: ChannelPlaylist) -> Self {
        Self {
            image: playlist.thumbnail.as_deref().map(channels::url_cache_key),
            id: playlist.id,
            name: playlist.name,
            videos: playlist.videos,
        }
    }
}

/// A listing that finished this recently stands in for a new read.
const LISTING_FRESH: SignedDuration = SignedDuration::from_mins(10);

/// The playlists of a linked YouTube channel as its Playlists tab last listed them, in its order.
/// `null` before the first complete read.
#[tauri::command]
#[specta::specta]
pub async fn saved_channel_playlists(
    source: SourceId,
    opened: State<'_, Opened>,
) -> Result<Option<Vec<ChannelPlaylistDto>>, String> {
    blocking(opened, move |library| {
        let saved = lock(&library.workspace).channel_playlists(&source);
        Ok(saved
            .map_err(error)?
            .map(|(list, _)| list.into_iter().map(Into::into).collect()))
    })
    .await
}

/// Reads the Playlists tab of a linked YouTube channel and keeps what it lists, unless a read
/// finished within [`LISTING_FRESH`]. The first request goes at once.
#[tauri::command]
#[specta::specta]
pub async fn channel_playlists(
    source: SourceId,
    opened: State<'_, Opened>,
    background: State<'_, Arc<Background>>,
) -> Result<Vec<ChannelPlaylistDto>, String> {
    let background = background.inner().clone();
    blocking(opened, move |library| {
        let saved = lock(&library.workspace).channel_playlists(&source);
        if let Some((list, read_at)) = saved.map_err(error)?
            && Timestamp::now() < read_at + LISTING_FRESH
        {
            return Ok(list.into_iter().map(Into::into).collect());
        }
        let listed = playlists::choices(&mut background.asked_transport(), &source.id)?;
        (lock(&library.workspace).set_channel_playlists(&source, &listed, Timestamp::now()))
            .map_err(error)?;
        Ok(listed.into_iter().map(Into::into).collect())
    })
    .await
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
use crate::channels::LinkedSourceDto;
use crate::media::{Library, Opened, blocking, error, lock};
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

/// A one-time batch to start.
#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BatchInputDto {
    condition: ConditionDto,
    quality: QualityDto,
    /// Takes only this many of the newest matches. `null` takes them all.
    recent: Option<u32>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BatchDto {
    id: BatchId,
    condition: ConditionDto,
    quality: QualityDto,
    total: u32,
    done: u32,
    /// Ended or cancelled.
    failed: u32,
    /// Waiting, running, or blocked.
    open: u32,
    /// Whether it still reads playlists before it queues what they add.
    reading: bool,
    /// How many of its playlists it failed to read.
    unread: u32,
}

/// What the download dialog shows of a channel.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPlanDto {
    id: ChannelId,
    name: String,
    sources: Vec<LinkedSourceDto>,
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
        sources: (record.sources().iter())
            .map(|source| LinkedSourceDto::read(&workspace, source))
            .collect::<Result<_, _>>()
            .map_err(error)?,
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
                    total: count(batch.items.len()),
                    done: progress.done,
                    failed: progress.failed,
                    open: progress.open,
                    reading: !batch.reading.is_empty(),
                    unread: count(batch.unread.len()),
                })
            })
            .collect::<Result<_, String>>()?,
    })
}

/// The rules and batches of a channel. `None` for one that is gone or links no YouTube channel.
#[tauri::command]
#[specta::specta]
pub async fn download_plan(
    channel: ChannelId,
    opened: State<'_, Opened>,
) -> Result<Option<ChannelPlanDto>, String> {
    blocking(opened, move |library| linked_plan(&library, channel)).await
}

fn linked_plan(library: &Library, channel: ChannelId) -> Result<Option<ChannelPlanDto>, String> {
    let linked = (lock(&library.archive).catalog().channels.get(&channel))
        .is_some_and(|entry| !entry.record.sources().is_empty());
    linked.then(|| plan(library, channel)).transpose()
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
    let background = background.inner().clone();
    blocking(opened, move |library| {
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
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let workspace = lock(&library.workspace);
        let mut condition = Condition::from(condition);
        normalize(&mut condition)?;
        let preview = rules::preview(&archive, &workspace, channel, &condition).map_err(error)?;
        let catalog = archive.catalog();
        let airings = channels::airings(&workspace).map_err(error)?;
        let shown = &preview.matched[..preview.matched.len().min(PREVIEW_LIMIT)];
        let facts = workspace.item_facts_of(shown).map_err(error)?;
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
            items: (shown.iter())
                .filter_map(|id| catalog.items.get(id))
                .map(|entry| {
                    let id = entry.record.id();
                    let airing = airings.get(&id).copied();
                    let tab = listed.kind(&entry.record, airing, facts.marks(id).tab);
                    channels::item_view(entry, tab, airing, &facts)
                })
                .collect(),
        })
    })
    .await
}

/// Starts each of `batches` that has something to queue: the items of a channel that meet its
/// condition, have no media, and were never queued. While signed in, first lists the members-only
/// uploads that the account can see, once for all of them. A batch on playlists starts before it
/// reads them, which the background does next.
#[tauri::command]
#[specta::specta]
pub async fn start_batches(
    channel: ChannelId,
    batches: Vec<BatchInputDto>,
    opened: State<'_, Opened>,
    downloads: State<'_, Arc<Downloads>>,
    background: State<'_, Arc<Background>>,
    signed_in: State<'_, Arc<SignedIn>>,
) -> Result<ChannelPlanDto, String> {
    let (downloads, background) = (downloads.inner().clone(), background.inner().clone());
    let signed_in = signed_in.inner().clone();
    blocking(opened, move |library| {
        let batches = batches
            .into_iter()
            .map(|batch| {
                let mut condition: Condition = batch.condition.into();
                normalize(&mut condition)?;
                let recent = batch
                    .recent
                    .map(|n| usize::try_from(n).unwrap_or(usize::MAX));
                Ok((condition, batch.quality, recent))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let subscribed = || {
            lock(&library.workspace)
                .is_subscribed(channel)
                .map_err(error)
        };
        let was_subscribed = subscribed()?;
        list_members(
            &library,
            &signed_in,
            channel,
            batches.iter().map(|(condition, ..)| condition),
        );
        for (condition, quality, recent) in batches {
            let started = {
                let archive = lock(&library.archive);
                let mut workspace = lock(&library.workspace);
                if was_subscribed && !workspace.is_subscribed(channel).map_err(error)? {
                    return Err("the channel was removed while its items were read".to_owned());
                }
                rules::start_batch(
                    &archive,
                    &mut workspace,
                    channel,
                    condition,
                    quality.into(),
                    recent,
                    Timestamp::now(),
                )
                .map_err(error)?
            };
            if let Some((_, jobs)) = started {
                jobs.iter().for_each(crate::diagnostics::queued);
                downloads.ended_all(&library, jobs);
            }
        }
        background.wake();
        plan(&library, channel)
    })
    .await
}

/// Lists the members-only uploads of the channel's sources that any of `conditions` takes items
/// from. A listing that fails leaves the batches to the items already known.
fn list_members<'a>(
    library: &Library,
    signed_in: &SignedIn,
    channel: ChannelId,
    conditions: impl Iterator<Item = &'a Condition> + Clone,
) {
    let sources: Vec<SourceId> = lock(&library.archive)
        .catalog()
        .channels
        .get(&channel)
        .map(|entry| entry.record.sources().to_vec())
        .unwrap_or_default();
    for source in sources.iter().filter(|source| {
        (conditions.clone()).any(|taken| taken.takes_items() && taken.takes_source(source))
    }) {
        crate::channels::list_members(signed_in, library, channel, source, |_| true);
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
    let downloads = downloads.inner().clone();
    blocking(opened, move |library| {
        let (channel, cancelled) = {
            let mut workspace = lock(&library.workspace);
            let batch = workspace
                .batch(batch)
                .map_err(error)?
                .ok_or("the batch no longer exists")?;
            let cancelled = rules::stop_batch(&mut workspace, &batch).map_err(error)?;
            (batch.channel, cancelled)
        };
        downloads.ended_all(&library, cancelled);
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
    blocking(opened, move |library| {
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
    use std::iter;

    use fermata_core::diagnostics::{Event, PollOutcome, Source};
    use fermata_core::index::SourceName;
    use fermata_core::youtube::account::SignedOut;

    use super::*;
    use crate::channels::tests::{MEMBERS_ONLY, Member, open, registered};

    #[test]
    fn a_plan_names_its_sources_once_the_workspace_knows_them() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let source = &summary.sources[0];
        let named = || {
            let plan = plan(&library, summary.id).unwrap();
            serde_json::to_value(plan).unwrap()["sources"].clone()
        };
        assert_eq!(
            named(),
            serde_json::json!([{"source": source, "name": null, "handle": null}])
        );
        let called = SourceName {
            name: "Creator".into(),
            handle: Some("@creator".into()),
        };
        (lock(&library.workspace).name_source(source, &called)).unwrap();
        assert_eq!(
            named(),
            serde_json::json!([{"source": source, "name": "Creator", "handle": "@creator"}])
        );
    }

    #[test]
    fn only_a_channel_that_links_a_source_has_a_plan_to_show() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let linked = registered(&library).id;
        let local = channels::register_local_channel(
            &mut lock(&library.archive),
            &mut lock(&library.workspace),
            "Local",
        )
        .unwrap();
        let shown = |channel| linked_plan(&library, channel).unwrap().map(|plan| plan.id);
        assert_eq!(shown(linked), Some(linked));
        assert_eq!(shown(local), None);
        assert_eq!(
            shown("00000000-0000-7000-8000-000000000000".parse().unwrap()),
            None
        );
    }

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
        list_members(&library, &signed_in, summary.id, iter::once(&other_source));
        assert_eq!(
            member.requests.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        let signed_out = SignedIn::new(Arc::new(SignedOut));
        list_members(
            &library,
            &signed_out,
            summary.id,
            iter::once(&Condition::default()),
        );
        assert_eq!(known(&library), 0);

        let logged = crate::diagnostics::capture(|| {
            // Two batches list the source once.
            let both = [Condition::default(), Condition::default()];
            list_members(&library, &signed_in, summary.id, both.iter());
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
        .unwrap()
        .unwrap();
        assert_eq!(batch.items.len(), MEMBERS_ONLY.len());
    }
}
