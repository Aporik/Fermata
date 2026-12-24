use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::*;
use crate::archive::{Channel, ItemEntry, ItemId, Saved, TimeUnit};
use crate::channels::kind_of;
use crate::discovery::Class;

const CHANNEL: &str = "UC-example";

/// Answers from fixtures and records every request.
struct Replay {
    responses: HashMap<Request, String>,
    sent: Vec<Request>,
}

impl Replay {
    fn upstream() -> Self {
        let channel = || CHANNEL.to_owned();
        let browse = |tab| Request::BrowseFirst {
            channel: channel(),
            tab,
        };
        let next = |token: &str| Request::BrowseNext {
            token: Token(token.to_owned()),
        };
        let responses = [
            (
                Request::Rss {
                    channel: channel(),
                    feed: Feed::Uploads,
                },
                include_str!("fixtures/feed.xml"),
            ),
            (browse(Tab::Videos), include_str!("fixtures/videos.json")),
            (
                next("videos-page-2"),
                include_str!("fixtures/videos-2.json"),
            ),
            (
                next("videos-page-3"),
                include_str!("fixtures/videos-3.json"),
            ),
            (browse(Tab::Shorts), include_str!("fixtures/shorts.json")),
            (browse(Tab::Live), include_str!("fixtures/no-live-tab.json")),
        ];
        Self {
            responses: responses
                .into_iter()
                .map(|(request, body)| (request, body.to_owned()))
                .collect(),
            sent: Vec::new(),
        }
    }

    fn edit(&mut self, request: &Request, from: &str, to: &str) {
        let body = self.responses.get_mut(request).unwrap();
        assert!(body.contains(from));
        *body = body.replace(from, to);
    }

    fn categories(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for request in &self.sent {
            *counts.entry(request.category()).or_default() += 1;
        }
        counts
    }
}

impl Transport for Replay {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        self.sent.push(request.clone());
        let body = self.responses.get(request).cloned();
        // Most channels have no membership program.
        if body.is_none() && request.category() == "rss_members" {
            return Err(NotFound.into());
        }
        body.ok_or_else(|| "connection reset".into())
    }
}

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    owner: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    _dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Example", vec![SourceId::youtube(CHANNEL)]);
        let saved = archive.create_channel(&channel, &mut workspace).unwrap();
        assert!(matches!(saved, Saved::Indexed));
        Self {
            archive,
            workspace,
            owner: channel.id(),
            _dir: dir,
        }
    }

    fn scan(&mut self, upstream: &mut Replay) -> Result<Vec<Page>, Error> {
        let mut scan = Scan::new(self.owner, &SourceId::youtube(CHANNEL));
        let mut pages = Vec::new();
        while let Some(page) = scan.step(upstream, &mut self.archive, &mut self.workspace)? {
            pages.push(page);
        }
        Ok(pages)
    }

    fn item(&self, video: &str) -> &ItemEntry {
        let id = self.id(video);
        &self.archive.catalog().items[&id]
    }

    fn id(&self, video: &str) -> ItemId {
        let source = SourceId::youtube(video);
        self.archive.catalog().item_by_source(&source).unwrap()
    }

    /// Every item, keyed by video ID.
    fn identities(&self) -> BTreeMap<String, ItemId> {
        let items = self.archive.catalog().items.values();
        let identities: BTreeMap<_, _> = items
            .map(|item| (item.record.source().unwrap().id.clone(), item.record.id()))
            .collect();
        assert_eq!(identities.len(), self.archive.catalog().items.len());
        identities
    }

    fn history(&self, video: &str) -> Vec<String> {
        let dir = self
            .archive
            .root()
            .join(&self.item(video).folder)
            .join("history");
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect()
    }

    fn files(&self) -> BTreeMap<PathBuf, std::time::SystemTime> {
        fn walk(dir: &Path, files: &mut BTreeMap<PathBuf, std::time::SystemTime>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, files);
                } else if !path.ends_with("fermata.lock") {
                    files.insert(
                        path.clone(),
                        fs::metadata(&path).unwrap().modified().unwrap(),
                    );
                }
            }
        }
        let mut files = BTreeMap::new();
        walk(self.archive.root(), &mut files);
        files
    }
}

/// The counts of a page, without the video IDs it listed or whether it was a feed or a tab.
fn counts(page: Page) -> Page {
    Page {
        videos: Vec::new(),
        feed: None,
        tab: false,
        ..page
    }
}

fn page(created: usize, updated: usize, observed: usize) -> Page {
    Page {
        observed,
        created,
        updated,
        ..Page::default()
    }
}

