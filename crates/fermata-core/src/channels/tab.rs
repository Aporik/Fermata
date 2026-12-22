//! Which of a channel's tabs an item belongs to: `동영상`, `라이브`, or `Shorts`.

use std::collections::HashMap;

use super::Airing;
use crate::archive::{Archive, Channel, Item, ItemEntry, Tab};
use crate::index::{self, Workspace};

/// The videos that a channel's tabs list. A video in several belongs to Live before Shorts before
/// Videos.
#[derive(Default)]
pub struct Listed<'a>(HashMap<&'a str, Tab>);

impl<'a> Listed<'a> {
    pub fn index(channel: &'a Channel) -> Self {
        let mut orders: Vec<_> = channel.orders().iter().collect();
        // `Tab` sorts in that order, and the last one stays.
        orders.sort_by_key(|order| order.tab);
        Self(
            (orders.into_iter())
                .flat_map(|order| (order.videos.iter()).map(|id| (id.as_str(), order.tab)))
                .collect(),
        )
    }

    /// The tab that `item` belongs to. `said` is what [`Marks::tab`](index::Marks::tab)
    /// holds of it. An item that nothing tells counts as an upload.
    pub fn kind(&self, item: &Item, airing: Option<Airing>, said: Option<Tab>) -> Tab {
        Tab::of(item, self.tab(item), airing.is_some(), said)
    }

    /// The tab that lists the item.
    pub(super) fn tab(&self, item: &Item) -> Option<Tab> {
        (item.source()).and_then(|video| self.0.get(video.id.as_str()).copied())
    }
}

/// The tab that the item belongs to, as [`Listed::kind`] says.
pub fn kind_of(archive: &Archive, workspace: &Workspace, entry: &ItemEntry) -> index::Result<Tab> {
    let id = entry.record.id();
    let airing = (workspace.discovery(id)?)
        .and_then(|discovery| discovery.broadcast)
        .map(Airing::from);
    let listed = (archive.catalog().channels.get(&entry.owner))
        .map(|channel| Listed::index(&channel.record))
        .unwrap_or_default();
    Ok(listed.kind(&entry.record, airing, workspace.said_tab(id)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::SourceId;

    #[test]
    fn a_video_belongs_to_live_before_shorts_before_videos() {
        let source = SourceId::youtube("UC0123456789abcdefghij_-");
        let mut channel = Channel::new("Name", vec![source.clone()]);
        for (tab, videos) in [
            (Tab::Live, vec!["live"]),
            (Tab::Videos, vec!["live", "short", "video"]),
            (Tab::Shorts, vec!["live", "short"]),
        ] {
            let videos = videos.into_iter().map(str::to_owned).collect();
            channel.set_order(source.clone(), tab, videos);
        }
        let listed = Listed::index(&channel);
        for (video, tab) in [
            ("live", Tab::Live),
            ("short", Tab::Shorts),
            ("video", Tab::Videos),
            ("unlisted", Tab::Videos),
        ] {
            let item = Item::new("", Some(SourceId::youtube(video)));
            assert_eq!(listed.kind(&item, None, None), tab, "{video}");
        }
    }

    #[test]
    fn a_listing_outranks_the_info_which_outranks_a_start() {
        let source = SourceId::youtube("UC0123456789abcdefghij_-");
        let mut channel = Channel::new("Name", vec![source.clone()]);
        channel.set_order(source, Tab::Videos, vec!["listed".into()]);
        let listed = Listed::index(&channel);
        let started = |video| {
            let mut item = Item::new("", Some(SourceId::youtube(video)));
            item.keep_started("2026-01-01T00:00:00Z".parse().unwrap());
            item
        };
        let info = Some(Tab::Shorts);
        assert_eq!(listed.kind(&started("listed"), None, info), Tab::Videos);
        assert_eq!(listed.kind(&started("other"), None, info), Tab::Shorts);
        assert_eq!(listed.kind(&started("other"), None, None), Tab::Live);
        // Only a Premiere airs while a Videos tab lists it.
        let airing = Some(Airing::Live);
        assert_eq!(listed.kind(&started("listed"), airing, None), Tab::Videos);
        assert_eq!(listed.kind(&started("other"), airing, info), Tab::Live);
    }
}
