//! Simulated Posts tab reads replayed into records, checked against true publication times.

use std::collections::{BTreeMap, HashMap, HashSet};

use jiff::Timestamp;

use crate::archive::order::sort_posts_newest_first;
use crate::archive::post::{Audience, FirstRead, Post};
use crate::archive::record::{parse, serialize};
use crate::archive::{ChannelId, PostEntry, Published, SourceId, TimeUnit};

const MINUTE: i64 = 60;
const HOUR: i64 = 3600;
const DAY: i64 = 86400;
const WEEK: i64 = 7 * DAY;
const MONTH: i64 = 30 * DAY;
const YEAR: i64 = 365 * DAY;
const PAGE: usize = 10;

/// SplitMix64, so every run sees the same worlds.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: i64) -> i64 {
        (self.next() % n as u64) as i64
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

fn time(seconds: i64) -> Timestamp {
    Timestamp::from_second(1_700_000_000 + seconds).unwrap()
}

/// What YouTube shows for a post this old.
fn label(age: i64) -> (u32, TimeUnit) {
    let (n, unit) = match age {
        0..MINUTE => (age, TimeUnit::Second),
        MINUTE..HOUR => (age / MINUTE, TimeUnit::Minute),
        HOUR..DAY => (age / HOUR, TimeUnit::Hour),
        DAY..WEEK => (age / DAY, TimeUnit::Day),
        WEEK..MONTH => (age / WEEK, TimeUnit::Week),
        MONTH..YEAR => (age / MONTH, TimeUnit::Month),
        _ => (age / YEAR, TimeUnit::Year),
    };
    (n as u32, unit)
}

struct Truth {
    published: i64,
    members: bool,
    deleted: Option<i64>,
}

#[derive(Default)]
struct Read {
    /// Seconds to wait before each page, by page index.
    pauses: HashMap<usize, i64>,
    /// Pages read before the app quits.
    pages: Option<usize>,
    /// A page that saves half its posts, fails, and is read again 30 minutes later with the
    /// same positions and neighbors.
    retried: Option<usize>,
}

struct World {
    rng: Rng,
    truth: BTreeMap<String, Truth>,
    pinned: Option<String>,
    saved: BTreeMap<String, Post>,
}

impl World {
    fn new(seed: u64) -> Self {
        Self {
            rng: Rng(seed),
            truth: BTreeMap::new(),
            pinned: None,
            saved: BTreeMap::new(),
        }
    }

    fn publish(&mut self, at: i64) -> String {
        let id = format!("p{:05}", self.truth.len());
        let members = self.rng.chance(30);
        self.truth.insert(
            id.clone(),
            Truth {
                published: at,
                members,
                deleted: None,
            },
        );
        id
    }

    fn delete(&mut self, at: i64) {
        let live: Vec<_> = (self.saved.keys())
            .filter(|id| self.truth[*id].deleted.is_none())
            .cloned()
            .collect();
        let id = &live[self.rng.below(live.len() as i64) as usize];
        self.truth.get_mut(id).unwrap().deleted = Some(at);
    }

    fn listing(&self, now: i64, signed: bool) -> Vec<String> {
        let mut listed: Vec<_> = (self.truth.iter())
            .filter(|(_, t)| {
                t.published <= now
                    && (signed || !t.members)
                    && t.deleted.is_none_or(|gone| gone > now)
            })
            .map(|(id, t)| (std::cmp::Reverse(t.published), id))
            .collect();
        listed.sort_unstable();
        let mut ids: Vec<_> = listed.into_iter().map(|(_, id)| id.clone()).collect();
        if let Some(pin) = &self.pinned
            && let Some(at) = ids.iter().position(|id| id == pin)
        {
            let pin = ids.remove(at);
            ids.insert(0, pin);
        }
        ids
    }

    /// Reads the Posts tab as `PageScan` does and saves the posts it has not seen. Returns the time
    /// the read ended.
    fn read(&mut self, now: i64, signed: bool, all: bool, read: &Read) -> i64 {
        let ids = self.listing(now, signed);
        let id = uuid::Uuid::from_u64_pair(self.rng.next(), self.rng.next());
        let pages: Vec<_> = ids
            .chunks(PAGE)
            .take(if all { usize::MAX } else { 1 })
            .collect();
        let mut at = now;
        let mut last: Option<&String> = None;
        for (n, page) in pages.iter().enumerate() {
            if read.pages.is_some_and(|pages| n >= pages) {
                break;
            }
            at += 2 + read.pauses.get(&n).copied().unwrap_or(0);
            let attempts: &[usize] = if read.retried == Some(n) {
                &[PAGE / 2, PAGE]
            } else {
                &[PAGE]
            };
            for (attempt, &saved) in attempts.iter().enumerate() {
                if attempt > 0 {
                    at += 30 * MINUTE;
                }
                for (index, yt) in page.iter().enumerate().take(saved) {
                    let above = index.checked_sub(1).map(|i| &page[i]).or(last);
                    self.save(yt, at, now, id, n * PAGE + index, above);
                }
            }
            last = page.last();
        }
        at
    }

