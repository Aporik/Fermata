//! Ordered channel rules that queue new items, and one-time batches that queue old ones. The
//! `Downloads` row of the roadmap holds the decisions.
//!
//! An item that becomes [`Class::New`](crate::discovery::Class::New) waits for [`apply`], which the
//! monitor calls on every step. The first rule of the item's channel that matches decides it, once,
//! and once more when its broadcast starts.
//! A batch freezes its matching items when it starts and queues them all in one Workspace
//! transaction, so a restart resumes it through the queue alone.

#[cfg(test)]
mod tests;

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::archive::{self, Archive, Channel, ChannelId, Item, ItemEntry, ItemId, SourceId, Tab};
use crate::channels::live_videos;
use crate::index::Workspace;
use crate::library::fold;
use crate::promotion;
use crate::queue::{self, Job, Origin, Purpose, Result, State};
use crate::youtube::download::Quality;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(transparent)]
pub struct RuleId(#[cfg_attr(feature = "specta", specta(type = u32))] pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(transparent)]
pub struct BatchId(#[cfg_attr(feature = "specta", specta(type = u32))] pub i64);

/// Which kind of channel content a condition takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Videos,
    Shorts,
    Live,
    Posts,
}

impl From<Tab> for Kind {
    fn from(tab: Tab) -> Self {
        match tab {
            Tab::Videos => Self::Videos,
            Tab::Shorts => Self::Shorts,
            Tab::Live => Self::Live,
        }
    }
}

impl Kind {
    /// Whether this kind names a video/Short/live tab rather than community posts.
    pub fn is_item(self) -> bool {
        matches!(self, Self::Videos | Self::Shorts | Self::Live)
    }
}

/// Which items or posts of a channel a rule or a batch takes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    /// Nonempty selects playlist membership instead of channel tab listings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub playlists: Vec<String>,
    /// The linked YouTube channels whose listings count. `None` takes every linked channel,
    /// including ones linked later.
    pub sources: Option<Vec<SourceId>>,
    /// The kinds taken. Empty takes every video, Short, and live tab (never posts).
    pub kinds: Vec<Kind>,
    /// The title contains at least one of these, folded as search folds. Empty takes every title.
    pub words: Vec<String>,
}

/// Whether an item meets a condition, given what the listings have shown so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    Yes,
    No,
    /// The condition names sources or kinds, and no tab has listed the item yet, as when only
    /// the feed has.
    Unknown,
}

impl Condition {
    pub(crate) fn takes_title(&self, title: &str) -> bool {
        if self.words.is_empty() {
            return true;
        }
        let title = fold(title);
        self.words.iter().any(|word| title.contains(&fold(word)))
    }

    /// Whether this condition explicitly asks to collect community posts.
    pub fn takes_posts(&self) -> bool {
        self.playlists.is_empty() && self.kinds.contains(&Kind::Posts)
    }

    /// Whether this condition can match any video, Short, or live item on a channel.
    pub fn takes_items(&self) -> bool {
        self.playlists.is_empty()
            && (self.kinds.is_empty() || self.kinds.iter().any(|kind| kind.is_item()))
    }

    /// Whether this condition covers `source`.
    pub fn takes_source(&self, source: &SourceId) -> bool {
        self.sources
            .as_ref()
            .is_none_or(|sources| sources.contains(source))
    }

    /// Whether `item` meets this condition. `listed` holds each linked source and tab whose
    /// listing contains it.
    pub fn check(&self, item: &Item, listed: &[(&SourceId, Tab)]) -> Match {
        if !self.takes_items() || !self.takes_title(&item.title) {
            return Match::No;
        }
        if self.sources.as_ref().is_some_and(Vec::is_empty) {
            return Match::No;
        }
        if self.sources.is_none() && self.kinds.is_empty() {
            return Match::Yes;
        }
        if listed.is_empty() {
            return Match::Unknown;
        }
        let takes = |(source, tab): &(&SourceId, Tab)| {
            self.takes_source(source)
                && (self.kinds.is_empty() || self.kinds.contains(&Kind::from(*tab)))
        };
        if listed.iter().any(takes) {
            Match::Yes
        } else {
            Match::No
        }
    }
}

