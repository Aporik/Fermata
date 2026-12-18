//! Offline chronology. Compute keys once so conflicting listings cannot make comparison cyclic.

use std::cmp::Reverse;
use std::collections::HashMap;

use crate::archive::{Channel, Item, Post, Published, TimeUnit};

const SECOND: i128 = 1_000_000_000;
const DAY: i128 = 86400 * SECOND;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds {
    low: Option<i128>,
    high: Option<i128>,
}

impl Bounds {
    fn from_date(date: Option<&Published>) -> Self {
        match date {
            Some(Published::Exact { at }) => Self {
                low: Some(at.as_nanosecond()),
                high: Some(at.as_nanosecond()),
            },
            Some(Published::Day { on }) => {
                let epoch = jiff::civil::date(1970, 1, 1);
                let low = i128::from(
                    epoch
                        .until((jiff::Unit::Day, *on))
                        .expect("date difference fits in days")
                        .get_days(),
                ) * DAY;
                Self {
                    low: Some(low),
                    high: Some(low + DAY - 1),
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
                            low: None,
                            high: None,
                        };
                    }
                };
                Self {
                    low: Some(end - (n + 1) * long),
                    high: Some(end - n * short),
                }
            }
            None => Self {
                low: None,
                high: None,
            },
        }
    }

    fn estimate(self) -> Option<i128> {
        let low = self.low?;
        Some(self.high.map_or(low, |high| (low + high) / 2))
    }
}

/// Initial relative dates read within one unit of a read's start use that start as a common clock
/// across pages. Floor to the displayed unit so nearby reads can tie, leaving YouTube's order to
/// resolve the tie.
fn post_time(post: &Post, started: jiff::Timestamp) -> i128 {
    let Some(Published::Approximate {
        ago,
        unit,
        observed,
    }) = &post.published
    else {
        return Bounds::from_date(post.published.as_ref())
            .low
            .unwrap_or(started.as_nanosecond());
    };
    let width = match unit {
        TimeUnit::Second => SECOND,
        TimeUnit::Minute => 60 * SECOND,
        TimeUnit::Hour => 3600 * SECOND,
        TimeUnit::Day => DAY,
        TimeUnit::Week => 7 * DAY,
        TimeUnit::Month => 2_629_746 * SECOND,
        TimeUnit::Year => 31_556_952 * SECOND,
        TimeUnit::Unknown => return started.as_nanosecond(),
    };
    // A read that paused for a backoff, a reconnect, or sleep would drift its later pages, so
    // only a page read within one unit of the read's start shares its clock.
    let drift = observed.as_nanosecond() - started.as_nanosecond();
    let anchor = if *observed == post.discovered && (0..width).contains(&drift) {
        started
    } else {
        *observed
    };
    (anchor.as_nanosecond().div_euclid(width) - i128::from(*ago)) * width
}

pub(super) fn post_key(post: &Post) -> impl Ord + use<> {
    let read = post.first_read;
    let started = read.map_or(post.discovered, |r| r.started);
    (
        Reverse(post_time(post, started)),
        Reverse(read.map(|r| r.started)),
        read.map(|r| (r.id, r.position)),
        post.discovered,
        post.id(),
    )
}

/// Compare positions only within the read that discovered each post.
pub fn sort_posts_newest_first<T>(items: &mut [T], post: impl Fn(&T) -> &Post) {
    items.sort_by_cached_key(|item| post_key(post(item)));
}

/// The earliest time an item with this date can have been published. `None` when unknown.
pub(crate) fn earliest(date: &Published) -> Option<jiff::Timestamp> {
    let low = Bounds::from_date(Some(date)).low?;
    jiff::Timestamp::from_nanosecond(low).ok()
}

