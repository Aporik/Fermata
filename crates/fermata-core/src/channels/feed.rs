//! The feed: items that discoveries classed new, across channels.

use std::cmp::Reverse;

use jiff::Timestamp;

use super::{ChannelError, ChannelItemView, item_view};
use crate::archive::{Archive, ChannelId, order};
use crate::discovery::Class;
use crate::index::Workspace;
use crate::youtube::catalog::Broadcast;

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct FeedItem {
    pub channel: ChannelId,
    pub channel_name: String,
    /// The stream's state as the last tab listing showed it.
    pub airing: Option<Airing>,
    pub item: ChannelItemView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Airing {
    Live,
    Upcoming,
}

/// Every new item, newest first. An item is as new as the earliest time it can have been
/// published, or, when its date is unknown, the time Fermata first listed it.
pub fn feed(archive: &Archive, workspace: &Workspace) -> Result<Vec<FeedItem>, ChannelError> {
    let catalog = archive.catalog();
    let mut rows: Vec<(Timestamp, FeedItem)> = workspace
        .discoveries()?
        .into_iter()
        .filter(|discovery| discovery.class == Class::New)
        .filter_map(|discovery| {
            let entry = catalog.items.get(&discovery.item)?;
            let channel = catalog.channels.get(&entry.owner)?;
            let at = entry
                .record
                .published
                .as_ref()
                .and_then(order::earliest)
                .unwrap_or(discovery.first_seen);
            Some((
                at,
                FeedItem {
                    channel: entry.owner,
                    channel_name: channel.record.name.clone(),
                    airing: discovery.broadcast.map(|broadcast| match broadcast {
                        Broadcast::Live => Airing::Live,
                        Broadcast::Upcoming { .. } => Airing::Upcoming,
                    }),
                    item: item_view(entry),
                },
            ))
        })
        .collect();
    rows.sort_by_key(|(at, row)| (Reverse(*at), row.item.id));
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}