/// Whether `rules` turn on automatic post collection for `source`: the first rule naming `Posts`
/// for `source` must save rather than skip.
pub fn collects_posts(rules: &[Rule], source: &SourceId) -> bool {
    rules
        .iter()
        .find(|rule| rule.condition.takes_posts() && rule.condition.takes_source(source))
        .is_some_and(|rule| matches!(rule.action, Action::Save(_)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Save(Quality),
    /// Leaves the item alone, so later rules never see it.
    Skip,
}

/// One rule of a channel. Rules earlier in the channel's list come first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: RuleId,
    pub condition: Condition,
    pub action: Action,
}

/// A one-time save of the items that matched a condition when it started, or when it read the
/// playlists the condition names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub id: BatchId,
    pub channel: ChannelId,
    pub condition: Condition,
    pub quality: Quality,
    pub created: Timestamp,
    /// The items it queued, each read's newest first.
    pub items: Vec<ItemId>,
    /// How many of the newest matches it takes. `None` takes all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent: Option<usize>,
    /// The playlists of its condition that it reads before it queues what they add, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reading: Vec<String>,
    /// The playlists whose read failed. It took what the Archive last recorded of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<String>,
}

/// The first rule that decides `item`. `None` when an earlier rule cannot tell yet, so the item
/// waits for a listing that says more. `Some(None)` when no rule matches.
pub fn first_match<'a>(
    rules: &'a [Rule],
    item: &Item,
    listed: &[(&SourceId, Tab)],
) -> Option<Option<&'a Rule>> {
    for rule in rules {
        match rule.condition.check(item, listed) {
            Match::Yes => return Some(Some(rule)),
            Match::No => {}
            Match::Unknown => return None,
        }
    }
    Some(None)
}

/// Decides every new or starting item that waits for its channel's rules, and queues the ones whose
/// first matching rule saves them. Also turns each waiting media save, of any origin, of an item
/// that a Live tab now lists as airing into a recording. Returns the jobs it queued or turned.
pub fn apply(archive: &Archive, workspace: &mut Workspace, now: Timestamp) -> Result<Vec<Job>> {
    workspace.atomically(|workspace| decide(archive, workspace, now))
}

fn decide(archive: &Archive, workspace: &mut Workspace, now: Timestamp) -> Result<Vec<Job>> {
    let catalog = archive.catalog();
    let mut channels: HashMap<ChannelId, (Vec<Rule>, Listings)> = HashMap::new();
    let mut queued = Vec::new();
    for item in workspace.pending_discoveries()? {
        let found = catalog.items.get(&item).and_then(|entry| {
            let channel = catalog.channels.get(&entry.owner)?;
            Some((entry, &channel.record))
        });
        let Some((entry, channel)) = found else {
            workspace.settle_discovery(item)?;
            continue;
        };
        let cached = match channels.entry(entry.owner) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(slot) => {
                slot.insert((workspace.rules(entry.owner)?, Listings::index(channel)))
            }
        };
        let (rules, listings) = &*cached;
        let listed = listings.get(&entry.record);
        let Some(decided) = first_match(rules, &entry.record, listed) else {
            continue;
        };
        if let Some(Rule {
            id,
            action: Action::Save(quality),
            ..
        }) = decided
            && entry.record.versions().is_empty()
        {
            let origin = Origin::Rule(*id);
            let live_tab = listed.iter().any(|(_, tab)| *tab == Tab::Live);
            let purpose = Purpose::save(workspace, item, live_tab)?;
            if purpose == Purpose::Record {
                queued.extend(queue::record_new(workspace, item, *quality, origin, now)?);
            } else {
                let job = queue::enqueue(workspace, item, purpose, *quality, origin, now)?;
                if job.origin == origin && job.state == State::Waiting {
                    queued.push(job);
                }
            }
        }
        workspace.settle_discovery(item)?;
    }
    // A save that waits for an item a Live tab now lists as airing records it instead. A running
    // save converts once it fails as not ready, and a Premiere, which no Live tab lists, stays.
    for job in workspace.waiting_saves_of_airing()? {
        // A batch keeps its saves, which its progress and its stop button track.
        if matches!(job.origin, Origin::Batch(_)) {
            continue;
        }
        let Some(entry) = catalog.items.get(&job.item) else {
            continue;
        };
        let Some(channel) = catalog.channels.get(&entry.owner) else {
            continue;
        };
        let live_tab = (entry.record.source())
            .is_some_and(|video| live_videos(&channel.record).any(|id| id == video.id));
        if live_tab
            && entry.record.versions().is_empty()
            && let Some(record) = queue::record_instead(workspace, &job, now)?
        {
            queued.push(record);
        }
    }
    Ok(queued)
}

