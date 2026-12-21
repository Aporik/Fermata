//! The feed: items that discoveries classed new, across channels.

use std::cmp::Reverse;
use std::collections::HashMap;

use jiff::Timestamp;

use super::{ChannelError, ChannelItemView, Listed, item_view};
use crate::archive::{Archive, ChannelId, ItemId, order};
use crate::discovery::Class;
use crate::index::{self, Workspace};
use crate::youtube::catalog::Broadcast;

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct FeedItem {
    pub channel: ChannelId,
    pub channel_name: String,
    pub item: ChannelItemView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Airing {
    Live,
    Upcoming,
}

impl From<Broadcast> for Airing {
    fn from(broadcast: Broadcast) -> Self {
        match broadcast {
            Broadcast::Live => Self::Live,
            Broadcast::Upcoming { .. } => Self::Upcoming,
        }
    }
}

/// Items that the last tab listing showing them showed as live or upcoming.
pub fn airings(workspace: &Workspace) -> index::Result<HashMap<ItemId, Airing>> {
    Ok((workspace.discoveries()?.into_iter())
        .filter_map(|discovery| Some((discovery.item, discovery.broadcast?.into())))
        .collect())
}

/// Every new item, newest first. An item is as new as the earliest time its date allows, as
/// [`order::Dates`] gives it, or, when its date is unknown, the time Fermata first listed it.
pub fn feed(archive: &Archive, workspace: &Workspace) -> Result<Vec<FeedItem>, ChannelError> {
    let catalog = archive.catalog();
    let facts = workspace.item_facts()?;
    let infos = workspace.info_tabs()?;
    let mut listed = HashMap::new();
    let mut rows: Vec<(Timestamp, FeedItem)> = workspace
        .discoveries()?
        .into_iter()
        .filter(|discovery| discovery.class == Class::New)
        .filter_map(|discovery| {
            let entry = catalog.items.get(&discovery.item)?;
            let channel = catalog.channels.get(&entry.owner)?;
            let at = (facts.dates.of(&entry.record).as_ref())
                .and_then(order::earliest)
                .unwrap_or(discovery.first_seen);
            let airing = discovery.broadcast.map(Airing::from);
            let info = infos.get(&discovery.item).copied();
            let tab = (listed.entry(entry.owner))
                .or_insert_with(|| Listed::index(&channel.record))
                .kind(&entry.record, airing, info);
            Some((
                at,
                FeedItem {
                    channel: entry.owner,
                    channel_name: channel.record.name.clone(),
                    item: item_view(entry, tab, airing, &facts),
                },
            ))
        })
        .collect();
    rows.sort_by_key(|(at, row)| (Reverse(*at), row.item.id));
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}