#[test]
fn recent_items_are_indexed_before_the_historical_scan_ends() {
    let mut fixture = Fixture::new();
    let mut upstream = Replay::upstream();
    let mut scan = Scan::new(fixture.owner, &SourceId::youtube(CHANNEL));

    let first = scan.step(&mut upstream, &mut fixture.archive, &mut fixture.workspace);
    assert_eq!(first.unwrap().map(counts), Some(page(2, 0, 2)));
    let indexed = fixture.workspace.items().unwrap();
    assert_eq!(
        indexed[&fixture.id("vid-recent1")],
        *fixture.item("vid-recent1")
    );
    assert_eq!(indexed.len(), 2);

    let mut pages = Vec::new();
    while let Some(page) = scan
        .step(&mut upstream, &mut fixture.archive, &mut fixture.workspace)
        .unwrap()
    {
        pages.push(counts(page));
    }
    // Pages overlap with the feed and with each other. Each video still has one item.
    assert_eq!(
        pages,
        [
            // A channel without a membership program has no members feed.
            Page {
                absent: true,
                ..page(0, 0, 0)
            },
            page(2, 1, 3),
            page(1, 0, 2),
            page(0, 0, 0),
            page(0, 1, 1),
            page(0, 0, 0)
        ]
    );
    let videos: Vec<_> = fixture.identities().into_keys().collect();
    assert_eq!(
        videos,
        [
            "vid-older2",
            "vid-older3",
            "vid-older4",
            "vid-recent1",
            "vid-short1"
        ]
    );
    assert_eq!(
        fixture.workspace.items().unwrap(),
        fixture.archive.catalog().items
    );
}

#[test]
fn items_keep_the_most_precise_date_and_every_listed_field() {
    let mut fixture = Fixture::new();
    fixture.scan(&mut Replay::upstream()).unwrap();

    let recent = &fixture.item("vid-recent1").record;
    assert_eq!(recent.title, "Recent & upcoming");
    assert_eq!(
        recent.description.as_deref(),
        Some("First line\nSecond line")
    );
    assert_eq!(
        recent.published,
        Some(Published::Exact {
            at: "2026-12-10T09:30:00Z".parse().unwrap()
        })
    );
    assert_eq!(recent.duration, Some(754));
    assert_eq!(
        recent.thumbnails,
        [
            "https://i.ytimg.com/vi/vid-recent1/hqdefault.jpg",
            "https://i.ytimg.com/vi/vid-recent1/hq720.jpg"
        ]
    );
    assert!(recent.versions().is_empty());
    // Browsing added fields that the feed lacks, so the feed's version is history.
    assert_eq!(fixture.history("vid-recent1").len(), 1);

    let older = &fixture.item("vid-older2").record;
    assert!(matches!(
        older.published,
        Some(Published::Approximate {
            ago: 2,
            unit: TimeUnit::Month,
            ..
        })
    ));
    assert_eq!(fixture.item("vid-older3").record.published, None);
    assert!(fixture.history("vid-older2").is_empty());
}

#[test]
fn a_second_pass_writes_nothing_and_sends_the_same_list_requests() {
    let mut fixture = Fixture::new();
    let mut first = Replay::upstream();
    fixture.scan(&mut first).unwrap();
    let (files, identities) = (fixture.files(), fixture.identities());

    let mut second = Replay::upstream();
    let pages = fixture.scan(&mut second).unwrap();
    assert!(pages.iter().all(|page| page.created + page.updated == 0));
    assert_eq!(fixture.files(), files);
    assert_eq!(fixture.identities(), identities);

    // The request types admit no per-video detail or statistics request, so only counts vary.
    let expected = BTreeMap::from([
        ("browse-first", 3),
        ("browse-next", 2),
        ("rss", 1),
        ("rss_members", 1),
    ]);
    assert_eq!(first.categories(), expected);
    assert_eq!(second.categories(), expected);
    // The empty last page offered another token, which the scan did not follow.
    assert_eq!(first.sent, second.sent);
    assert!(!first.sent.contains(&Request::BrowseNext {
        token: Token("videos-page-4".to_owned())
    }));
}

#[test]
fn a_tab_title_never_replaces_a_stored_one_and_only_the_feed_renames() {
    let mut fixture = Fixture::new();
    fixture.scan(&mut Replay::upstream()).unwrap();
    // Only the tabs list this video, so their title is the one it has.
    assert_eq!(fixture.item("vid-older2").record.title, "Older two");

    let mut upstream = Replay::upstream();
    let videos = Request::BrowseFirst {
        channel: CHANNEL.to_owned(),
        tab: Tab::Videos,
    };
    let feed = Request::Rss {
        channel: CHANNEL.to_owned(),
        feed: Feed::Uploads,
    };
    upstream.edit(&videos, "Recent & upcoming", "Translated recent");
    upstream.edit(&videos, "Older two", "Translated two");
    let pages = fixture.scan(&mut upstream).unwrap();
    assert!(pages.iter().all(|page| page.updated == 0));
    assert_eq!(
        fixture.item("vid-recent1").record.title,
        "Recent & upcoming"
    );
    assert_eq!(fixture.item("vid-older2").record.title, "Older two");

    upstream.edit(&feed, "Recent &amp; upcoming", "Renamed recent");
    fixture.scan(&mut upstream).unwrap();
    assert_eq!(fixture.item("vid-recent1").record.title, "Renamed recent");
    let files = fixture.files();
    let pages = fixture.scan(&mut upstream).unwrap();
    assert!(pages.iter().all(|page| page.created + page.updated == 0));
    assert_eq!(fixture.files(), files);
}