/// What a save by hand came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saving {
    /// The item's recording or media save.
    Queued(Job),
    /// The item's promotion, with its job unless it waits for a read of the watch page.
    Promoted(Option<Job>),
}

/// Saves `item` in `quality` as the person asks. An item is only ever got once: its open recording
/// or its promotion takes the save, and a step of theirs that waits runs now. Otherwise it is
/// recorded while a Live tab lists it as live or upcoming, and its media is saved when not. A
/// recording that missed the stream left a media save, which runs now even while a Live tab lists
/// the stream again, since that listing can lag behind the end.
pub fn save(
    archive: &Archive,
    workspace: &mut Workspace,
    item: ItemId,
    quality: Quality,
    now: Timestamp,
) -> Result<Saving> {
    workspace.atomically(|workspace| {
        workspace.show_room(item)?;
        let record = workspace.job(item, Purpose::Record)?;
        let recording = record.as_ref().is_some_and(|job| job.state.is_open());
        if !recording && promotion::gets_media(workspace, item)? {
            let job = promotion::join(archive, workspace, item, quality, now)?;
            return Ok(Saving::Promoted(job));
        }
        let waits =
            (workspace.job(item, Purpose::Media)?).is_some_and(|save| save.state == State::Waiting);
        let purpose = if recording {
            Purpose::Record
        } else {
            save_purpose(archive, workspace, item)?
        };
        if purpose == Purpose::Record && !recording && record.is_some() && waits {
            queue::enqueue(workspace, item, Purpose::Media, quality, Origin::User, now)?;
        }
        let job = queue::enqueue(workspace, item, purpose, quality, Origin::User, now)?;
        Ok(Saving::Queued(job))
    })
}

/// What saving `item` queues: a recording while a Live tab lists it as live or upcoming, and a
/// save of its media otherwise.
pub fn save_purpose(archive: &Archive, workspace: &Workspace, item: ItemId) -> Result<Purpose> {
    let catalog = archive.catalog();
    let live_tab = catalog.items.get(&item).is_some_and(|entry| {
        catalog.channels.get(&entry.owner).is_some_and(|channel| {
            Listings::index(&channel.record)
                .get(&entry.record)
                .iter()
                .any(|(_, tab)| *tab == Tab::Live)
        })
    });
    Purpose::save(workspace, item, live_tab)
}

/// What [`preview`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// Matched playlist videos whose item will be created when the batch starts.
    pub unregistered: usize,
    /// Every item that matches, newest first.
    pub matched: Vec<ItemId>,
    /// The matched items that a batch would queue: without media and never queued.
    pub queueable: Vec<ItemId>,
}

/// The items of `channel` that meet `condition` now, newest first. A hidden one meets none.
pub fn preview(
    archive: &Archive,
    workspace: &Workspace,
    channel: ChannelId,
    condition: &Condition,
) -> Result<Preview> {
    let catalog = archive.catalog();
    let Some(record) = catalog.channels.get(&channel).map(|entry| &entry.record) else {
        return Ok(Preview {
            unregistered: 0,
            matched: Vec::new(),
            queueable: Vec::new(),
        });
    };
    if !condition.playlists.is_empty() {
        return crate::youtube::playlists::preview(archive, workspace, condition);
    }
    let listings = Listings::index(record);
    let rooms = workspace.empty_rooms()?;
    let mut entries: Vec<&ItemEntry> = catalog
        .items
        .values()
        .filter(|entry| entry.owner == channel && !catalog.is_hidden(entry.record.id()))
        .filter(|entry| !rooms.contains(&entry.record.id()))
        .filter(|entry| condition.check(&entry.record, listings.get(&entry.record)) == Match::Yes)
        .collect();
    let dates = workspace.dates()?;
    archive::order::sort_newest_first(record, &mut entries, |entry| &entry.record, &dates);
    let matched: Vec<ItemId> = entries.iter().map(|entry| entry.record.id()).collect();
    Ok(Preview {
        unregistered: 0,
        queueable: queueable(archive, workspace, &matched)?,
        matched,
    })
}