    fn save(
        &mut self,
        yt: &str,
        at: i64,
        started: i64,
        id: uuid::Uuid,
        position: usize,
        above: Option<&String>,
    ) {
        if self.saved.contains_key(yt) {
            return;
        }
        let truth = &self.truth[yt];
        let audience = if truth.members {
            Audience::Members
        } else {
            Audience::Public
        };
        let mut post = Post::from_read(
            SourceId::youtube(yt),
            audience,
            time(at),
            FirstRead {
                started: time(started),
                id,
                position: position as u64,
                after: above.cloned(),
            },
        );
        let (ago, unit) = label(at - truth.published);
        post.published = Some(Published::Approximate {
            ago,
            unit,
            observed: time(at),
        });
        self.saved.insert(yt.to_owned(), post);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    /// The first run's anonymous sweep, then its members sweep.
    Plain,
    /// The app quits during the first sweep and sweeps again three hours later.
    Restart,
    /// A sweep waits 20 hours, then 6 hours, between pages.
    Pause,
    /// A page saves half its posts, fails, and is read again later.
    Retry,
    /// Saved posts are deleted on YouTube.
    Deletions,
    /// Fifteen days without reads.
    Offline,
    /// Sign-in arrives on day 60.
    LateMembers,
    /// Sign-in arrives on day 60 after deletions on YouTube.
    LateMembersAfterDeletions,
    /// Daily reads sign in first.
    SignedFirst,
    /// An old post is pinned to the top of the tab.
    Pinned,
}

fn simulate(seed: u64, scenario: Scenario) -> World {
    use Scenario::*;
    let mut w = World::new(seed);
    let now = 800 * DAY + w.rng.below(DAY);
    for _ in 0..600 {
        let at = now - 1 - w.rng.below(730 * DAY);
        w.publish(at);
    }
    if scenario == Pinned {
        let ids: Vec<_> = w.truth.keys().cloned().collect();
        let pin = ids[w.rng.below(ids.len() as i64) as usize].clone();
        w.truth.get_mut(&pin).unwrap().members = false;
        w.pinned = Some(pin);
    }
    let sweep = Read::default();
    let end = match scenario {
        Restart => {
            let end = w.read(
                now,
                false,
                true,
                &Read {
                    pages: Some(20),
                    ..Read::default()
                },
            );
            w.read(end + 3 * HOUR, false, true, &sweep)
        }
        Pause => w.read(
            now,
            false,
            true,
            &Read {
                pauses: HashMap::from([(5, 20 * HOUR), (30, 6 * HOUR)]),
                ..Read::default()
            },
        ),
        Retry => w.read(
            now,
            false,
            true,
            &Read {
                retried: Some(7),
                ..Read::default()
            },
        ),
        _ => w.read(now, false, true, &sweep),
    };
    let late = matches!(scenario, LateMembers | LateMembersAfterDeletions);
    let mut t = if late {
        end
    } else {
        w.read(end + 5, true, true, &sweep)
    };
    for day in 0..120 {
        for quarter in 0..4 {
            t += 6 * HOUR;
            for _ in 0..[0, 0, 0, 1, 1, 2][w.rng.below(6) as usize] {
                let at = t - 1 - w.rng.below(6 * HOUR - 1);
                w.publish(at);
            }
            if (scenario == LateMembersAfterDeletions && day < 60 && w.rng.chance(10))
                || (scenario == Deletions && w.rng.chance(5))
            {
                w.delete(t);
            }
            if scenario == Offline && (40..55).contains(&day) {
                continue;
            }
            let signed = !late || day >= 60;
            if scenario == SignedFirst {
                w.read(t, true, false, &sweep);
                w.read(t + 60, false, false, &sweep);
            } else {
                w.read(t, false, false, &sweep);
                if signed {
                    w.read(t + 60, true, false, &sweep);
                }
            }
            if quarter == 0 && (day % 30 == 29 || (late && day == 60)) {
                let end = w.read(t + 120, false, true, &sweep);
                if signed {
                    w.read(end + 5, true, true, &sweep);
                }
            }
        }
    }
    w
}

fn entries(owner: ChannelId, posts: impl IntoIterator<Item = Post>) -> Vec<PostEntry> {
    (posts.into_iter())
        .map(|record| PostEntry {
            owner,
            folder: String::new(),
            record,
            history: Vec::new(),
            missing: Vec::new(),
        })
        .collect()
}

fn order(entries: &mut [PostEntry]) -> Vec<String> {
    sort_posts_newest_first(entries);
    (entries.iter())
        .map(|entry| entry.record.source().id.clone())
        .collect()
}

/// Pairs listed newest first that YouTube published the other way round.
fn inversions<'a>(w: &World, order: &'a [String]) -> Vec<(&'a str, &'a str)> {
    let mut found = Vec::new();
    for (i, newer) in order.iter().enumerate() {
        for older in &order[i + 1..] {
            if w.truth[older].published > w.truth[newer].published {
                found.push((newer.as_str(), older.as_str()));
            }
        }
    }
    found
}

