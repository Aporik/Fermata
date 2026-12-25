//! Offline chronology. Compute keys once so conflicting listings cannot make comparison cyclic.

use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use jiff::Timestamp;

use crate::archive::{Channel, ChannelId, Item, ItemId, Post, PostEntry, Published, TimeUnit};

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

/// How far apart two dates must be before they override where a read listed a post, against
/// label rounding and clock error between reads.
const MARGIN: i128 = 5 * 60 * SECOND;

/// Whether every time in `a` is later than every time in `b` by more than [`MARGIN`].
fn newer(a: Bounds, b: Bounds) -> bool {
    matches!((a.low, b.high), (Some(low), Some(high)) if low > high + MARGIN)
}

/// Rebuilds one channel's Posts tab newest first by replaying first reads in discovery order.
/// Each post goes directly below the post its read listed above it, within the slots its date
/// allows. Returns indexes into `posts`.
fn replay(posts: &[&Post]) -> Vec<usize> {
    let bounds: Vec<_> = (posts.iter())
        .map(|post| Bounds::from_date(post.published.as_ref()))
        .collect();
    let midpoints: Vec<_> = (bounds.iter().zip(posts))
        .map(|(bounds, post)| bounds.estimate().unwrap_or(post.discovered.as_nanosecond()))
        .collect();
    let midpoint = |i: usize| midpoints[i];
    // Below every post strictly newer and above every post strictly older. The order stays
    // consistent with dates, so the window is never empty.
    let window = |order: &[usize], i: usize| {
        let top = (order.iter())
            .rposition(|&x| newer(bounds[x], bounds[i]))
            .map_or(0, |p| p + 1);
        let bottom = (order.iter())
            .position(|&x| newer(bounds[i], bounds[x]))
            .unwrap_or(order.len());
        (top, bottom)
    };
    let by_date = |order: &[usize], i: usize, (top, bottom): (usize, usize)| {
        (order[top..bottom].iter())
            .position(|&x| midpoint(x) < midpoint(i))
            .map_or(bottom, |p| top + p)
    };
    let slot = |order: &[usize], x: usize| order.iter().position(|&y| y == x).map(|p| p + 1);

    let (mut order, mut reads): (Vec<_>, Vec<_>) =
        (0..posts.len()).partition(|&i| posts[i].first_read.is_none());
    order.sort_by_key(|&i| (Reverse(midpoint(i)), posts[i].id()));
    reads.sort_by_key(|&i| {
        let read = posts[i]
            .first_read
            .as_ref()
            .expect("partitioned on first_read");
        (posts[i].discovered, read.id, read.position, posts[i].id())
    });
    // The placed post of each YouTube ID, the lowest post ID among duplicates.
    let mut anchors: HashMap<&str, usize> = HashMap::new();
    let anchor = |anchors: &mut HashMap<_, _>, i: usize| {
        let lowest = anchors.entry(posts[i].source().id.as_str()).or_insert(i);
        if posts[i].id() < posts[*lowest].id() {
            *lowest = i;
        }
    };
    for &i in &order {
        anchor(&mut anchors, i);
    }
    let mut previous = HashMap::new();
    let mut contradicted = Vec::new();
    for i in reads {
        let read = posts[i]
            .first_read
            .as_ref()
            .expect("partitioned on first_read");
        let (top, bottom) = window(&order, i);
        let neighbor = match &read.after {
            None => Some(top),
            Some(after) => match anchors.get(after.as_str()).copied() {
                Some(above) if newer(bounds[i], bounds[above]) => {
                    contradicted.push(above);
                    None
                }
                Some(above) => slot(&order, above),
                None => None,
            },
        };
        let target = neighbor
            .or_else(|| previous.get(&read.id).and_then(|&p| slot(&order, p)))
            .unwrap_or_else(|| by_date(&order, i, (top, bottom)));
        order.insert(target.clamp(top, bottom), i);
        anchor(&mut anchors, i);
        previous.insert(read.id, i);
    }
    // A post listed above a strictly newer one, such as a pinned post, takes its date's place.
    contradicted.sort_by_key(|&i| posts[i].id());
    contradicted.dedup();
    for i in contradicted {
        order.retain(|&x| x != i);
        let span = window(&order, i);
        order.insert(by_date(&order, i, span), i);
    }
    order
}