#[test]
fn a_tab_titles_a_new_item_and_the_feed_corrects_it() {
    let mut fixture = Fixture::new();
    let mut upstream = Replay::upstream();
    let feed = Request::Rss {
        channel: CHANNEL.to_owned(),
        feed: Feed::Uploads,
    };
    let videos = Request::BrowseFirst {
        channel: CHANNEL.to_owned(),
        tab: Tab::Videos,
    };
    let body = upstream.responses.remove(&feed).unwrap();
    upstream.edit(&videos, "Recent & upcoming", "Translated recent");
    fixture.scan(&mut upstream).unwrap();
    assert_eq!(
        fixture.item("vid-recent1").record.title,
        "Translated recent"
    );

    upstream.responses.insert(feed, body);
    fixture.scan(&mut upstream).unwrap();
    assert_eq!(
        fixture.item("vid-recent1").record.title,
        "Recent & upcoming"
    );
}

#[test]
fn a_new_thumbnail_keeps_the_previous_record_as_history() {
    let mut fixture = Fixture::new();
    fixture.scan(&mut Replay::upstream()).unwrap();
    let id = fixture.id("vid-older2");

    let mut upstream = Replay::upstream();
    let videos = Request::BrowseFirst {
        channel: CHANNEL.to_owned(),
        tab: Tab::Videos,
    };
    upstream.edit(
        &videos,
        "vid-older2/hq720.jpg",
        "vid-older2/hq720_custom.jpg",
    );
    fixture.scan(&mut upstream).unwrap();

    let item = &fixture.item("vid-older2").record;
    assert_eq!(item.id(), id);
    assert_eq!(
        item.thumbnails,
        [
            "https://i.ytimg.com/vi/vid-older2/hq720.jpg",
            "https://i.ytimg.com/vi/vid-older2/hq720_custom.jpg"
        ]
    );
    let history = fixture.history("vid-older2");
    assert_eq!(history.len(), 1);
    assert!(history[0].contains("\"Older two\"") && !history[0].contains("hq720_custom"));
}

#[test]
fn interrupted_pagination_keeps_saved_pages_and_a_restart_converges() {
    let mut fixture = Fixture::new();
    let mut failing = Replay::upstream();
    let page_2 = Request::BrowseNext {
        token: Token("videos-page-2".to_owned()),
    };
    failing.responses.remove(&page_2);

    let mut scan = Scan::new(fixture.owner, &SourceId::youtube(CHANNEL));
    let mut step = || scan.step(&mut failing, &mut fixture.archive, &mut fixture.workspace);
    for _ in 0..3 {
        assert!(step().unwrap().is_some());
    }
    assert!(matches!(step(), Err(Error::Transport { request, .. }) if request == page_2));
    assert_eq!(step().unwrap(), None);
    let partial = fixture.identities();
    assert_eq!(partial.len(), 4);

    let mut upstream = Replay::upstream();
    fixture.scan(&mut upstream).unwrap();
    let full = fixture.identities();
    assert_eq!(full.len(), 5);
    assert!(partial.iter().all(|(video, id)| full[video] == *id));
    assert_eq!(upstream.sent[0].category(), "rss");

    let mut clean = Fixture::new();
    clean.scan(&mut Replay::upstream()).unwrap();
    // Equal apart from permanent IDs and observation times.
    let records = |fixture: &Fixture| -> Vec<_> {
        let mut records: Vec<_> = fixture
            .archive
            .catalog()
            .items
            .values()
            .map(|entry| {
                let mut record = entry.record.clone();
                if let Some(Published::Approximate { observed, .. }) = &mut record.published {
                    *observed = jiff::Timestamp::UNIX_EPOCH;
                }
                let video = record.source().unwrap().id.clone();
                (
                    video,
                    record.title,
                    record.description,
                    record.published,
                    record.duration,
                    record.thumbnails,
                )
            })
            .collect();
        records.sort_by(|a, b| a.0.cmp(&b.0));
        records
    };
    assert_eq!(records(&fixture), records(&clean));
}

#[test]
fn a_failed_feed_leaves_approximate_dates_until_a_later_feed_refines_them() {
    let mut fixture = Fixture::new();
    let mut upstream = Replay::upstream();
    let feed = Request::Rss {
        channel: CHANNEL.to_owned(),
        feed: Feed::Uploads,
    };
    upstream
        .responses
        .insert(feed.clone(), "<html>503</html>".to_owned());

    let pages = fixture.scan(&mut upstream).unwrap();
    assert!(pages[0].skipped_error.as_ref().unwrap().contains("rss"));
    assert_eq!(fixture.identities().len(), 5);
    let recent = &fixture.item("vid-recent1").record;
    assert!(matches!(
        recent.published,
        Some(Published::Approximate { .. })
    ));
    assert_eq!(recent.description, None);

    fixture.scan(&mut Replay::upstream()).unwrap();
    let recent = &fixture.item("vid-recent1").record;
    assert!(matches!(recent.published, Some(Published::Exact { .. })));
    assert_eq!(fixture.history("vid-recent1").len(), 1);
}