/// Those of `items` that are in the catalog without media and were never queued, in their order.
pub(crate) fn queueable(
    archive: &Archive,
    workspace: &Workspace,
    items: &[ItemId],
) -> Result<Vec<ItemId>> {
    let known = &archive.catalog().items;
    let mut unsaved: Vec<ItemId> = (items.iter().copied())
        .filter(|item| (known.get(item)).is_some_and(|entry| entry.record.versions().is_empty()))
        .collect();
    // A recording or its promotion already gets the item its media.
    let gets_media = [Purpose::Media, Purpose::Record, Purpose::Promote];
    let queued = workspace.queued_among(&unsaved, &gets_media)?;
    unsaved.retain(|item| !queued.contains(item));
    Ok(unsaved)
}

impl Batch {
    /// The items that meet its condition, have no media, were never queued, and are not its own,
    /// newest first. With `recent`, only those among that many of the newest matches, queued
    /// before or not, and none while it still reads playlists.
    fn lacking(&self, archive: &Archive, workspace: &Workspace) -> Result<Vec<ItemId>> {
        if self.recent.is_some() && !self.reading.is_empty() {
            return Ok(Vec::new());
        }
        let found = preview(archive, workspace, self.channel, &self.condition)?;
        let mut items = found.queueable;
        if let Some(recent) = self.recent {
            let newest: HashSet<ItemId> = found.matched.into_iter().take(recent).collect();
            items.retain(|item| newest.contains(item));
        }
        // An item whose job is gone counts as failed, and stays so.
        items.retain(|item| !self.items.contains(item));
        Ok(items)
    }

    /// Queues the media of `items` for this batch and adds them to its items.
    fn queue(
        &mut self,
        workspace: &mut Workspace,
        items: Vec<ItemId>,
        now: Timestamp,
    ) -> Result<Vec<Job>> {
        let origin = Origin::Batch(self.id);
        let jobs = (items.iter())
            .map(|item| queue::enqueue(workspace, *item, Purpose::Media, self.quality, origin, now))
            .collect::<Result<_>>()?;
        self.items.extend(items);
        Ok(jobs)
    }
}