/// Orders posts newest first. Within a channel this is the replayed Posts tab. Across channels
/// estimated times interleave, as for videos.
pub fn sort_posts_newest_first<T: Borrow<PostEntry>>(entries: &mut [T]) {
    let mut channels: BTreeMap<ChannelId, Vec<&Post>> = BTreeMap::new();
    for entry in entries.iter().map(Borrow::borrow) {
        channels.entry(entry.owner).or_default().push(&entry.record);
    }
    let mut keys = HashMap::new();
    for posts in channels.values() {
        let order = replay(posts);
        let mut chain: Vec<_> = (order.iter())
            .map(|&i| Bounds::from_date(posts[i].published.as_ref()))
            .collect();
        tighten(&mut chain);
        let mut floor = i128::MAX;
        for (rank, (&i, time)) in order.iter().zip(estimates(&chain)).enumerate() {
            // Never above an earlier post, so sorting by time keeps the replayed order.
            floor = floor.min(time.unwrap_or(posts[i].discovered.as_nanosecond()));
            keys.insert(posts[i].id(), (Reverse(floor), rank));
        }
    }
    entries.sort_by_cached_key(|entry| {
        let id = entry.borrow().record.id();
        (keys[&id], id)
    });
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

/// The date that each item shows and sorts by. A broadcast goes by the actual start its record
/// keeps, else by the scheduled start the Workspace keeps, and every other item by its record's
/// publication date.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dates(HashMap<ItemId, Timestamp>);

impl Dates {
    /// `schedules` maps each broadcast to its scheduled start.
    pub fn new(schedules: impl IntoIterator<Item = (ItemId, Timestamp)>) -> Self {
        Self(schedules.into_iter().collect())
    }

    pub fn of(&self, item: &Item) -> Option<Published> {
        match item.started().or_else(|| self.scheduled(item.id())) {
            Some(at) => Some(Published::Exact { at }),
            None => item.published.clone(),
        }
    }

    /// The scheduled start of `item`'s broadcast.
    pub fn scheduled(&self, item: ItemId) -> Option<Timestamp> {
        self.0.get(&item).copied()
    }
}

/// Orders a channel's records newest first by [`Dates`], independent of iteration order and
/// discovery time. For a video listed in multiple tabs the first source/tab in canonical order
/// breaks conflicts.
pub fn sort_newest_first<T>(
    channel: &Channel,
    items: &mut [T],
    item: impl Fn(&T) -> &Item,
    dates: &Dates,
) {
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
                            dates.of(r).as_ref().map(Published::precision),
                            Reverse(r.id()),
                        )
                    });
                    Bounds::from_date(anchor.and_then(|r| dates.of(r)).as_ref())
                })
                .collect();
            tighten(&mut bounds);
            for (rank, (group, time)) in chain.into_iter().zip(estimates(&bounds)).enumerate() {
                for record in group {
                    let time = match dates.of(record) {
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
                Reverse(Bounds::from_date(dates.of(record).as_ref()).estimate()),
                usize::MAX,
            )
        });
    }
    items.sort_by(|a, b| {
        let (a, b) = (item(a), item(b));
        (keys[&a.id()], &a.title, a.id()).cmp(&(keys[&b.id()], &b.title, b.id()))
    });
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

    fn newest_first<'a>(channel: &Channel, items: &'a [Item], dates: &Dates) -> Vec<&'a Item> {
        let mut rows: Vec<_> = items.iter().collect();
        sort_newest_first(channel, &mut rows, |item| item, dates);
        rows
    }

    fn titles(channel: &Channel, items: &[Item]) -> Vec<String> {
        newest_first(channel, items, &Dates::default())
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
            newest_first(&channel, items, &Dates::default())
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
        let ordered = newest_first(&channel, &items, &Dates::default());
        assert!(ordered[3].id() < ordered[4].id());
    }

    #[test]
    fn a_broadcast_sorts_by_its_start_over_its_feed_time() {
        let channel = channel(&[(Tab::Live, &["stream", "earlier"])]);
        let at =
            |hour: u8| -> Timestamp { format!("2026-11-04T{hour:02}:00:00Z").parse().unwrap() };
        // The feed dates a stream by when it was scheduled, days before it airs.
        let mut items = [
            video("stream", Some(exact(3))),
            video("earlier", Some(Published::Exact { at: at(1) })),
            video("upload", Some(Published::Exact { at: at(9) })),
        ];
        let stream = items[0].id();
        assert_eq!(titles(&channel, &items), ["upload", "earlier", "stream"]);
        let ordered = |dates: &Dates| -> Vec<String> {
            (newest_first(&channel, &items, dates).iter())
                .map(|item| item.title.clone())
                .collect()
        };
        let scheduled = Dates::new([(stream, at(8))]);
        assert_eq!(ordered(&scheduled), ["upload", "stream", "earlier"]);
        assert_eq!(
            scheduled.of(&items[0]),
            Some(Published::Exact { at: at(8) })
        );
        // Once it goes live 2 hours late, the start its record keeps replaces the schedule.
        let _: Timestamp = items[0].keep_started(at(10));
        let ordered = |dates: &Dates| -> Vec<String> {
            (newest_first(&channel, &items, dates).iter())
                .map(|item| item.title.clone())
                .collect()
        };
        assert_eq!(ordered(&scheduled), ["stream", "upload", "earlier"]);
        assert_eq!(ordered(&Dates::default()), ["stream", "upload", "earlier"]);
        assert_eq!(scheduled.of(&items[1]), items[1].published);
    }
}
