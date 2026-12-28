//! Which listed items are new to a subscription. The `Discoveries` row of the roadmap holds the
//! rules, and [`class`] is the only place that applies them.

use jiff::Timestamp;

use crate::archive::{ChannelId, ItemId, Published, order};
use crate::youtube::catalog::Broadcast;

/// How an item first appeared to its subscription. Only `New` items can queue automatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Listed before the source's first full scan completed.
    Baseline,
    /// Listed later, without evidence that it appeared after the subscription.
    Seen,
    New,
}

impl Class {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Seen => "seen",
            Self::New => "new",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "baseline" => Some(Self::Baseline),
            "seen" => Some(Self::Seen),
            "new" => Some(Self::New),
            _ => None,
        }
    }
}

/// The subscription that a listing belongs to, read before the listing is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub channel: ChannelId,
    pub subscribed: Timestamp,
    /// The listed source's first full scan has completed.
    pub scanned: bool,
}

/// What one listing said about one item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sighting {
    pub published: Option<Published>,
    /// `None` when the listing cannot show broadcast state, as the feed cannot.
    pub broadcast: Option<Option<Broadcast>>,
    /// The item's record holds an actual start or a duration, so a listing that shows it live
    /// lags behind its end.
    pub aired: bool,
    pub seen: Timestamp,
}

/// Whether `sighting` is the first to show an item on air that was listed before. A stream that
/// already aired during the source's first full scan did not start after the subscription.
pub fn starts(
    listing: &Listing,
    sighting: &Sighting,
    before: Option<(Class, Option<Broadcast>)>,
) -> bool {
    listing.scanned
        && !sighting.aired
        && sighting.broadcast == Some(Some(Broadcast::Live))
        && before.is_some_and(|(_, broadcast)| broadcast != Some(Broadcast::Live))
}

/// The class an item has after `sighting`, given the class and broadcast state it had before, if
/// any.
pub fn class(
    listing: &Listing,
    sighting: &Sighting,
    before: Option<(Class, Option<Broadcast>)>,
) -> Class {
    let exact_after = matches!(
        &sighting.published,
        Some(Published::Exact { at }) if *at > listing.subscribed
    );
    if exact_after || starts(listing, sighting, before) {
        return Class::New;
    }
    if let Some((previous, _)) = before {
        return previous;
    }
    if !listing.scanned {
        return Class::Baseline;
    }
    let airing = matches!(sighting.broadcast, Some(Some(_)));
    let after = sighting
        .published
        .as_ref()
        .and_then(order::earliest)
        .is_some_and(|earliest| earliest > listing.subscribed);
    if airing || after {
        Class::New
    } else {
        Class::Seen
    }
}

/// What recording one sighting found before and left after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recorded {
    /// The class and broadcast state before, or `None` when the item was first listed.
    pub before: Option<(Class, Option<Broadcast>)>,
    pub class: Class,
    /// The state the last tab listing showed. `None` once it ended, or before a tab listed it.
    pub broadcast: Option<Broadcast>,
}

impl Recorded {
    pub fn became_new(&self) -> bool {
        self.class == Class::New && self.before.map(|(class, _)| class) != Some(Class::New)
    }

    /// Whether the item was first listed, or its class or broadcast state changed.
    pub fn changed(&self) -> bool {
        self.before != Some((self.class, self.broadcast))
    }
}

/// One item of a subscribed channel, as the Workspace records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovery {
    pub item: ItemId,
    pub channel: ChannelId,
    pub class: Class,
    pub first_seen: Timestamp,
    /// The state the last tab listing showed. `None` once it ended, whether a listing or the
    /// stream's own page said so, or before a tab listed it.
    pub broadcast: Option<Broadcast>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::TimeUnit;

    fn at(text: &str) -> Timestamp {
        format!("2026-12-{text}Z").parse().unwrap()
    }

    fn listing(scanned: bool) -> Listing {
        Listing {
            channel: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            subscribed: at("10T00:00:00"),
            scanned,
        }
    }

    fn sighting(published: Option<Published>, broadcast: Option<Option<Broadcast>>) -> Sighting {
        Sighting {
            published,
            broadcast,
            aired: false,
            seen: at("12T00:00:00"),
        }
    }

    fn exact(text: &str) -> Option<Published> {
        Some(Published::Exact { at: at(text) })
    }

    #[test]
    fn the_first_scan_is_baseline_except_an_exact_time_after_subscribing() {
        let live = Some(Some(Broadcast::Live));
        assert_eq!(
            class(&listing(false), &sighting(None, live), None),
            Class::Baseline
        );
        let old = sighting(exact("01T00:00:00"), None);
        assert_eq!(class(&listing(false), &old, None), Class::Baseline);
        let during = sighting(exact("10T00:01:00"), None);
        assert_eq!(class(&listing(false), &during, None), Class::New);
        // The feed proves a baseline item new later, and nothing makes it old again.
        assert_eq!(
            class(&listing(true), &during, Some((Class::Baseline, None))),
            Class::New
        );
        assert_eq!(
            class(&listing(true), &old, Some((Class::New, None))),
            Class::New
        );
    }

    #[test]
    fn later_items_are_new_only_when_airing_or_provably_after_subscribing() {
        let scanned = listing(true);
        let upcoming = Some(Some(Broadcast::Upcoming { scheduled: None }));
        assert_eq!(class(&scanned, &sighting(None, upcoming), None), Class::New);
        assert_eq!(
            class(&scanned, &sighting(None, Some(None)), None),
            Class::Seen
        );
        let hours = |ago| {
            Some(Published::Approximate {
                ago,
                unit: TimeUnit::Hour,
                observed: at("12T00:00:00"),
            })
        };
        // 3 hours ago could be 4 hours ago, which is still after subscribing.
        assert_eq!(class(&scanned, &sighting(hours(3), None), None), Class::New);
        // 47 hours ago could be 48, which is the subscription itself.
        assert_eq!(
            class(&scanned, &sighting(hours(47), None), None),
            Class::Seen
        );
        let unknown = Some(Published::Approximate {
            ago: 0,
            unit: TimeUnit::Unknown,
            observed: at("12T00:00:00"),
        });
        assert_eq!(class(&scanned, &sighting(unknown, None), None), Class::Seen);
        // A late discovery alone never makes an item new.
        let seen_again = sighting(None, upcoming);
        assert_eq!(
            class(&scanned, &seen_again, Some((Class::Seen, None))),
            Class::Seen
        );
    }

    #[test]
    fn a_listed_item_is_new_once_its_broadcast_starts_after_the_first_scan() {
        let live = sighting(None, Some(Some(Broadcast::Live)));
        let upcoming = Some(Broadcast::Upcoming { scheduled: None });
        for before in [Class::Baseline, Class::Seen] {
            for broadcast in [None, upcoming] {
                let before = Some((before, broadcast));
                assert_eq!(class(&listing(true), &live, before), Class::New);
            }
            // It was on air before, or has aired already.
            let on_air = Some((before, Some(Broadcast::Live)));
            assert_eq!(class(&listing(true), &live, on_air), before);
            let aired = Sighting {
                aired: true,
                ..live.clone()
            };
            assert_eq!(class(&listing(true), &aired, Some((before, None))), before);
        }
        let first_scan = class(&listing(false), &live, Some((Class::Baseline, None)));
        assert_eq!(first_scan, Class::Baseline);
    }
}