/// Propagate the newest possible time forward and the oldest possible time backward.
/// A contradictory bound starts a new run. A point can never move.
fn tighten(chain: &mut [Bounds]) {
    for i in 1..chain.len() {
        if let Some(cap) = chain[i - 1].high
            && chain[i].low.is_none_or(|low| low <= cap)
        {
            chain[i].high = Some(chain[i].high.map_or(cap, |high| high.min(cap)));
        }
    }
    for i in (1..chain.len()).rev() {
        if let Some(floor) = chain[i].low
            && chain[i - 1].high.is_none_or(|high| high >= floor)
        {
            chain[i - 1].low = Some(chain[i - 1].low.map_or(floor, |low| low.max(floor)));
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
            && let (Some(min), Some(max)) = (interval.low, interval.high)
        {
            let high = start
                .checked_sub(1)
                .and_then(|i| times[i])
                .filter(|&t| t >= min)
                .unwrap_or(max)
                .min(max);
            let low = times
                .get(end)
                .copied()
                .flatten()
                .filter(|&t| t <= max)
                .unwrap_or(min)
                .max(min);
            if high > low {
                for (i, time) in times[start..end].iter_mut().enumerate() {
                    *time = Some(high - (high - low) * (i + 1) as i128 / (end - start + 1) as i128);
                }
            }
        }
        start = end;
    }
    // An undated prefix cannot fall behind its first dated neighbor.
    for i in (1..times.len()).rev() {
        if let (Some(next), Some(time)) = (times[i], times[i - 1])
            && bounds[i - 1].high.is_none()
        {
            times[i - 1] = Some(time.max(next));
        }
    }
    times
}

/// Orders a channel's records newest first, independent of iteration order and discovery time.
/// For a video listed in multiple tabs the first source/tab in canonical order breaks conflicts.
pub fn sort_newest_first<T>(channel: &Channel, items: &mut [T], item: impl Fn(&T) -> &Item) {
    let mut keys = HashMap::new();
    {
        let mut by_video = HashMap::new();
        for record in items.iter().map(&item) {
            if let Some(source) = record.source() {
                by_video
                    .entry((source.provider, source.id.as_str()))
                    .or_insert_with(Vec::new)
                    .push(record);
            }
        }
        let mut orders: Vec<_> = channel.orders().iter().collect();
        orders.sort_by_key(|order| (&order.source, order.tab));
        for order in orders {
            let chain: Vec<_> = order
                .videos
                .iter()
                .filter_map(|id| by_video.get(&(order.source.provider, id.as_str())))
                .collect();
            // Choose one stable anchor per source even when the Archive reports duplicates.
            let mut bounds: Vec<_> = chain
                .iter()
                .map(|group| {
                    let anchor = group.iter().max_by_key(|r| {
                        (
                            r.published.as_ref().map(Published::precision),
                            Reverse(r.id()),
                        )
                    });
                    Bounds::from_date(anchor.and_then(|r| r.published.as_ref()))
                })
                .collect();
            tighten(&mut bounds);
            for (rank, (group, time)) in chain.into_iter().zip(estimates(&bounds)).enumerate() {
                for record in group {
                    let time = match record.published {
                        Some(Published::Exact { at }) => Some(at.as_nanosecond()),
                        _ => time,
                    };
                    keys.entry(record.id()).or_insert((Reverse(time), rank));
                }
            }
        }
    }
    for record in items.iter().map(&item) {
        keys.entry(record.id()).or_insert_with(|| {
            (
                Reverse(Bounds::from_date(record.published.as_ref()).estimate()),
                usize::MAX,
            )
        });
    }
    items.sort_by(|a, b| {
        let (a, b) = (item(a), item(b));
        (keys[&a.id()], &a.title, a.id()).cmp(&(keys[&b.id()], &b.title, b.id()))
    });
}

pub fn newest_first<'a>(channel: &Channel, items: &'a [Item]) -> Vec<&'a Item> {
    let mut rows: Vec<_> = items.iter().collect();
    sort_newest_first(channel, &mut rows, |item| item);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{SourceId, Tab};
    use jiff::Timestamp;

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
            channel.set_order(
                source.clone(),
                *tab,
                ids.iter().map(|id| id.to_string()).collect(),
            );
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
    fn unknown_labels_never_sort_by_observation() {
        let channel = channel(&[(Tab::Shorts, &["z", "a"])]);
        let unknown = |observed| {
            Some(Published::Approximate {
                ago: 0,
                unit: TimeUnit::Unknown,
                observed,
            })
        };
        let items = [
            video("a", unknown(Timestamp::MAX)),
            video("z", unknown(Timestamp::UNIX_EPOCH)),
            video("dated", Some(day())),
        ];
        assert_eq!(titles(&channel, &items), ["dated", "z", "a"]);
    }

    #[test]
    fn undated_shorts_tail_stays_behind_yesterdays_video() {
        let channel = channel(&[
            (Tab::Shorts, &["recent", "z", "a"]),
            (Tab::Videos, &["yesterday"]),
        ]);
        let items = [
            video("a", None),
            video("z", None),
            video("recent", Some(exact(12))),
            video(
                "yesterday",
                Some(Published::Day {
                    on: "2026-10-31".parse().unwrap(),
                }),
            ),
        ];
        assert_eq!(titles(&channel, &items), ["recent", "yesterday", "z", "a"]);
    }

    #[test]
    fn contradictory_pin_does_not_block_interpolation() {
        let channel = channel(&[(Tab::Videos, &["pin", "a", "b"])]);
        let items = [
            video(
                "pin",
                Some(Published::Day {
                    on: "2026-10-01".parse().unwrap(),
                }),
            ),
            video("a", Some(day())),
            video("b", Some(day())),
            video("other", Some(exact(14))),
        ];
        assert_eq!(titles(&channel, &items), ["a", "other", "b", "pin"]);
    }

    #[test]
    fn duplicate_sources_share_rank_in_every_permutation() {
        let channel = channel(&[(Tab::Videos, &["z", "a"])]);
        let mut items = [video("z", None), video("z", None), video("a", None)];
        let ids = |items: &[Item]| {
            newest_first(&channel, items)
                .into_iter()
                .map(Item::id)
                .collect::<Vec<_>>()
        };
        let expected = ids(&items);
        assert_eq!(expected[2], items[2].id());
        for _ in 0..3 {
            items.rotate_left(1);
            assert_eq!(ids(&items), expected);
            items.swap(0, 1);
            assert_eq!(ids(&items), expected);
            items.swap(0, 1);
        }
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
