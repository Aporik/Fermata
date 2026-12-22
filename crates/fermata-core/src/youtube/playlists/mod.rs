//! Complete playlist observations and saves through the ordinary item queue.
mod reader;
pub use reader::{choices, confirmed, id};

use crate::archive::{
    Archive, Channel, Item, ItemId, Playlist, SourceId,
    playlist::{Availability, Entry},
};
use crate::index::{self, Workspace};
use crate::queue::{self, Job, Origin, Purpose};
use crate::rules::{self, Action, Condition, Preview, Rule};
use crate::youtube::catalog::Error;
use jiff::{SignedDuration, Timestamp};
use std::collections::{HashMap, HashSet};

pub fn current<'a>(archive: &'a Archive, source: &SourceId) -> Option<&'a Playlist> {
    let catalog = archive.catalog();
    Some(
        &catalog
            .playlists
            .get(&catalog.playlist_by_source(source)?)?
            .record,
    )
}

pub fn next(
    archive: &Archive,
    workspace: &Workspace,
    retries: &HashMap<String, Timestamp>,
) -> index::Result<Option<(Timestamp, String)>> {
    let mut due = None;
    for rule in workspace.playlist_rules()? {
        for id in rule.condition.playlists {
            let observed = current(archive, &SourceId::youtube(&id)).and_then(Playlist::observed);
            let at = observed.map_or(Timestamp::UNIX_EPOCH, |t| {
                t + SignedDuration::from_hours(24)
            });
            let candidate = (at.max(*retries.get(&id).unwrap_or(&at)), id);
            if due.as_ref().is_none_or(|other| candidate < *other) {
                due = Some(candidate)
            }
        }
    }
    Ok(due)
}

pub fn following(workspace: &Workspace, id: &str) -> index::Result<bool> {
    Ok(workspace.automation()?
        && workspace
            .playlist_rules()?
            .iter()
            .any(|r| r.condition.playlists.iter().any(|p| p == id)))
}

fn eligible(archive: &Archive, workspace: &Workspace, id: ItemId) -> index::Result<bool> {
    if !archive
        .catalog()
        .items
        .get(&id)
        .is_some_and(|e| e.record.versions().is_empty())
    {
        return Ok(false);
    }
    for purpose in [Purpose::Media, Purpose::Record, Purpose::Promote] {
        if workspace.job(id, purpose)?.is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn matches(condition: &Condition, playlist: &Playlist, entry: &Entry) -> bool {
    condition.playlists.contains(&playlist.source().id)
        && entry.availability == Availability::Available
        && entry
            .title
            .as_ref()
            .is_some_and(|title| condition.takes_title(title))
}

pub(crate) fn preview(
    archive: &Archive,
    workspace: &Workspace,
    condition: &Condition,
) -> index::Result<Preview> {
    let mut result = Preview {
        unregistered: 0,
        matched: vec![],
        queueable: vec![],
    };
    let mut seen = HashSet::new();
    for source in &condition.playlists {
        if let Some(playlist) = current(archive, &SourceId::youtube(source)) {
            for entry in playlist.entries() {
                if matches(condition, playlist, entry) && seen.insert(&entry.video) {
                    let Some(id) = archive
                        .catalog()
                        .item_by_source(&SourceId::youtube(&entry.video))
                    else {
                        result.unregistered += 1;
                        continue;
                    };
                    if archive.catalog().is_hidden(id) {
                        continue;
                    }
                    result.matched.push(id);
                    if eligible(archive, workspace, id)? {
                        result.queueable.push(id)
                    }
                }
            }
        }
    }
    Ok(result)
}

fn ensure_item(
    archive: &mut Archive,
    workspace: &mut Workspace,
    entry: &Entry,
) -> Result<ItemId, Error> {
    let video = SourceId::youtube(&entry.video);
    if let Some(id) = archive.catalog().item_by_source(&video) {
        return Ok(id);
    }
    let uploader = entry
        .uploader
        .as_ref()
        .expect("validated before creating items");
    let source = SourceId::youtube(uploader);
    let owner = if let Some(id) = archive.catalog().channel_by_source(&source) {
        id
    } else {
        let channel = Channel::new(uploader, vec![source]);
        let _saved = archive.create_channel(&channel, workspace)?;
        channel.id()
    };
    let item = Item::new(entry.title.as_deref().unwrap_or(&entry.video), Some(video));
    let _saved = archive.create_item(owner, &item, None, &[], workspace)?;
    Ok(item.id())
}

fn additions<'a>(
    old: Option<&Playlist>,
    playlist: &'a Playlist,
) -> impl Iterator<Item = (&'a Entry, bool)> {
    let mut previous: HashMap<&str, Vec<Availability>> = HashMap::new();
    if let Some(old) = old {
        for entry in old.entries().iter().rev() {
            previous
                .entry(&entry.video)
                .or_default()
                .push(entry.availability);
        }
    }
    playlist.entries().iter().map(move |entry| {
        let was = previous.get_mut(entry.video.as_str()).and_then(Vec::pop);
        (
            entry,
            old.is_some()
                && was != Some(Availability::Available)
                && entry.availability == Availability::Available,
        )
    })
}

/// The caller holds both locks and has verified the baseline is still current.
pub fn commit(
    archive: &mut Archive,
    workspace: &mut Workspace,
    playlist: &Playlist,
    batch: Option<&Condition>,
) -> Result<Vec<Job>, Error> {
    let rules = if workspace.automation()? {
        workspace.playlist_rules()?
    } else {
        vec![]
    };
    let old = current(archive, playlist.source()).cloned();
    let mut selected = vec![];
    for (entry, added) in additions(old.as_ref(), playlist) {
        let rule = added
            .then(|| {
                rules
                    .iter()
                    .find(|r| matches(&r.condition, playlist, entry))
            })
            .flatten();
        let save = if let Some(Rule {
            id,
            action: Action::Save(quality),
            ..
        }) = rule
        {
            Some((*id, *quality))
        } else {
            None
        };
        if save.is_none() && !batch.is_some_and(|c| matches(c, playlist, entry)) {
            continue;
        }
        if entry.uploader.is_none()
            && archive
                .catalog()
                .item_by_source(&SourceId::youtube(&entry.video))
                .is_none()
        {
            return Err(Error::Response {
                request: reader::request(playlist.source()),
                reason: "missing uploader".into(),
            });
        }
        selected.push((entry, save));
    }
    let mut planned = vec![];
    for (entry, save) in selected {
        let item = ensure_item(archive, workspace, entry)?;
        if let Some((id, quality)) = save {
            let purpose = rules::save_purpose(archive, workspace, item)?;
            planned.push((item, purpose, quality, id));
        }
    }
    // Keep the previous baseline until the queue accepts all saves. Re-reading after a
    // failed Archive write is safe because enqueue never resets an existing rule job.
    let queued = workspace.atomically(|workspace| {
        let mut jobs = vec![];
        for (item, purpose, quality, id) in planned {
            if eligible(archive, workspace, item)? {
                jobs.push(queue::enqueue(
                    workspace,
                    item,
                    purpose,
                    quality,
                    Origin::Rule(id),
                    Timestamp::now(),
                )?);
            }
        }
        Ok::<_, index::Error>(jobs)
    })?;
    let _saved = archive.save_playlist(playlist, workspace)?;
    Ok(queued)
}

#[cfg(test)]
mod tests;
