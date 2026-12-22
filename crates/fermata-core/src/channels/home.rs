//! What Home lists across channels: broadcasts on air or ahead, items left halfway, items that
//! discoveries classed new, and items saved last. Items that the person hid are in none of them.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use jiff::{SignedDuration, Timestamp};

use super::{ChannelError, ChannelItemView, Listed, item_view};
use crate::archive::{Archive, ChannelId, Item, ItemEntry, ItemId, Tab};
use crate::discovery::{Class, Discovery};
use crate::index::{self, ItemFacts, Workspace};
use crate::queue::{Purpose, State};
use crate::youtube::catalog::Broadcast;

/// The most items of each list but [`Home::airing`] that Home itself has room for: three rows of
/// five.
const PREVIEW: usize = 15;

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HomeItem {
    pub channel: ChannelId,
    pub channel_name: String,
    pub item: ChannelItemView,
    /// Seconds left of an item that the next play resumes.
    pub seconds_left: Option<u32>,
    /// When its media was saved, as [`saved_at`] knows it.
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub saved_at: Option<Timestamp>,
}

/// The first screen. Each list but `airing` holds its first items, and [`home_list`] gives all.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Home {
    /// Live streams, then upcoming ones, each by start. A stream that waits without a schedule is
    /// left out unless a recording of it is open.
    pub airing: Vec<HomeItem>,
    pub unfinished: Vec<HomeItem>,
    /// New items that `airing` does not hold.
    pub new: Vec<HomeItem>,
    pub saved: Vec<HomeItem>,
}

/// A list of Home that has a page of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum HomeList {
    /// Saved items left halfway, the one played last first.
    Unfinished,
    /// Every new item, newest first. An item is as new as the earliest time its date allows, as
    /// `ItemFacts::at` gives it, or, when its date is unknown, the time Fermata first listed it.
    New,
    /// Saved videos and broadcasts, the one saved last first. Shorts are left out.
    Saved,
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
    Ok(aired(&followed(workspace)?))
}

fn aired(discoveries: &[Discovery]) -> HashMap<ItemId, Airing> {
    (discoveries.iter())
        .filter_map(|discovery| Some((discovery.item, discovery.broadcast?.into())))
        .collect()
}

/// The discoveries of subscribed channels. Nothing keeps up those of a removed one.
fn followed(workspace: &Workspace) -> index::Result<Vec<Discovery>> {
    let subscribed = workspace.subscribed_channels()?;
    let mut discoveries = workspace.discoveries()?;
    discoveries.retain(|discovery| subscribed.contains(&discovery.channel));
    Ok(discoveries)
}

pub fn home(archive: &Archive, workspace: &Workspace) -> Result<Home, ChannelError> {
    let mut lists = Lists::read(archive, workspace)?;
    let airing = lists.airing(workspace)?;
    let shown: HashSet<_> = airing.iter().map(|entry| entry.record.id()).collect();
    let mut new = lists.of(HomeList::New);
    new.retain(|entry| !shown.contains(&entry.record.id()));
    let unfinished = lists.of(HomeList::Unfinished);
    let saved = lists.of(HomeList::Saved);
    let mut first = |entries: Vec<_>| lists.rows(entries.into_iter().take(PREVIEW));
    Ok(Home {
        unfinished: first(unfinished),
        new: first(new),
        saved: first(saved),
        airing: lists.rows(airing),
    })
}

pub fn home_list(
    archive: &Archive,
    workspace: &Workspace,
    list: HomeList,
) -> Result<Vec<HomeItem>, ChannelError> {
    let mut lists = Lists::read(archive, workspace)?;
    let entries = lists.of(list);
    Ok(lists.rows(entries))
}

