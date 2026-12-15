//! Offline chronology. Compute keys once so conflicting listings cannot make comparison cyclic.

use std::cmp::Reverse;
use std::collections::HashMap;

use jiff::{Timestamp, tz::TimeZone};

use crate::archive::{Channel, Item, Published, TimeUnit};

const SECOND: i128 = 1_000_000_000;
const DAY: i128 = 86400 * SECOND;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds {
    low: i128,
    high: i128,
}

impl Bounds {
    fn from_date(date: Option<&Published>) -> Self {
        let min = Timestamp::MIN.as_nanosecond();
        let max = Timestamp::MAX.as_nanosecond();
        match date {
            Some(Published::Exact { at }) => Self {
                low: at.as_nanosecond(),
                high: at.as_nanosecond(),
            },
            Some(Published::Day { on }) => {
                let low = TimeZone::UTC
                    .to_timestamp(on.at(0, 0, 0, 0))
                    .map_or(if on.year() < 0 { min } else { max }, |z| z.as_nanosecond());
                Self {
                    low,
                    high: (low + DAY - 1).min(max),
                }
            }
            Some(Published::Approximate {
                ago,
                unit,
                observed,
            }) => {
                let end = observed.as_nanosecond();
                let n = i128::from(*ago);
                // Enclose both calendar and fixed-length month/year labels.
                let (short, long) = match unit {
                    TimeUnit::Second => (SECOND, SECOND),
                    TimeUnit::Minute => (60 * SECOND, 60 * SECOND),
                    TimeUnit::Hour => (3600 * SECOND, 3600 * SECOND),
                    TimeUnit::Day => (DAY, DAY),
                    TimeUnit::Week => (7 * DAY, 7 * DAY),
                    TimeUnit::Month => (28 * DAY, 31 * DAY),
                    TimeUnit::Year => (365 * DAY, 366 * DAY),
                    TimeUnit::Unknown => {
                        return Self {
                            low: min,
                            high: end,
                        };
                    }
                };
                Self {
                    low: (end - (n + 1) * long).max(min),
                    high: (end - n * short).max(min),
                }
            }
            None => Self {
                low: min,
                high: max,
            },
        }
    }

    fn estimate(self) -> Option<i128> {
        match (
            self.low == Timestamp::MIN.as_nanosecond(),
            self.high == Timestamp::MAX.as_nanosecond(),
        ) {
            (true, true) => None,
            (true, false) => Some(self.high),
            (false, true) => Some(self.low),
            _ => Some((self.low + self.high) / 2),
        }
    }
}

/// Propagate the newest possible time forward and the oldest possible time backward.
/// A contradictory bound starts a new run. A point can never move.
fn tighten(chain: &mut [Bounds]) {
    for i in 1..chain.len() {
        let cap = chain[i - 1].high;
        if chain[i].low <= cap {
            chain[i].high = chain[i].high.min(cap);
        }
    }
    for i in (1..chain.len()).rev() {
        let floor = chain[i].low;
        if chain[i - 1].high >= floor {
            chain[i - 1].low = chain[i - 1].low.max(floor);
        }
    }
}

/// Spread indistinguishable dates through their shared interval, stopping at
/// adjacent estimates. Rank resolves equal points and sub-nanosecond gaps.
fn estimates(bounds: &[Bounds]) -> Vec<Option<i128>> {
    let mut times: Vec<_> = bounds.iter().map(|b| b.estimate()).collect();
    let mut start = 0;
    while start < bounds.len() {
        let interval = bounds[start];
        let mut end = start + 1;
        while end < bounds.len() && bounds[end] == interval {
            end += 1;
        }
        if end - start > 1
            && interval.low > Timestamp::MIN.as_nanosecond()
            && interval.high < Timestamp::MAX.as_nanosecond()
        {
            let high = start
                .checked_sub(1)
                .and_then(|i| times[i])
                .unwrap_or(interval.high)
                .min(interval.high);
            let low = times
                .get(end)
                .copied()
                .flatten()
                .unwrap_or(interval.low)
                .max(interval.low);
            if high > low {
                for (i, time) in times[start..end].iter_mut().enumerate() {
                    *time = Some(high - (high - low) * (i + 1) as i128 / (end - start + 1) as i128);
                }
            }
        }
        start = end;
    }
    // A one-sided range borrows its neighbor's estimate. Using its sole endpoint
    // directly can put an undated tail ahead of the dated item that bounds it.
    for i in 1..times.len() {
        if let (Some(previous), Some(time)) = (times[i - 1], times[i])
            && bounds[i].low == Timestamp::MIN.as_nanosecond()
        {
            times[i] = Some(time.min(previous));
        }
    }
    for i in (1..times.len()).rev() {
        if let (Some(next), Some(time)) = (times[i], times[i - 1])
            && bounds[i - 1].high == Timestamp::MAX.as_nanosecond()
        {
            times[i - 1] = Some(time.max(next));
        }
    }
    times
}