fn check(scenario: Scenario) {
    let owner = ChannelId::generate();
    for seed in 0..3 {
        let w = simulate(seed, scenario);
        let order = order(&mut entries(owner, w.saved.values().cloned()));
        assert_eq!(order.len(), w.saved.len());
        let wrong = inversions(&w, &order);
        match scenario {
            // Where a deleted post fell among members-only posts first read later is unknown.
            Scenario::LateMembersAfterDeletions => {
                let deleted = |id: &str| w.truth[id].deleted.is_some();
                assert!(
                    wrong.iter().all(|(a, b)| deleted(a) || deleted(b)),
                    "seed {seed}: {wrong:?}"
                );
            }
            // The pin itself moves by its date, as wide as its label.
            Scenario::Pinned => {
                let pin = w.pinned.as_deref().unwrap();
                assert!(
                    wrong.iter().all(|(a, b)| *a == pin || *b == pin),
                    "seed {seed}: {wrong:?}"
                );
            }
            _ => assert_eq!(wrong, [], "seed {seed}"),
        }
    }
}

#[test]
fn anonymous_then_members_sweep() {
    check(Scenario::Plain);
}

#[test]
fn restart_mid_sweep() {
    check(Scenario::Restart);
}

#[test]
fn pause_across_a_label_boundary() {
    check(Scenario::Pause);
}

#[test]
fn page_retried_after_an_error() {
    check(Scenario::Retry);
}

#[test]
fn deletions_on_youtube() {
    check(Scenario::Deletions);
}

#[test]
fn offline_for_two_weeks() {
    check(Scenario::Offline);
}

#[test]
fn late_members_discovery() {
    check(Scenario::LateMembers);
}

#[test]
fn late_members_discovery_after_deletions() {
    check(Scenario::LateMembersAfterDeletions);
}

#[test]
fn signed_in_reads_first() {
    check(Scenario::SignedFirst);
}

#[test]
fn pinned_post() {
    check(Scenario::Pinned);
}

#[test]
fn order_ignores_input_order_and_survives_reindexing() {
    let owner = ChannelId::generate();
    let w = simulate(7, Scenario::Restart);
    let mut posts = entries(owner, w.saved.values().cloned());
    let expected = order(&mut posts);
    let mut rng = Rng(99);
    for _ in 0..3 {
        for i in (1..posts.len()).rev() {
            posts.swap(i, rng.below(i as i64 + 1) as usize);
        }
        assert_eq!(order(&mut posts), expected);
    }
    let reread = (w.saved.values()).map(|post| parse::<Post>(&serialize(post)).unwrap());
    assert_eq!(order(&mut entries(owner, reread)), expected);
}