#[test]
fn missing_runs_follow_their_last_seen_neighbor_across_pages() {
    let mut prefix = Prefix {
        original: ["first", "a", "x", "y", "b", "c", "tail"]
            .map(String::from)
            .to_vec(),
        ..Prefix::default()
    };
    prefix.extend(["b", "a"].into_iter());
    assert_eq!(prefix.merged(), ["b", "c", "tail", "first", "a", "x", "y"]);
    prefix.extend(["a", "c"].into_iter());
    assert_eq!(prefix.merged(), ["b", "first", "a", "x", "y", "c", "tail"]);
}

#[test]
fn a_new_upload_only_changes_channel_order_and_its_own_record_even_when_interrupted() {
    let mut fixture = Fixture::new();
    fixture.scan(&mut Replay::upstream()).unwrap();
    let before = fixture.files();
    let mut replay = Replay::upstream();
    let first = Request::BrowseFirst {
        channel: CHANNEL.to_owned(),
        tab: Tab::Videos,
    };
    let body = replay.responses.get_mut(&first).unwrap();
    let mut listing: serde_json::Value = serde_json::from_str(body).unwrap();
    let rows=listing.pointer_mut("/contents/twoColumnBrowseResultsRenderer/tabs/1/tabRenderer/content/richGridRenderer/contents").unwrap().as_array_mut().unwrap();
    let upload = rows[0].to_string().replace("vid-recent1", "new-upload");
    rows.insert(0, serde_json::from_str(&upload).unwrap());
    // A private video drops out of the middle of the first page.
    rows.remove(2);
    *body = listing.to_string();
    replay.responses.remove(&Request::BrowseNext {
        token: Token("videos-page-2".into()),
    });
    assert!(fixture.scan(&mut replay).is_err());
    let channel = &fixture.archive.catalog().channels[&fixture.owner].record;
    assert_eq!(
        channel.orders()[0].videos,
        [
            "new-upload",
            "vid-recent1",
            "vid-older2",
            "vid-older3",
            "vid-older4"
        ]
    );
    assert_eq!(channel.orders()[1].videos, ["vid-short1"]);
    let after = fixture.files();
    for (path, modified) in before {
        if path.ends_with("item.json") {
            assert_eq!(after[&path], modified);
        }
    }
}

#[test]
fn a_fresh_workspace_restores_the_same_timeline_without_transport() {
    let mut fixture = Fixture::new();
    fixture.scan(&mut Replay::upstream()).unwrap();
    let owner = fixture.owner;
    let timeline = |workspace: &Workspace| {
        let channels = workspace.channels().unwrap();
        let items = workspace.items().unwrap();
        let mut rows: Vec<_> = items.values().collect();
        let dates = workspace.dates().unwrap();
        archive::order::sort_newest_first(
            &channels[&owner].record,
            &mut rows,
            |entry| &entry.record,
            &dates,
        );
        rows.into_iter()
            .map(|entry| entry.record.id())
            .collect::<Vec<_>>()
    };
    let expected = timeline(&fixture.workspace);
    assert_eq!(expected.len(), 5);
    let root = fixture.archive.root().to_owned();
    drop(fixture.archive);
    drop(fixture.workspace);
    let mut archive = Archive::open(root).unwrap();
    let mut workspace = Workspace::open(fixture._dir.path().join("fresh.db")).unwrap();
    archive.reindex(&mut workspace).unwrap();
    assert_eq!(timeline(&workspace), expected);
}

/// A tab page of a channel that YouTube calls `name`.
fn named(tab: &str, name: &str, handle: &str) -> String {
    let mut page: serde_json::Value = serde_json::from_str(tab).unwrap();
    page["metadata"]["channelMetadataRenderer"] = serde_json::json!({
        "title": name,
        "vanityChannelUrl": format!("http://www.youtube.com/{handle}"),
    });
    page.to_string()
}