/// Queues every item of `channel` that meets `condition`, has no media, and was never queued,
/// newest first, in one Workspace transaction. `recent` takes only that many of the newest matches,
/// queued before or not. A condition on playlists leaves the batch to read them, through
/// [`batch_read`]. Until then it queues what the Archive last recorded of them, or nothing when it
/// takes only the newest. `None` when there is nothing to queue, collect, or read.
pub fn start_batch(
    archive: &Archive,
    workspace: &mut Workspace,
    channel: ChannelId,
    condition: Condition,
    quality: Quality,
    recent: Option<usize>,
    now: Timestamp,
) -> Result<Option<(Batch, Vec<Job>)>> {
    let post_sources: Vec<SourceId> = if condition.takes_posts() {
        archive
            .catalog()
            .channels
            .get(&channel)
            .map(|entry| {
                entry
                    .record
                    .sources()
                    .iter()
                    .filter(|source| condition.takes_source(source))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut batch = Batch {
        id: BatchId(0),
        channel,
        reading: condition.playlists.clone(),
        condition,
        quality,
        created: now,
        items: Vec::new(),
        recent,
        unread: Vec::new(),
    };
    let items = batch.lacking(archive, workspace)?;
    if items.is_empty() && post_sources.is_empty() && batch.reading.is_empty() {
        return Ok(None);
    }
    let post_ids: Vec<_> = if !post_sources.is_empty() {
        archive
            .catalog()
            .posts
            .iter()
            .filter(|(_, entry)| entry.owner == channel)
            .map(|(id, _)| *id)
            .collect()
    } else {
        Vec::new()
    };
    workspace.atomically(|workspace| {
        workspace.insert_batch(&mut batch)?;
        let jobs = batch.queue(workspace, items, now)?;
        workspace.update_batch(&batch)?;
        for source in &post_sources {
            workspace.queue_posts_one_time(source)?;
        }
        for post in &post_ids {
            workspace.reopen_post_image_jobs(*post, now)?;
        }
        Ok(Some((batch, jobs)))
    })
}

/// Records that batch `id` read `playlist`, or that the read failed when `read` is false, and
/// queues the matches it lacks. `None` when the batch is gone or no longer reads `playlist`.
pub fn batch_read(
    archive: &Archive,
    workspace: &mut Workspace,
    id: BatchId,
    playlist: &str,
    read: bool,
    now: Timestamp,
) -> Result<Option<Vec<Job>>> {
    workspace.atomically(|workspace| {
        let Some(mut batch) = workspace.batch(id)? else {
            return Ok(None);
        };
        let Some(at) = batch.reading.iter().position(|p| p == playlist) else {
            return Ok(None);
        };
        batch.reading.remove(at);
        if !read {
            batch.unread.push(playlist.to_owned());
        }
        let items = batch.lacking(archive, workspace)?;
        let jobs = batch.queue(workspace, items, now)?;
        workspace.update_batch(&batch)?;
        Ok(Some(jobs))
    })
}

/// How far a batch got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: u32,
    /// Ended or cancelled.
    pub failed: u32,
    /// Waiting, running, or blocked.
    pub open: u32,
}

pub fn progress(workspace: &Workspace, batch: &Batch) -> Result<Progress> {
    // An item whose job is gone counts as failed too.
    let mut progress = Progress {
        failed: u32::try_from(batch.items.len()).unwrap_or(u32::MAX),
        ..Progress::default()
    };
    for (state, count) in workspace.count_jobs(&batch.items, Purpose::Media)? {
        let kept = match state {
            State::Done => &mut progress.done,
            state if state.is_open() => &mut progress.open,
            _ => continue,
        };
        *kept += count;
        progress.failed -= count;
    }
    Ok(progress)
}

/// Cancels the batch's jobs that are not running, including retries of an item's chat or
/// attachments alone, and returns them. Jobs that another origin took over stay.
pub fn stop_batch(workspace: &mut Workspace, batch: &Batch) -> Result<Vec<Job>> {
    workspace.atomically(|workspace| {
        if !batch.reading.is_empty() {
            let mut stopped = batch.clone();
            stopped.reading.clear();
            workspace.update_batch(&stopped)?;
        }
        let mut cancelled = Vec::new();
        for item in &batch.items {
            for purpose in [Purpose::Media, Purpose::Attachments, Purpose::Chat] {
                let owned = workspace
                    .job(*item, purpose)?
                    .is_some_and(|job| job.origin == Origin::Batch(batch.id));
                if owned
                    && let Some(job) = queue::cancel(workspace, *item, purpose)?
                    && job.state == State::Cancelled
                {
                    cancelled.push(job);
                }
            }
        }
        Ok(cancelled)
    })
}

/// Each linked source and tab whose listing contains an item, for every item of one channel.
struct Listings<'a>(HashMap<&'a str, Vec<(&'a SourceId, Tab)>>);

impl<'a> Listings<'a> {
    fn index(channel: &'a Channel) -> Self {
        let mut index: HashMap<&str, Vec<_>> = HashMap::new();
        for order in channel.orders() {
            for video in &order.videos {
                index
                    .entry(video.as_str())
                    .or_default()
                    .push((&order.source, order.tab));
            }
        }
        Self(index)
    }

    fn get(&self, item: &Item) -> &[(&'a SourceId, Tab)] {
        item.source()
            .and_then(|video| self.0.get(video.id.as_str()))
            .map_or(&[], Vec::as_slice)
    }
}
