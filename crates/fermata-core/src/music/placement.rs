//! Where setlist times land on the clock a player plays: the item's clock, or the online video's
//! own seconds.

use serde::Deserialize;

use crate::archive::music::{SetlistTime, Timebase};
use crate::archive::{Clock, Item, Origin, Version};

/// The clock a player plays, on which a view places times and the person's edits write them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum On {
    /// The item's clock, as the local player plays it.
    #[default]
    Item,
    /// The online video's own seconds, as an embed plays it.
    Remote,
}

impl On {
    /// The clock the person's edits write times on.
    pub(super) fn timebase(self) -> Timebase {
        match self {
            Self::Item => Timebase::Item,
            Self::Remote => Timebase::RemoteVod,
        }
    }
}

/// Seconds on `on` at `time`, where measured maps place it. Times reach the online video through
/// the item's clock and the map of the video's saved copy, which keeps the video's own seconds.
/// A time before the item's start places at its start. A written `end` is exclusive, so it maps
/// through the span it closes, which at a cut differs from the next one's start.
pub fn place(item: &Item, time: SetlistTime, on: On, end: bool) -> Option<f64> {
    let remote = || remote_version(item);
    let on_item = match time.clock {
        Timebase::RemoteVod if on == On::Remote => return Some(time.seconds),
        Timebase::Version(id) if on == On::Remote && remote().is_some_and(|v| v.id == id) => {
            return Some(time.seconds);
        }
        Timebase::Item => time.seconds,
        Timebase::Version(id) => {
            let version = item.versions().iter().find(|v| v.id == id)?;
            to_item(item.clock_map(version), time.seconds, end)?.max(0.0)
        }
        Timebase::RemoteVod => to_item(item.clock_map(remote()?), time.seconds, end)?.max(0.0),
    };
    match on {
        On::Item => Some(on_item),
        On::Remote => to_version(item.clock_map(remote()?), on_item, end),
    }
}

/// The latest processed VOD or ordinary download, including a manual save after promotion.
/// Select the copy before consulting its map: an older copy may predate a cut.
pub fn remote_version(item: &Item) -> Option<&Version> {
    let eligible = |v: &Version| matches!(v.origin, Origin::Vod | Origin::Download);
    // Restoring a version appends it to versions, but preserves the original download order.
    for download in item.downloads().iter().rev() {
        let saved = item.versions().iter().find(|v| v.id == download.version);
        let version = saved.or_else(|| {
            item.trash()
                .iter()
                .find(|t| t.version.id == download.version)
                .map(|t| &t.version)
        })?;
        if eligible(version) {
            // A discarded latest copy leaves no way to place the online video's seconds.
            return saved;
        }
    }
    // Without download records, versions are listed in save order.
    item.versions().iter().rfind(|v| eligible(v))
}

/// Seconds on the item's clock at `seconds` into a version `clock` places.
fn to_item(clock: Clock, seconds: f64, end: bool) -> Option<f64> {
    match clock {
        Clock::Mapped(map) if end => (map.iter().filter(|span| !span.estimated))
            .find(|span| span.at < seconds && seconds <= span.at + span.length)
            .map(|span| span.broadcast + seconds - span.at),
        clock => clock.to_item(seconds),
    }
}

/// Seconds into a version `clock` places at `seconds` on the item's clock.
fn to_version(clock: Clock, seconds: f64, end: bool) -> Option<f64> {
    match clock {
        Clock::Mapped(map) if end => (map.iter().filter(|span| !span.estimated))
            .find(|span| span.broadcast < seconds && seconds <= span.broadcast + span.length)
            .map(|span| span.at + seconds - span.broadcast),
        clock => clock.to_version(seconds),
    }
}