#[test]
fn a_scan_names_its_source_and_one_without_metadata_keeps_the_name() {
    let mut f = Fixture::new();
    let source = SourceId::youtube(CHANNEL);
    let shorts = Request::BrowseFirst {
        channel: CHANNEL.into(),
        tab: Tab::Shorts,
    };
    let known = |f: &Fixture| f.workspace.source_name(&source).unwrap();
    let called = |name: &str, handle: Option<&str>| {
        Some(SourceName {
            name: name.into(),
            handle: handle.map(str::to_owned),
        })
    };
    f.scan(&mut Replay::upstream()).unwrap();
    assert_eq!(known(&f), None);
    for (name, handle, stored) in [
        ("Creator", "@creator", called("Creator", Some("@creator"))),
        (
            "Creator",
            "@%EB%B3%84%EB%B9%9B%EC%9E%91%EC%97%85%EC%8B%A4",
            called("Creator", Some("@별빛작업실")),
        ),
        (
            "Creator",
            "@%E3%81%BB%E3%81%97%E3%81%AE%E3%81%93%E3%81%86%E3%81%BC%E3%81%86",
            called("Creator", Some("@ほしのこうぼう")),
        ),
        ("Creator", "@star%2", called("Creator", Some("@star%2"))),
        ("Creator", "@star%+1", called("Creator", Some("@star%+1"))),
        ("Creator", "@star%FF", called("Creator", Some("@star%FF"))),
        (" Renamed ", "channel/UC-example", called("Renamed", None)),
        (" ", "@creator", called("Renamed", None)),
    ] {
        let mut upstream = Replay::upstream();
        let body = named(include_str!("fixtures/shorts.json"), name, handle);
        upstream.responses.insert(shorts.clone(), body);
        f.scan(&mut upstream).unwrap();
        assert_eq!(known(&f), stored);
    }
    f.scan(&mut Replay::upstream()).unwrap();
    assert_eq!(known(&f), called("Renamed", None));
    let mut offline = Replay {
        responses: HashMap::new(),
        sent: Vec::new(),
    };
    assert!(f.scan(&mut offline).is_err());
    assert_eq!(known(&f), called("Renamed", None));
}

#[test]
fn duplicate_channel_stops_before_transport() {
    let mut f = Fixture::new();
    let root = f.archive.root().to_owned();
    let folder = root.join(&f.archive.catalog().channels[&f.owner].folder);
    let duplicate = root.join("channels/copy");
    fs::create_dir(&duplicate).unwrap();
    fs::copy(folder.join("channel.json"), duplicate.join("channel.json")).unwrap();
    drop(f.archive);
    f.archive = Archive::open(root).unwrap();
    assert!(
        f.archive
            .catalog()
            .problems
            .iter()
            .any(|p| matches!(p.kind,archive::ProblemKind::DuplicateChannel(id) if id==f.owner))
    );
    let mut replay = Replay::upstream();
    assert!(matches!(
        f.scan(&mut replay),
        Err(Error::Archive(archive::Error::UnknownChannel(_)))
    ));
    assert!(replay.sent.is_empty());
}

#[test]
fn repeated_continuation_ends_the_scan() {
    let mut f = Fixture::new();
    let mut replay = Replay::upstream();
    replay.edit(
        &Request::BrowseNext {
            token: Token("videos-page-2".into()),
        },
        "videos-page-3",
        "videos-page-2",
    );
    assert!(matches!(f.scan(&mut replay), Err(Error::Response { .. })));
    assert_eq!(replay.sent.len(), 4);
}