#[test]
fn channels_interleave_by_date_and_keep_their_own_order() {
    let (a, b) = (ChannelId::generate(), ChannelId::generate());
    let first = simulate(1, Scenario::Plain);
    let second = simulate(2, Scenario::Pause);
    let alone_a = order(&mut entries(a, first.saved.values().cloned()));
    let alone_b = order(&mut entries(b, second.saved.values().cloned()));
    let mut both = entries(a, first.saved.values().cloned());
    both.extend(entries(b, second.saved.values().cloned()));
    sort_posts_newest_first(&mut both);
    let of = |owner| {
        (both.iter())
            .filter(|entry| entry.owner == owner)
            .map(|entry| entry.record.source().id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(of(a), alone_a);
    assert_eq!(of(b), alone_b);
    let owners: HashSet<_> = both.iter().take(20).map(|entry| entry.owner).collect();
    assert_eq!(owners.len(), 2, "recent posts of both channels lead");
}

fn days_ago(ago: u32, observed: i64) -> Published {
    Published::Approximate {
        ago,
        unit: TimeUnit::Day,
        observed: time(observed),
    }
}

fn exact(at: i64) -> Published {
    Published::Exact { at: time(at) }
}

fn legacy(yt: &str, published: Published) -> Post {
    let mut post = Post::new(SourceId::youtube(yt), Audience::Public, time(0));
    post.published = Some(published);
    post
}

/// A post that read `read` saved at `observed`, `position` in its listing below `after`.
fn listed(
    yt: &str,
    published: Option<Published>,
    observed: i64,
    (read, position): (u64, u64),
    after: Option<&str>,
) -> Post {
    let mut post = Post::from_read(
        SourceId::youtube(yt),
        Audience::Public,
        time(observed),
        FirstRead {
            started: time(observed),
            id: uuid::Uuid::from_u64_pair(0, read),
            position,
            after: after.map(Into::into),
        },
    );
    post.published = published;
    post
}

#[test]
fn legacy_posts_order_by_date_then_id_and_anchor_later_reads() {
    let owner = ChannelId::generate();
    let legacy = [
        legacy("old", days_ago(5, 0)),
        legacy("tie-1", days_ago(3, 0)),
        legacy("tie-2", days_ago(3, 0)),
        legacy("new", days_ago(1, 0)),
    ];
    let mut tied: Vec<_> = legacy[1..3].iter().collect();
    tied.sort_by_key(|post| post.id());
    let tied: Vec<_> = tied.iter().map(|post| post.source().id.as_str()).collect();
    // A later read lists a post below one of the ties, on the same day.
    let below = listed("below", Some(days_ago(3, 60)), 60, (1, 0), Some(tied[0]));
    let mut posts = entries(owner, legacy.iter().cloned().chain([below]));
    assert_eq!(order(&mut posts), ["new", tied[0], "below", tied[1], "old"]);
}

#[test]
fn a_read_without_a_saved_neighbor_falls_back_to_its_own_chain_then_its_date() {
    let owner = ChannelId::generate();
    let posts = [
        listed("top", Some(days_ago(1, 0)), 0, (1, 0), None),
        listed("dated", Some(days_ago(4, 0)), 0, (1, 1), Some("top")),
        // A later read whose neighbors were never saved. By date alone `chained` would lead.
        listed("orphan", Some(days_ago(2, 50)), 50, (2, 5), Some("missing")),
        listed(
            "chained",
            Some(days_ago(1, 50)),
            50,
            (2, 6),
            Some("unsaved"),
        ),
    ];
    assert_eq!(
        order(&mut entries(owner, posts)),
        ["top", "orphan", "chained", "dated"]
    );
}

#[test]
fn a_pinned_post_moves_to_its_date() {
    let owner = ChannelId::generate();
    let months = Published::Approximate {
        ago: 6,
        unit: TimeUnit::Month,
        observed: time(0),
    };
    let years = |ago| Published::Approximate {
        ago,
        unit: TimeUnit::Year,
        observed: time(0),
    };
    let posts = [
        listed("pin", Some(years(1)), 0, (1, 0), None),
        listed("a", Some(days_ago(1, 0)), 0, (1, 1), Some("pin")),
        listed("b", Some(days_ago(3, 0)), 0, (1, 2), Some("a")),
        listed("c", Some(months), 0, (1, 3), Some("b")),
        listed("d", Some(years(2)), 0, (1, 4), Some("c")),
    ];
    assert_eq!(
        order(&mut entries(owner, posts)),
        ["a", "b", "c", "pin", "d"]
    );
}

#[test]
fn a_date_overrides_the_listing_only_beyond_five_minutes() {
    let owner = ChannelId::generate();
    let read = |newer: i64| {
        [
            listed("listed-first", Some(exact(0)), 0, (1, 0), None),
            listed("newer", Some(exact(newer)), 0, (1, 1), Some("listed-first")),
        ]
    };
    assert_eq!(
        order(&mut entries(owner, read(4 * MINUTE))),
        ["listed-first", "newer"]
    );
    assert_eq!(
        order(&mut entries(owner, read(6 * MINUTE))),
        ["newer", "listed-first"]
    );
}

#[test]
fn channels_interleave_by_time_and_undated_posts_by_discovery() {
    let (a, b, c) = (
        ChannelId::generate(),
        ChannelId::generate(),
        ChannelId::generate(),
    );
    let mut posts = entries(
        a,
        [
            listed("a1", Some(exact(-HOUR)), 0, (1, 0), None),
            listed("a2", Some(exact(-3 * HOUR)), 0, (1, 1), Some("a1")),
        ],
    );
    posts.extend(entries(
        b,
        [
            listed("b1", Some(exact(-2 * HOUR)), 0, (2, 0), None),
            listed("b2", Some(exact(-4 * HOUR)), 0, (2, 1), Some("b1")),
        ],
    ));
    posts.extend(entries(c, [listed("c1", None, 0, (3, 0), None)]));
    assert_eq!(order(&mut posts), ["c1", "a1", "b1", "a2", "b2"]);
}