/// Orders a channel's records newest first, independent of iteration order and discovery time.
/// For a video listed in multiple tabs the first source/tab in canonical order breaks conflicts.
pub fn newest_first<'a>(
    channel: &Channel,
    items: impl IntoIterator<Item = &'a Item>,
) -> Vec<&'a Item> {
    let mut rows: Vec<_> = items.into_iter().collect();
    let by_video: HashMap<_, _> = rows
        .iter()
        .filter_map(|&item| Some((item.source()?.id.as_str(), item)))
        .collect();
    let mut keys = HashMap::new();
    let mut orders: Vec<_> = channel.orders.iter().collect();
    orders.sort_by_key(|order| (&order.source, order.tab));
    for order in orders {
        let chain: Vec<_> = order
            .videos
            .iter()
            .filter_map(|id| by_video.get(id.as_str()).copied())
            .collect();
        let mut bounds: Vec<_> = chain
            .iter()
            .map(|item| Bounds::from_date(item.published.as_ref()))
            .collect();
        tighten(&mut bounds);
        for (rank, (item, time)) in chain.into_iter().zip(estimates(&bounds)).enumerate() {
            keys.entry(item.id()).or_insert((Reverse(time), rank));
        }
    }
    rows.sort_by_key(|item| {
        let key = keys.get(&item.id()).copied().unwrap_or_else(|| {
            (
                Reverse(Bounds::from_date(item.published.as_ref()).estimate()),
                usize::MAX,
            )
        });
        (key, &item.title, item.id())
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{SourceId, Tab, TabOrder};

    fn video(id: &str, date: Option<Published>) -> Item {
        let mut item = Item::new(id, Some(SourceId::youtube(id)));
        item.published = date;
        item
    }

    fn exact(hour: u8) -> Published {
        Published::Exact {
            at: format!("2026-11-01T{hour:02}:00:00Z").parse().unwrap(),
        }
    }

    fn day() -> Published {
        Published::Day {
            on: "2026-11-01".parse().unwrap(),
        }
    }

    fn weeks() -> Published {
        Published::Approximate {
            ago: 3,
            unit: TimeUnit::Week,
            observed: "2026-11-25T00:00:00Z".parse().unwrap(),
        }
    }

    fn channel(tabs: &[(Tab, &[&str])]) -> Channel {
        let source = SourceId::youtube("creator");
        let mut channel = Channel::new("Channel", vec![source.clone()]);
        for (tab, ids) in tabs {
            channel.orders.push(TabOrder {
                source: source.clone(),
                tab: *tab,
                videos: ids.iter().map(|id| id.to_string()).collect(),
            });
        }
        channel
    }

    fn titles(channel: &Channel, items: &[Item]) -> Vec<String> {
        newest_first(channel, items)
            .iter()
            .map(|item| item.title.clone())
            .collect()
    }

    #[test]
    fn exact_times_override_discovery_and_contradictory_listings_in_every_permutation() {
        fn check(channel: &Channel, items: &mut [Item], start: usize, expected: &[String]) {
            if start == items.len() {
                assert_eq!(titles(channel, items), expected);
            } else {
                for i in start..items.len() {
                    items.swap(start, i);
                    check(channel, items, start + 1, expected);
                    items.swap(start, i);
                }
            }
        }
        let channel = channel(&[(Tab::Live, &["a", "b", "c", "d"])]);
        let mut items = [
            video("a", Some(exact(9))),
            video("b", Some(day())),
            video("c", Some(exact(18))),
            video("d", Some(weeks())),
            video("e", None),
        ];
        for (i, item) in items.iter_mut().enumerate() {
            item.discovered = Some(Timestamp::from_second(100 - i as i64).unwrap());
        }
        let expected = titles(&channel, &items);
        assert!(
            expected.iter().position(|id| id == "c") < expected.iter().position(|id| id == "a")
        );
        assert_eq!(expected.last().unwrap(), "e");
        check(&channel, &mut items, 0, &expected);
    }

    #[test]
    fn undated_prefix_and_tail_stay_on_either_side_of_a_day() {
        let channel = channel(&[(Tab::Shorts, &["z", "m", "a"])]);
        let items = [video("a", None), video("m", Some(day())), video("z", None)];
        assert_eq!(titles(&channel, &items), ["z", "m", "a"]);
    }

    #[test]
    fn unknown_labels_have_only_an_observation_bound() {
        let observed = Timestamp::UNIX_EPOCH;
        let date = Published::Approximate {
            ago: 0,
            unit: TimeUnit::Unknown,
            observed,
        };
        assert_eq!(
            Bounds::from_date(Some(&date)),
            Bounds {
                low: Timestamp::MIN.as_nanosecond(),
                high: 0
            }
        );
    }

    #[test]
    fn equal_relative_or_calendar_dates_follow_the_tab() {
        let channel = channel(&[(Tab::Videos, &["z", "b", "a"])]);
        for date in [day(), weeks()] {
            let items = ["a", "b", "z"].map(|id| video(id, Some(date.clone())));
            assert_eq!(titles(&channel, &items), ["z", "b", "a"]);
        }
    }

    #[test]
    fn neighbors_bound_an_uncertain_date_across_tabs() {
        let channel = channel(&[
            (Tab::Videos, &["top", "middle", "bottom"]),
            (Tab::Shorts, &["noon"]),
            (Tab::Live, &["live"]),
        ]);
        let items = [
            video("bottom", Some(exact(9))),
            video("noon", Some(day())),
            video("top", Some(exact(18))),
            video("live", Some(exact(15))),
            video("middle", Some(weeks())),
        ];
        let mut chain = [exact(18), weeks(), exact(9)].map(|date| Bounds::from_date(Some(&date)));
        tighten(&mut chain);
        assert_eq!(
            chain[1],
            Bounds {
                low: chain[2].low,
                high: chain[0].high
            }
        );
        assert_eq!(
            titles(&channel, &items),
            ["top", "live", "middle", "noon", "bottom"]
        );
    }

    #[test]
    fn undated_neighbors_interpolate_and_unlisted_ties_use_title_then_id() {
        let channel = channel(&[(Tab::Videos, &["top", "z", "bottom"])]);
        let items = [
            video("a", None),
            video("a", None),
            video("z", None),
            video("top", Some(exact(18))),
            video("bottom", Some(exact(9))),
        ];
        assert_eq!(titles(&channel, &items), ["top", "z", "bottom", "a", "a"]);
        let ordered = newest_first(&channel, &items);
        assert!(ordered[3].id() < ordered[4].id());
    }
}