#[test]
fn private_leading_video_keeps_its_following_neighbor_across_restart() {
    let run = |restart| {
        let mut f = Fixture::new();
        let source = SourceId::youtube(CHANNEL);
        let _ = f
            .archive
            .update_channel(f.owner, &mut f.workspace, |channel| {
                channel.set_order(source.clone(), Tab::Videos, vec!["A".into(), "B".into()]);
            })
            .unwrap();
        let mut replay = Replay::upstream();
        for (request, pointer, id) in [
            (
                Request::BrowseFirst {
                    channel: CHANNEL.into(),
                    tab: Tab::Videos,
                },
                "/contents/twoColumnBrowseResultsRenderer/tabs/1/tabRenderer/content/richGridRenderer/contents",
                "N",
            ),
            (
                Request::BrowseNext {
                    token: Token("videos-page-2".into()),
                },
                "/onResponseReceivedActions/0/appendContinuationItemsAction/continuationItems",
                "B",
            ),
        ] {
            let body = replay.responses.get_mut(&request).unwrap();
            let mut json: serde_json::Value = serde_json::from_str(body).unwrap();
            let rows = json.pointer_mut(pointer).unwrap().as_array_mut().unwrap();
            rows.retain(|row| row.get("continuationItemRenderer").is_some());
            let video = serde_json::json!({"contentId":id,"contentType":"LOCKUP_CONTENT_TYPE_VIDEO","metadata":{"lockupMetadataViewModel":{"title":{"content":id}}}});
            rows.insert(
                0,
                serde_json::json!({"richItemRenderer":{"content":{"lockupViewModel":video}}}),
            );
            *body = json.to_string();
        }
        if restart {
            let mut scan = Scan::new(f.owner, &source);
            for _ in 0..3 {
                scan.step(&mut replay, &mut f.archive, &mut f.workspace)
                    .unwrap();
            }
            assert_eq!(
                f.archive.catalog().channels[&f.owner]
                    .record
                    .order(&source, Tab::Videos),
                ["N", "A", "B"]
            );
            let root = f.archive.root().to_owned();
            drop(f.archive);
            f.archive = Archive::open(root).unwrap();
        }
        f.scan(&mut replay).unwrap();
        let channel = &f.archive.catalog().channels[&f.owner].record;
        assert_eq!(channel.order(&source, Tab::Videos), ["N", "A", "B"]);
        channel.orders().to_vec()
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn recent_fetches_until_first_overlap_or_one_page_for_an_empty_tab() {
    for (known, expected) in [
        (None, 0),
        (Some("vid-recent1"), 0),
        (Some("vid-older4"), 1),
        (Some("unseen"), 2),
    ] {
        let mut f = Fixture::new();
        let source = SourceId::youtube(CHANNEL);
        if let Some(id) = known {
            let _saved = f
                .archive
                .update_channel(f.owner, &mut f.workspace, |channel| {
                    channel.set_order(source.clone(), Tab::Videos, vec![id.into()])
                })
                .unwrap();
        }
        let mut scan = Scan::with_mode(f.owner, &source, ScanMode::Recent);
        let mut replay = Replay::upstream();
        while let Some(prepared) = scan.prepare(&f.archive).unwrap() {
            (_, scan) = prepared
                .fetch(&mut replay)
                .unwrap()
                .commit(&mut f.archive, &mut f.workspace)
                .unwrap();
        }
        let counts = replay.categories();
        assert_eq!(counts["rss"], 1);
        assert_eq!(counts["rss_members"], 1);
        assert_eq!(counts["browse-first"], 3);
        assert_eq!(
            counts.get("browse-next").copied().unwrap_or_default(),
            expected
        );
    }
}

#[test]
fn failed_browse_fetch_ends_split_scan() {
    let mut f = Fixture::new();
    let mut replay = Replay::upstream();
    replay.responses.clear();
    let mut scan = Scan::new(f.owner, &SourceId::youtube(CHANNEL));
    let page = scan
        .step(&mut replay, &mut f.archive, &mut f.workspace)
        .unwrap()
        .unwrap();
    assert!(page.skipped_error.is_some());
    let members = scan
        .step(&mut replay, &mut f.archive, &mut f.workspace)
        .unwrap()
        .unwrap();
    // A channel without a membership program has no members feed, which is no failure.
    assert_eq!(members.skipped_error, None);
    let prepared = scan.prepare(&f.archive).unwrap().unwrap();
    assert!(prepared.fetch(&mut replay).is_err());
}

#[test]
fn an_empty_page_ends_a_playlist_only_after_a_short_first_page_or_at_its_count() {
    // `count` entries, the last `unavailable` of them without a title.
    let listing =
        |count: usize, unavailable: usize, next: Option<&str>, total: Option<usize>| Listing {
            observations: vec![
                Observation {
                    video: SourceId::youtube("video"),
                    title: String::new(),
                    original_title: false,
                    description: None,
                    published: None,
                    duration: None,
                    thumbnails: Vec::new(),
                    broadcast: None,
                    marks: crate::index::Seen::default(),
                    seen: Timestamp::UNIX_EPOCH,
                };
                count - unavailable
            ],
            unavailable,
            next: next.map(|token| Token(token.to_owned())),
            total,
            absent: false,
            name: None,
            avatar: None,
        };
    // A first page of `first`, then a full page, then an empty one.
    let ended = |first: usize, unavailable: usize, total: Option<usize>| {
        let playlist = Playlist::default()
            .after(listing(first, unavailable, Some("2"), total))
            .unwrap()
            .unwrap()
            .after(listing(playlist::PAGE, 0, Some("3"), None))
            .unwrap()
            .unwrap();
        playlist.after(listing(0, 0, None, None))
    };
    // A short first page, as when some uploads are hidden, means a small playlist.
    assert!(matches!(ended(98, 0, None), Ok(None)));
    assert!(matches!(ended(playlist::PAGE, 0, Some(200)), Ok(None)));
    assert!(ended(playlist::PAGE, 0, None).is_err());
    assert!(ended(playlist::PAGE, 0, Some(1234)).is_err());
    // Unavailable entries fill the page and count toward the total.
    assert!(ended(playlist::PAGE, 3, None).is_err());
    assert!(matches!(ended(playlist::PAGE, 3, Some(200)), Ok(None)));
}

#[test]
fn the_members_feed_marks_its_videos_until_a_tab_shows_one_without_the_badge() {
    let mut fixture = Fixture::new();
    let mut upstream = Replay::upstream();
    let members = Request::Rss {
        channel: CHANNEL.to_owned(),
        feed: Feed::Members,
    };
    let feed = include_str!("fixtures/feed.xml").to_owned();
    upstream.responses.insert(members, feed);
    let source = SourceId::youtube(CHANNEL);
    let mut scan = Scan::with_mode(fixture.owner, &source, ScanMode::Feed(Feed::Members));
    let marked = |fixture: &Fixture, video: &str| {
        let facts = fixture.workspace.item_facts().unwrap();
        facts.marks(fixture.id(video)).members
    };
    scan.step(&mut upstream, &mut fixture.archive, &mut fixture.workspace)
        .unwrap();
    assert!(marked(&fixture, "vid-recent1"));
    assert!(marked(&fixture, "vid-short1"));
    // No tab lists either yet, and the feed links the Short as one.
    let kind =
        |video: &str| kind_of(&fixture.archive, &fixture.workspace, fixture.item(video)).unwrap();
    assert_eq!(kind("vid-short1"), Tab::Shorts);
    assert_eq!(kind("vid-recent1"), Tab::Videos);

    fixture.scan(&mut upstream).unwrap();
    assert!(!marked(&fixture, "vid-recent1"));
    // The Shorts tab shows no badges, so it says nothing.
    assert!(marked(&fixture, "vid-short1"));
}

#[test]
fn a_scan_ends_with_the_newest_members_only_uploads_and_goes_without_them() {
    let mut fixture = Fixture::new();
    let mut upstream = Replay::upstream();
    upstream.responses.insert(
        Request::Rss {
            channel: CHANNEL.to_owned(),
            feed: Feed::Members,
        },
        include_str!("fixtures/feed.xml").to_owned(),
    );
    // The listing fails, and what the tabs listed stays.
    let pages = fixture.scan(&mut upstream).unwrap();
    assert!(pages.last().unwrap().skipped_error.is_some());
    fixture.item("vid-recent1");

    let members = Request::Members {
        channel: CHANNEL.to_owned(),
    };
    let listing = include_str!("fixtures/members.json").replace("2 weeks", "Streamed 2 weeks");
    upstream.responses.insert(members.clone(), listing);
    let source = SourceId::youtube(CHANNEL);
    let now = Timestamp::now();
    fixture.workspace.subscribe(fixture.owner, now).unwrap();
    fixture.workspace.mark_source_scanned(&source, now).unwrap();
    let pages = fixture.scan(&mut upstream).unwrap();
    // It names a next page, which only the signed-in listing reads.
    assert_eq!(upstream.sent.last(), Some(&members));
    let last = pages.last().unwrap();
    assert_eq!((last.created, last.skipped_error.as_ref()), (2, None));
    let kind =
        |video: &str| kind_of(&fixture.archive, &fixture.workspace, fixture.item(video)).unwrap();
    assert_eq!(kind("mem-recent1"), Tab::Live);
    assert_eq!(kind("mem-older2"), Tab::Videos);
    let facts = fixture.workspace.item_facts().unwrap();
    assert!(facts.marks(fixture.id("mem-older2")).members);
    // One without a date may be airing or scheduled, which the Live tab tells.
    let class = |video: &str| {
        let discovery = fixture.workspace.discovery(fixture.id(video)).unwrap();
        discovery.map(|discovery| discovery.class)
    };
    assert_eq!(class("mem-recent1"), Some(Class::Seen));
    assert_eq!(class("mem-older2"), None);
}

/// How many commits changed the Workspace so far, which SQLite counts at byte 24 of the file.
fn commits(fixture: &Fixture) -> u32 {
    let file = fs::read(fixture._dir.path().join("workspace.db")).unwrap();
    u32::from_be_bytes(file[24..28].try_into().unwrap())
}

/// Saves the first page of the Videos tab as `upstream` answers it.
fn list_videos(fixture: &mut Fixture, upstream: &mut Replay) -> Result<Page, Error> {
    let source = SourceId::youtube(CHANNEL);
    let scan = Scan::with_mode(fixture.owner, &source, ScanMode::Recent).without_feeds();
    let fetched = (scan.prepare(&fixture.archive)?.unwrap()).fetch(upstream)?;
    let (page, _) = fetched.commit(&mut fixture.archive, &mut fixture.workspace)?;
    Ok(page)
}

/// Whether `video` has a row that matches its record, and a discovery.
fn known(fixture: &Fixture, video: &str) -> (bool, bool) {
    let source = SourceId::youtube(video);
    let Some(id) = fixture.archive.catalog().item_by_source(&source) else {
        return (false, false);
    };
    let row = fixture.workspace.items().unwrap().get(&id).cloned();
    (
        row.as_ref() == fixture.archive.catalog().items.get(&id),
        fixture.workspace.discovery(id).unwrap().is_some(),
    )
}

#[test]
fn a_page_commits_its_rows_once_and_a_known_page_commits_nothing() {
    let mut fixture = Fixture::new();
    let now = Timestamp::now();
    fixture.workspace.subscribe(fixture.owner, now).unwrap();
    let mut upstream = Replay::upstream();

    let before = commits(&fixture);
    let page = list_videos(&mut fixture, &mut upstream).unwrap();
    assert_eq!((page.created, page.sightings.len()), (3, 3));
    // The rows of the page, and then the order of the tab with the channel's record.
    assert_eq!(commits(&fixture) - before, 2);

    let before = commits(&fixture);
    list_videos(&mut fixture, &mut upstream).unwrap();
    assert_eq!(commits(&fixture), before);
}

#[test]
fn a_page_that_fails_in_the_middle_keeps_the_rows_of_the_items_before() {
    let mut fixture = Fixture::new();
    let now = Timestamp::now();
    fixture.workspace.subscribe(fixture.owner, now).unwrap();
    let mut upstream = Replay::upstream();
    // The feed saves the first video of the tab, which the tab then lists second.
    let mut feed = Scan::new(fixture.owner, &SourceId::youtube(CHANNEL));
    feed.step(&mut upstream, &mut fixture.archive, &mut fixture.workspace)
        .unwrap();
    let videos = Request::BrowseFirst {
        channel: CHANNEL.to_owned(),
        tab: Tab::Videos,
    };
    let body = upstream.responses.get_mut(&videos).unwrap();
    let mut listing: serde_json::Value = serde_json::from_str(body).unwrap();
    let rows = "/contents/twoColumnBrowseResultsRenderer/tabs/1/tabRenderer/content/richGridRenderer/contents";
    let rows = listing.pointer_mut(rows).unwrap().as_array_mut().unwrap();
    rows.swap(0, 1);
    *body = listing.to_string();

    let stored = fixture.item("vid-recent1").clone();
    let obstacle = (fixture.archive.root())
        .join(&stored.folder)
        .join("item.json.tmp");
    fs::create_dir(&obstacle).unwrap();
    let failed = list_videos(&mut fixture, &mut upstream);
    assert!(
        matches!(failed, Err(Error::Archive(archive::Error::Io { .. }))),
        "{failed:?}"
    );
    assert_eq!(known(&fixture, "vid-older2"), (true, true));
    assert_eq!(*fixture.item("vid-recent1"), stored);
    assert_eq!(known(&fixture, "vid-recent1"), (true, true));
    assert_eq!(known(&fixture, "vid-older3"), (false, false));

    fs::remove_dir(&obstacle).unwrap();
    let page = list_videos(&mut fixture, &mut upstream).unwrap();
    assert_eq!((page.created, page.updated), (1, 1));
    for video in ["vid-older2", "vid-recent1", "vid-older3"] {
        assert_eq!(known(&fixture, video), (true, true));
    }
}

#[test]
fn a_page_whose_commit_fails_leaves_a_stale_index_that_a_save_or_an_opening_repairs() {
    for reopen in [false, true] {
        let mut fixture = Fixture::new();
        let now = Timestamp::now();
        fixture.workspace.subscribe(fixture.owner, now).unwrap();
        let mut upstream = Replay::upstream();
        // Another reader lets the page write its rows and refuses only the commit.
        let database = fixture._dir.path().join("workspace.db");
        let reader = rusqlite::Connection::open(&database).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM items;")
            .unwrap();
        fixture.workspace.fail_fast_when_blocked();
        let failed = list_videos(&mut fixture, &mut upstream);
        assert!(matches!(failed, Err(Error::Workspace(_))), "{failed:?}");
        drop(reader);
        // The Archive holds the page, and the Workspace nothing of it.
        assert_eq!(fixture.archive.catalog().items.len(), 3);
        assert!(fixture.workspace.items().unwrap().is_empty());
        assert_eq!(known(&fixture, "vid-older2"), (false, false));

        if reopen {
            let root = fixture.archive.root().to_owned();
            drop(fixture.archive);
            fixture.archive = Archive::open(root).unwrap();
            fixture.archive.reindex(&mut fixture.workspace).unwrap();
        } else {
            let source = SourceId::youtube("UC-other");
            let _saved = (fixture.archive)
                .link_channel_source(fixture.owner, source, &mut fixture.workspace)
                .unwrap();
        }
        assert_eq!(known(&fixture, "vid-older2"), (true, false));
        assert_eq!(
            fixture.workspace.items().unwrap(),
            fixture.archive.catalog().items
        );

        // The next listing finds the items and records what the failed commit took along.
        let page = list_videos(&mut fixture, &mut upstream).unwrap();
        assert_eq!((page.created, page.sightings.len()), (0, 3));
        assert_eq!(known(&fixture, "vid-older2"), (true, true));
    }
}

#[test]
fn a_page_keeps_no_discoveries_when_its_rows_end_the_transaction() {
    let mut fixture = Fixture::new();
    let now = Timestamp::now();
    fixture.workspace.subscribe(fixture.owner, now).unwrap();
    // The disk is too full for the channel's row. The page rebuilds the stale index and fails at
    // the same row, where SQLite rolls back the whole transaction.
    fixture.workspace.stop_growing();
    let saved =
        (fixture.archive).update_channel(fixture.owner, &mut fixture.workspace, |channel| {
            channel.name = "x".repeat(100_000);
        });
    assert!(matches!(saved, Ok(Saved::IndexStale(_))));
    let failed = list_videos(&mut fixture, &mut Replay::upstream());
    assert!(matches!(failed, Err(Error::Workspace(_))));
    assert_eq!(fixture.archive.catalog().items.len(), 3);
    for video in ["vid-recent1", "vid-older2", "vid-older3"] {
        assert_eq!(known(&fixture, video), (false, false));
    }
}