/// When the item's media was first saved: when its recording ended, as far as its start and length
/// tell, or when its first download completed. `None` for an imported file, whose copy no record
/// dates.
fn saved_at(item: &Item) -> Option<Timestamp> {
    let recorded = (item.live.and(item.started()))
        .map(|start| start + SignedDuration::from_secs_f64(index::length(item).unwrap_or(0.0)));
    let downloaded = item.downloads().iter().map(|download| download.at).min();
    recorded.into_iter().chain(downloaded).min()
}

/// What the lists are picked from, read once.
struct Lists<'a> {
    archive: &'a Archive,
    facts: ItemFacts,
    infos: HashMap<ItemId, Tab>,
    discoveries: Vec<Discovery>,
    airings: HashMap<ItemId, Airing>,
    listed: HashMap<ChannelId, Listed<'a>>,
}

impl<'a> Lists<'a> {
    fn read(archive: &'a Archive, workspace: &Workspace) -> index::Result<Self> {
        let discoveries = followed(workspace)?;
        Ok(Self {
            archive,
            facts: workspace.item_facts()?,
            infos: workspace.said_tabs()?,
            airings: aired(&discoveries),
            discoveries,
            listed: HashMap::new(),
        })
    }

    fn entry(&self, item: ItemId) -> Option<&'a ItemEntry> {
        let catalog = self.archive.catalog();
        (catalog.items.get(&item)).filter(|_| !catalog.is_hidden(item))
    }

    /// Items with media in their folder.
    fn playable(&self) -> impl Iterator<Item = &'a ItemEntry> + use<'a> {
        let catalog = self.archive.catalog();
        (catalog.items.values())
            .filter(|entry| !entry.record.versions().is_empty() && entry.missing.is_empty())
            .filter(|entry| !catalog.is_hidden(entry.record.id()))
    }

    fn tab(&mut self, entry: &ItemEntry) -> Tab {
        let id = entry.record.id();
        let channels = &self.archive.catalog().channels;
        (self.listed.entry(entry.owner))
            .or_insert_with(|| {
                (channels.get(&entry.owner))
                    .map(|channel| Listed::index(&channel.record))
                    .unwrap_or_default()
            })
            .kind(
                &entry.record,
                self.airings.get(&id).copied(),
                self.infos.get(&id).copied(),
            )
    }

    fn airing(&self, workspace: &Workspace) -> index::Result<Vec<&'a ItemEntry>> {
        let recording: HashSet<_> = (workspace.jobs_in(&[State::Waiting, State::Running])?)
            .into_iter()
            .filter(|job| job.purpose == Purpose::Record)
            .map(|job| job.item)
            .collect();
        let scheduled = |discovery: &&Discovery| match discovery.broadcast {
            Some(Broadcast::Live | Broadcast::Upcoming { scheduled: Some(_) }) => true,
            Some(Broadcast::Upcoming { scheduled: None }) | None => false,
        };
        let items: HashSet<_> = (self.discoveries.iter().filter(scheduled))
            .map(|discovery| discovery.item)
            .chain(recording)
            .collect();
        let mut found: Vec<_> = items.iter().filter_map(|&item| self.entry(item)).collect();
        found.sort_by_key(|entry| {
            let id = entry.record.id();
            let rank = match self.airings.get(&id) {
                Some(Airing::Live) => 0,
                Some(Airing::Upcoming) => 1,
                // Only its recording says that it airs.
                None => 2,
            };
            let start = self.facts.at(&entry.record);
            (rank, start.is_none(), start, id)
        });
        Ok(found)
    }

    fn of(&mut self, list: HomeList) -> Vec<&'a ItemEntry> {
        match list {
            HomeList::Unfinished => {
                let mut found: Vec<_> = self
                    .playable()
                    .filter(|entry| self.facts.seconds_left(&entry.record).is_some())
                    .collect();
                found.sort_by_key(|entry| Reverse(self.facts.played(entry.record.id())));
                found
            }
            HomeList::New => {
                let mut found: Vec<_> = (self.discoveries.iter())
                    .filter(|discovery| discovery.class == Class::New)
                    .filter_map(|discovery| Some((discovery, self.entry(discovery.item)?)))
                    .map(|(discovery, entry)| {
                        let at = self.facts.at(&entry.record).unwrap_or(discovery.first_seen);
                        (at, entry)
                    })
                    .collect();
                found.sort_by_key(|(at, entry)| (Reverse(*at), entry.record.id()));
                found.into_iter().map(|(_, entry)| entry).collect()
            }
            HomeList::Saved => {
                let mut found: Vec<_> = self
                    .playable()
                    .filter(|entry| self.tab(entry) != Tab::Shorts)
                    .collect();
                found.sort_by_cached_key(|entry| {
                    (Reverse(saved_at(&entry.record)), entry.record.id())
                });
                found
            }
        }
    }

    fn rows(&mut self, entries: impl IntoIterator<Item = &'a ItemEntry>) -> Vec<HomeItem> {
        (entries.into_iter())
            .filter_map(|entry| {
                let channel = self.archive.catalog().channels.get(&entry.owner)?;
                let tab = self.tab(entry);
                let airing = self.airings.get(&entry.record.id()).copied();
                Some(HomeItem {
                    channel: entry.owner,
                    channel_name: channel.record.name.clone(),
                    item: item_view(entry, tab, airing, &self.facts),
                    seconds_left: self.facts.seconds_left(&entry.record),
                    saved_at: saved_at(&entry.record),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MediaKind;
    use crate::archive::{Channel, Download, Live, Origin, Published, SourceId, Span};
    use crate::discovery::{Listing, Sighting};
    use crate::queue::{self, enqueue};
    use crate::youtube::download::Quality;

    fn at(text: &str) -> Timestamp {
        format!("2026-12-{text}Z").parse().unwrap()
    }

    struct Fixture {
        archive: Archive,
        workspace: Workspace,
        channel: ChannelId,
        /// Dropped last, since Windows keeps a folder with open files.
        _dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
            let mut archive = Archive::create(dir.path().join("archive")).unwrap();
            archive.reindex(&mut workspace).unwrap();
            let channel = Channel::new(
                "Creator",
                vec![SourceId::youtube("UC0123456789abcdefghij_-")],
            );
            let _saved = archive.create_channel(&channel, &mut workspace).unwrap();
            workspace
                .subscribe(channel.id(), at("10T00:00:00"))
                .unwrap();
            Self {
                archive,
                workspace,
                channel: channel.id(),
                _dir: dir,
            }
        }

        /// An item of twenty minutes published at `published`.
        fn item(&mut self, title: &str, published: Option<&str>) -> ItemId {
            let mut item = Item::new(title, Some(SourceId::youtube(title)));
            item.duration = Some(1200);
            item.published = published.map(|time| Published::Exact { at: at(time) });
            let _saved = self
                .archive
                .create_item(self.channel, &item, None, &[], &mut self.workspace)
                .unwrap();
            item.id()
        }

        fn list(&mut self, item: ItemId, scanned: bool, broadcast: Option<Broadcast>) {
            let listing = Listing {
                channel: self.channel,
                subscribed: at("10T00:00:00"),
                scanned,
            };
            let sighting = Sighting {
                published: None,
                broadcast: Some(broadcast),
                seen: at("12T00:00:00"),
            };
            self.workspace
                .record_discovery(&listing, item, &sighting)
                .unwrap();
        }

        fn save(&mut self, item: ItemId, time: &str) {
            let media = (self.archive)
                .stage_media(MediaKind::Video, Origin::Download)
                .unwrap();
            std::fs::write(media.path(), b"media").unwrap();
            let download = Download {
                version: media.version().id,
                formats: "137+251".into(),
                size: 5,
                sha256: "0".repeat(64),
                at: at(time),
            };
            let _saved = self
                .archive
                .add_download(
                    item,
                    &media,
                    &download,
                    None,
                    &[],
                    &mut self.workspace,
                    |_| {},
                )
                .unwrap();
        }

        fn home(&self) -> Home {
            home(&self.archive, &self.workspace).unwrap()
        }

        fn all(&self, list: HomeList) -> Vec<String> {
            titles(&home_list(&self.archive, &self.workspace, list).unwrap())
        }
    }

    fn titles(rows: &[HomeItem]) -> Vec<String> {
        rows.iter().map(|row| row.item.title.clone()).collect()
    }

    #[test]
    fn live_streams_come_before_upcoming_ones_and_each_by_start() {
        let mut fixture = Fixture::new();
        let upcoming = |time| Broadcast::Upcoming {
            scheduled: Some(at(time)),
        };
        // The first scan found these, so they are not new and still air.
        for (title, start, broadcast) in [
            ("later", "14T09:00:00", upcoming("14T09:00:00")),
            ("sooner", "13T09:00:00", upcoming("13T09:00:00")),
            ("live since noon", "12T12:00:00", Broadcast::Live),
            ("live since ten", "12T10:00:00", Broadcast::Live),
            (
                "waiting room",
                "12T01:00:00",
                Broadcast::Upcoming { scheduled: None },
            ),
            (
                "awaited room",
                "12T02:00:00",
                Broadcast::Upcoming { scheduled: None },
            ),
        ] {
            let item = fixture.item(title, Some(start));
            fixture.list(item, false, Some(broadcast));
            if title == "awaited room" {
                let now = at("12T00:00:00");
                let origin = queue::Origin::User;
                enqueue(
                    &mut fixture.workspace,
                    item,
                    Purpose::Record,
                    Quality::Best,
                    origin,
                    now,
                )
                .unwrap();
            }
        }
        let ended = fixture.item("ended", Some("12T03:00:00"));
        fixture.list(ended, false, Some(Broadcast::Live));
        fixture.list(ended, false, None);
        assert_eq!(
            titles(&fixture.home().airing),
            [
                "live since ten",
                "live since noon",
                "awaited room",
                "sooner",
                "later"
            ]
        );
    }

    #[test]
    fn every_new_item_is_on_home_once_and_in_its_list() {
        let mut fixture = Fixture::new();
        let live = fixture.item("live", Some("12T10:00:00"));
        fixture.list(live, true, Some(Broadcast::Live));
        let room = fixture.item("room", Some("12T09:00:00"));
        fixture.list(room, true, Some(Broadcast::Upcoming { scheduled: None }));
        let old = fixture.item("old", Some("01T00:00:00"));
        fixture.list(old, true, None);
        let home = fixture.home();
        assert_eq!(titles(&home.airing), ["live"]);
        assert_eq!(titles(&home.new), ["room"]);
        assert_eq!(fixture.all(HomeList::New), ["live", "room"]);
    }

    #[test]
    fn a_hidden_item_is_in_no_list_until_it_shows_again() {
        let mut fixture = Fixture::new();
        let live = fixture.item("live", None);
        fixture.list(live, true, Some(Broadcast::Live));
        let saved = fixture.item("saved", None);
        fixture.list(saved, true, Some(Broadcast::Live));
        fixture.list(saved, true, None);
        fixture.save(saved, "12T00:00:00");
        fixture.workspace.set_position(saved, 300.0).unwrap();
        for (hidden, count) in [(true, 0), (false, 1)] {
            for item in [live, saved] {
                let now = at("13T00:00:00");
                let _saved = (fixture.archive)
                    .edit_user_work(item, now, &mut fixture.workspace, |work| {
                        work.hidden = hidden;
                    })
                    .unwrap();
            }
            let home = fixture.home();
            let lists = [home.airing, home.unfinished, home.new, home.saved];
            assert_eq!(lists.map(|list| list.len()), [count; 4]);
        }
    }

    #[test]
    fn the_item_played_last_comes_first_with_the_time_left() {
        let mut fixture = Fixture::new();
        let items = ["first", "second", "finished", "unsaved"].map(|title| {
            let item = fixture.item(title, None);
            if title != "unsaved" {
                fixture.save(item, "12T00:00:00");
            }
            fixture.workspace.set_position(item, 300.0).unwrap();
            item
        });
        fixture.workspace.set_position(items[2], 1190.0).unwrap();
        assert_eq!(fixture.all(HomeList::Unfinished), ["second", "first"]);
        fixture.workspace.set_position(items[0], 400.5).unwrap();
        let home = fixture.home();
        assert_eq!(titles(&home.unfinished), ["first", "second"]);
        assert_eq!(home.unfinished[0].seconds_left, Some(800));
    }

    #[test]
    fn saved_items_go_by_their_first_save_and_leave_out_shorts() {
        let mut fixture = Fixture::new();
        let source = SourceId::youtube("UC0123456789abcdefghij_-");
        let early = fixture.item("early", Some("11T00:00:00"));
        fixture.save(early, "12T00:00:00");
        fixture.save(early, "20T00:00:00");
        let late = fixture.item("late", Some("01T00:00:00"));
        fixture.save(late, "13T00:00:00");
        let short = fixture.item("short", None);
        fixture.save(short, "14T00:00:00");
        // Its recording ended at 12:20, a day before its VOD came.
        let recorded = fixture.item("recorded", None);
        let _saved = (fixture.archive)
            .update_item(recorded, None, &[], &mut fixture.workspace, |item| {
                item.keep_started(at("12T12:00:00"));
                item.live = Some(Live::Settled);
            })
            .unwrap();
        fixture.save(recorded, "13T12:00:00");
        fixture.item("unsaved", None);
        let _saved = (fixture.archive)
            .update_channel(fixture.channel, &mut fixture.workspace, |channel| {
                channel.set_order(source, Tab::Shorts, vec!["short".into()]);
            })
            .unwrap();
        let rows = home_list(&fixture.archive, &fixture.workspace, HomeList::Saved).unwrap();
        assert_eq!(titles(&rows), ["late", "recorded", "early"]);
        assert_eq!(rows[1].saved_at, Some(at("12T12:20:00")));
    }

    #[test]
    fn a_recording_without_a_listed_duration_goes_by_its_measured_length() {
        let mut fixture = Fixture::new();
        let item = fixture.item("recorded", None);
        let mut media = (fixture.archive)
            .stage_media(MediaKind::Video, Origin::Recording)
            .unwrap();
        std::fs::write(media.path(), b"media").unwrap();
        media.set_map(vec![Span {
            at: 0.0,
            broadcast: 60.0,
            length: 7140.0,
            estimated: false,
        }]);
        let workspace = &mut fixture.workspace;
        let _saved = (fixture.archive)
            .update_item(item, Some(&media), &[], workspace, |item| {
                item.duration = None;
                item.keep_started(at("12T22:00:00"));
                item.live = Some(Live::Provisional);
            })
            .unwrap();
        fixture.workspace.set_position(item, 3600.0).unwrap();
        let home = fixture.home();
        assert_eq!(home.unfinished[0].seconds_left, Some(3600));
        assert_eq!(home.saved[0].saved_at, Some(at("13T00:00:00")));
    }

    #[test]
    fn home_holds_the_first_of_a_long_list() {
        let mut fixture = Fixture::new();
        for day in 1..=PREVIEW + 2 {
            let item = fixture.item(&format!("{day}"), None);
            fixture.save(item, &format!("{day:02}T00:00:00"));
        }
        let saved = titles(&fixture.home().saved);
        assert_eq!(saved.len(), PREVIEW);
        assert_eq!(saved[0], format!("{}", PREVIEW + 2));
        assert_eq!(fixture.all(HomeList::Saved).len(), PREVIEW + 2);
    }
}
