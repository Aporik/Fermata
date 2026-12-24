use serde_json::json;

use super::super::fixture::{Db, Link};
use super::super::{Installed, Layers, UserSongs, suggest};
use super::*;
use crate::archive::ItemId;
use crate::archive::music::{SongKind, UserSong};

fn new_id<T: std::str::FromStr<Err: std::fmt::Debug>>() -> T {
    uuid::Uuid::new_v4().to_string().parse().unwrap()
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

/// A live item recorded from its start, with a VOD saved 30 seconds late when `vod`.
fn item(vod: bool) -> Item {
    let recording = new_id::<String>();
    let mut versions = vec![json!({
        "id": recording, "file": format!("{recording}.mkv"), "kind": "video", "origin": "recording",
        "map": [{ "at": 0.0, "broadcast": 0.0, "length": 7200.0 }],
    })];
    if vod {
        versions.push(json!({
            "id": new_id::<String>(), "file": "vod.mkv", "kind": "video", "origin": "vod",
            "map": [{ "at": 0.0, "broadcast": 30.0, "length": 7000.0 }],
        }));
    }
    serde_json::from_value(json!({
        "format": 1,
        "id": new_id::<ItemId>(),
        "title": "【歌枠】Evening",
        "versions": versions,
        "representative": recording,
        "live": "settled",
    }))
    .unwrap()
}

#[derive(Clone)]
struct Source<'a> {
    kind: SourceKind,
    id: &'a str,
    text: &'a str,
    pinned: bool,
    observed: i64,
}

fn comment<'a>(id: &'a str, text: &'a str) -> Source<'a> {
    Source {
        kind: SourceKind::Comment,
        id,
        text,
        pinned: false,
        observed: 0,
    }
}

fn snapshot(source: &Source) -> Snapshot {
    Snapshot {
        kind: source.kind,
        id: source.id.into(),
        text: source.text.into(),
        stamps: Vec::new(),
        author_handle: (source.kind == SourceKind::Comment).then(|| format!("@{}", source.id)),
        author_channel_id: None,
        observed: at(source.observed),
    }
}

/// Every snapshot, with the last of each source as its latest text.
fn sources(item: &Item, all: &[Source]) -> SetlistSources {
    let mut snapshots = serde_json::Map::new();
    let mut states: Vec<(String, serde_json::Value)> = Vec::new();
    for source in all {
        let snapshot = snapshot(source);
        let hash = snapshot.hash();
        snapshots.insert(hash.clone(), serde_json::to_value(&snapshot).unwrap());
        let state =
            json!({ "latest": hash, "pinned": source.pinned, "uploader": false, "absent": false });
        let key = format!("{:?}{}", source.kind, source.id);
        match states.iter_mut().find(|(k, _)| *k == key) {
            Some((_, old)) => *old = state,
            None => states.push((key, state)),
        }
    }
    serde_json::from_value(json!({
        "format": 1,
        "item": item.id(),
        "snapshots": snapshots,
        "sources": states.into_iter().map(|(_, s)| s).collect::<Vec<_>>(),
    }))
    .unwrap()
}

fn hash(source: &Source) -> String {
    snapshot(source).hash()
}

fn catalog() -> (tempfile::TempDir, Installed) {
    let mut db = Db::new();
    let kumo = db.artist("Kumo", &[]);
    let sora = db.work("Sora", &[]);
    db.simple("Sora", (kumo, "Kumo"), &[Link::of(sora)]);
    db.simple("Sorairo", (kumo, "Kumo"), &[]);
    db.simple("A", (kumo, "Kumo"), &[]);
    db.simple("Ab", (kumo, "Kumo"), &[]);
    db.install()
}

fn titles(view: &View) -> Vec<(String, bool, bool)> {
    (view.rows.iter())
        .map(|row| {
            (
                row.songs
                    .iter()
                    .map(|s| s.title.as_str())
                    .collect::<Vec<_>>()
                    .join("+"),
                row.non_song,
                row.links.is_empty(),
            )
        })
        .collect()
}

const PINNED: &str = "0:10 Sora / Kumo\n3:00 Ame / Kumo\n6:00 Yuki / Kumo";
const LONG: &str =
    "0:10 Sora / Kumo\n1:00 MC\n2:00 a\n3:00 b\n4:00 c\n5:00 d\n6:00 e\n7:00 f\n8:00 g\n9:00 h";

#[test]
fn a_pinned_comment_beats_a_longer_one_and_lines_sort_dim_and_place() {
    let (_dir, db) = catalog();
    let item = item(false);
    let all = [
        comment("long", LONG),
        Source {
            pinned: true,
            ..comment("pin", "6:00 Yuki / Kumo\n0:10 Sora / Kumo\n3:00 MC")
        },
    ];
    let sources = sources(&item, &all);
    let view = view(&item, Some(&sources), None, &db, &Bar::clock(On::Item)).unwrap();
    assert_eq!(view.shown, Some(Choice::Snapshot(hash(&all[1]))));
    assert_eq!(view.candidates[0].choice, Choice::Snapshot(hash(&all[1])));
    assert!(view.singing);
    assert_eq!(
        titles(&view),
        [
            ("Sora".into(), false, false),
            ("MC".into(), true, true),
            ("Yuki".into(), false, true),
        ]
    );
    // Only the recording is saved, so remote times stay unplaced.
    assert_eq!(view.rows[0].start.unwrap().at, None);
    assert_eq!(view.rows[0].raw, "0:10 Sora / Kumo");
    assert_eq!(view.candidates[0].times.len(), 3);
    assert!(view.candidates[0].times.iter().all(|t| t.at.is_none()));
    assert_eq!(
        view.candidates[0].label,
        Label::Comment {
            author: Some("@pin".into())
        }
    );
}

#[test]
fn a_saved_vod_places_remote_times_on_the_item_clock() {
    let (_dir, db) = catalog();
    let item = item(true);
    let all = [Source {
        kind: SourceKind::Chapters,
        id: "chapters",
        text: "0:00:10 Sora / Kumo\n0:03:00 Ame\n1:00:00 Yuki",
        pinned: false,
        observed: 0,
    }];
    let sources = sources(&item, &all);
    let view = view(&item, Some(&sources), None, &db, &Bar::clock(On::Item)).unwrap();
    assert_eq!(view.rows[0].start.unwrap().at, Some(40.0));
    assert_eq!(view.candidates[0].label, Label::Chapters);
    let times: Vec<_> = (view.candidates[0].times.iter())
        .map(|t| (t.start, t.end, t.at))
        .collect();
    assert_eq!(
        times,
        [
            (0, 7, Some(40.0)),
            (20, 27, Some(210.0)),
            (32, 39, Some(3630.0))
        ]
    );
}

#[test]
fn a_correction_can_restore_a_song_in_a_rewound_talk_list() {
    let (_dir, db) = catalog();
    let item = item(false);
    let source = comment(
        "list",
        "SETLIST\n10:00 Sora / Kumo\n15:00 Two / Band\n20:00 Three / Band\n\n\
         1:00 Greeting\n2:00 Sorairo\n3:00 Plans",
    );
    let sources = sources(&item, &[source]);
    let bar = Bar::clock(On::Item);
    let before = view(&item, Some(&sources), None, &db, &bar).unwrap();
    let topic = &before.rows[1];
    assert!(topic.non_song && topic.links.is_empty());
    let edit = Edit::Change {
        row: topic.key.clone(),
        change: Change {
            non_song: Some(false),
            ..Change::default()
        },
    };
    let corrected = apply(&item, Some(&sources), None, &db, edit, &bar).unwrap();
    let after = view(&item, Some(&sources), Some(&corrected), &db, &bar).unwrap();
    assert!(!after.rows[1].non_song);
    assert_eq!(after.rows[1].songs[0].title, "Sorairo");
    assert!(after.rows[0].non_song && after.rows[2].non_song);
}

#[test]
fn corrections_override_lines_and_survive_a_changed_source() {
    let (_dir, db) = catalog();
    let item = item(false);
    let first = comment("c1", PINNED);
    let mut setlist = Setlist::new(item.id());
    let user = UserSong::new("Ame".into(), "Kumo".into(), at(1));
    let medley = vec![
        SongLink {
            kind: SongKind::User,
            id: user.id().to_string(),
            title: "Ame".into(),
            artist: "Kumo".into(),
            recording: None,
        },
        SongLink {
            kind: SongKind::Work,
            id: new_id::<String>(),
            title: "Kaze".into(),
            artist: "Fuu".into(),
            recording: None,
        },
    ];
    let sources = sources(&item, std::slice::from_ref(&first));
    let row = |line| RowKey::Line {
        snapshot: hash(&first),
        line,
    };
    let edits = [
        (
            row(2),
            Change {
                links: Some(medley.clone()),
                ..Change::default()
            },
        ),
        (
            row(3),
            Change {
                removed: Some(true),
                start: Some(Start::At { seconds: 400.0 }),
                ..Change::default()
            },
        ),
        // Equal to the collected values, so nothing is kept.
        (
            row(1),
            Change {
                non_song: Some(false),
                links: Some(
                    view(&item, Some(&sources), None, &db, &Bar::clock(On::Item))
                        .unwrap()
                        .rows[0]
                        .links
                        .clone(),
                ),
                ..Change::default()
            },
        ),
    ];
    for (row, change) in edits {
        setlist = apply(
            &item,
            Some(&sources),
            Some(&setlist),
            &db,
            Edit::Change { row, change },
            &Bar::clock(On::Item),
        )
        .unwrap();
    }
    assert_eq!(setlist.corrections.len(), 2);
    let shown = view(
        &item,
        Some(&sources),
        Some(&setlist),
        &db,
        &Bar::clock(On::Item),
    )
    .unwrap();
    let songs = &shown.rows[1].songs;
    assert_eq!(songs.len(), 2);
    assert_ne!(songs[0].key, songs[1].key);
    assert!(shown.rows[2].removed);
    assert_eq!(shown.rows[2].start.unwrap().at, Some(400.0));
    assert_eq!(shown.rows[2].original.unwrap().seconds, 360.0);

    // The comment changes upstream. The corrected text stays shown beside the new one.
    let changed = comment("c1", "0:10 Sora / Kumo\n3:00 Ame / Kumo");
    let both = self::sources(&item, &[first.clone(), changed.clone()]);
    let after = view(
        &item,
        Some(&both),
        Some(&setlist),
        &db,
        &Bar::clock(On::Item),
    )
    .unwrap();
    assert_eq!(after.shown, Some(Choice::Snapshot(hash(&first))));
    assert_eq!(after.candidates.len(), 2);
    assert_eq!(after.candidates[0].source, after.candidates[1].source);
    let plain = view(&item, Some(&both), None, &db, &Bar::clock(On::Item)).unwrap();
    assert_eq!(plain.shown, Some(Choice::Snapshot(hash(&changed))));
}

#[test]
fn adding_to_a_collected_list_copies_it_and_done_drops_an_empty_authored_list() {
    let (_dir, db) = catalog();
    let item = item(true);
    let source = comment("c1", PINNED);
    let sources = sources(&item, std::slice::from_ref(&source));
    let removed = apply(
        &item,
        Some(&sources),
        None,
        &db,
        Edit::Change {
            row: RowKey::Line {
                snapshot: hash(&source),
                line: 2,
            },
            change: Change {
                removed: Some(true),
                ..Change::default()
            },
        },
        &Bar::clock(On::Item),
    )
    .unwrap();
    let new = NewRow {
        start: Some(500.0),
        title: "Hoshi".into(),
        artist: Some("Kumo".into()),
        non_song: false,
        links: Vec::new(),
    };
    let added = apply(
        &item,
        Some(&sources),
        Some(&removed),
        &db,
        Edit::Add {
            from: Some(Choice::Snapshot(hash(&source))),
            row: new.clone(),
        },
        &Bar::clock(On::Item),
    )
    .unwrap();
    let shown = view(
        &item,
        Some(&sources),
        Some(&added),
        &db,
        &Bar::clock(On::Item),
    )
    .unwrap();
    assert!(matches!(shown.shown, Some(Choice::Authored(_))));
    assert_eq!(shown.candidates.len(), 2);
    assert_eq!(
        titles(&shown),
        [
            ("Sora".into(), false, false),
            ("Yuki".into(), false, true),
            ("Hoshi".into(), false, true),
        ]
    );
    // The copy keeps placed times on the item's clock.
    assert_eq!(shown.rows[0].start.unwrap().seconds, 40.0);
    assert_eq!(
        shown.candidates[1].text,
        "0:40 Sora / Kumo\n6:30 Yuki / Kumo\n8:20 Hoshi / Kumo"
    );

    let mut setlist = added;
    for row in shown.rows {
        setlist = apply(
            &item,
            Some(&sources),
            Some(&setlist),
            &db,
            Edit::Change {
                row: row.key,
                change: Change {
                    removed: Some(true),
                    ..Change::default()
                },
            },
            &Bar::clock(On::Item),
        )
        .unwrap();
    }
    let empty = view(
        &item,
        Some(&sources),
        Some(&setlist),
        &db,
        &Bar::clock(On::Item),
    )
    .unwrap();
    assert!(matches!(empty.shown, Some(Choice::Authored(_))));
    assert!(empty.rows.is_empty());
    let done = apply(
        &item,
        Some(&sources),
        Some(&setlist),
        &db,
        Edit::Done,
        &Bar::clock(On::Item),
    )
    .unwrap();
    assert!(done.authored.is_empty());

    // Writing from nothing starts a list of one row.
    let written = apply(
        &item,
        None,
        None,
        &db,
        Edit::Add {
            from: None,
            row: new,
        },
        &Bar::clock(On::Item),
    )
    .unwrap();
    let shown = view(&item, None, Some(&written), &db, &Bar::clock(On::Item)).unwrap();
    assert_eq!(titles(&shown), [("Hoshi".into(), false, true)]);

    // A start moved past a copied end drops the end.
    let mut ranged = written;
    ranged.authored[0].rows[0].end = Some(SetlistTime {
        clock: Timebase::Item,
        seconds: 600.0,
    });
    let moved = apply(
        &item,
        None,
        Some(&ranged),
        &db,
        Edit::Change {
            row: shown.rows[0].key.clone(),
            change: Change {
                start: Some(Start::At { seconds: 700.0 }),
                ..Change::default()
            },
        },
        &Bar::clock(On::Item),
    )
    .unwrap();
    assert_eq!(moved.authored[0].rows[0].end, None);
}

#[test]
fn an_edit_aimed_at_a_replaced_or_deleted_text_reports_a_change() {
    let (_dir, db) = catalog();
    let item = item(false);
    let old = comment("c1", PINNED);
    let new = comment("c1", LONG);
    let both = sources(&item, &[old.clone(), new.clone()]);
    let choose = |choice| {
        apply(
            &item,
            Some(&both),
            None,
            &db,
            Edit::Delete { choice },
            &Bar::clock(On::Item),
        )
    };
    assert!(matches!(
        choose(Choice::Snapshot(hash(&old))),
        Err(EditError::Changed)
    ));
    let deleted = choose(Choice::Snapshot(hash(&new))).unwrap();
    let view = view(
        &item,
        Some(&both),
        Some(&deleted),
        &db,
        &Bar::clock(On::Item),
    )
    .unwrap();
    assert!(view.candidates.is_empty());
    assert_eq!(view.shown, None);
}

#[test]
fn the_singing_tag_overrides_the_title_both_ways() {
    let (_dir, db) = catalog();
    let item = item(false);
    let tag = |setlist: Option<&Setlist>, on| {
        apply(
            &item,
            None,
            setlist,
            &db,
            Edit::Singing { on },
            &Bar::clock(On::Item),
        )
        .unwrap()
    };
    assert!(
        view(&item, None, None, &db, &Bar::clock(On::Item))
            .unwrap()
            .singing
    );
    // The title suggests the tag, so only a stored off turns it off.
    let off = tag(None, false);
    assert_eq!(off.singing, Some(false));
    assert!(
        !view(&item, None, Some(&off), &db, &Bar::clock(On::Item))
            .unwrap()
            .singing
    );
    let on = tag(Some(&off), true);
    assert_eq!(on.singing, Some(true));
    assert!(
        view(&item, None, Some(&on), &db, &Bar::clock(On::Item))
            .unwrap()
            .singing
    );
}

#[test]
fn suggestions_match_title_prefixes_and_one_latin_letter_exactly() {
    let (_dir, db) = catalog();
    let song = UserSong::new("Sorano".into(), "Me".into(), at(0));
    let users = UserSongs::new([&song]);
    let layers = Layers(vec![&db, &users]);
    let found: Vec<_> = suggest("そら", &layers).unwrap();
    assert!(found.is_empty());
    let found: Vec<_> = (suggest("so", &layers).unwrap().into_iter())
        .map(|link| (link.title, link.kind))
        .collect();
    assert_eq!(
        found,
        [
            ("Sora".into(), SongKind::Work),
            ("Sorano".into(), SongKind::User),
            ("Sorairo".into(), SongKind::ArtistTitle),
        ]
    );
    let one: Vec<_> = (suggest("Ａ", &layers).unwrap().into_iter())
        .map(|link| link.title)
        .collect();
    assert_eq!(one, ["A"]);
    // Without the database, user songs still answer.
    assert_eq!(suggest("so", &users).unwrap().len(), 1);
    // Many longer titles that sort first leave room for the short one.
    let long: Vec<_> = (0..40)
        .map(|n| UserSong::new(format!("Soa long title {n:02}"), "Me".into(), at(0)))
        .chain([UserSong::new("Sox".into(), "Me".into(), at(0))])
        .collect();
    let users = UserSongs::new(&long);
    let found = suggest("so", &users).unwrap();
    assert_eq!(found.len(), 8);
    assert_eq!(found[0].title, "Sox");
}

#[test]
fn an_online_player_places_and_writes_times_on_the_online_video() {
    let (_dir, db) = catalog();
    let item = item(true);
    let source = comment("c1", PINNED);
    let sources = sources(&item, std::slice::from_ref(&source));
    let shown = view(&item, Some(&sources), None, &db, &Bar::clock(On::Remote)).unwrap();
    assert_eq!(shown.rows[0].start.unwrap().at, Some(10.0));
    assert_eq!(shown.candidates[0].times[0].at, Some(10.0));
    // A time set while the embed plays stays on the online video, which the VOD then places.
    let line = RowKey::Line {
        snapshot: hash(&source),
        line: 2,
    };
    let corrected = apply(
        &item,
        Some(&sources),
        None,
        &db,
        Edit::Change {
            row: line.clone(),
            change: Change {
                start: Some(Start::At { seconds: 200.0 }),
                ..Change::default()
            },
        },
        &Bar::clock(On::Remote),
    )
    .unwrap();
    assert_eq!(
        corrected.corrections[0].start,
        Some(SetlistTime {
            clock: Timebase::RemoteVod,
            seconds: 200.0,
        })
    );
    let local = view(
        &item,
        Some(&sources),
        Some(&corrected),
        &db,
        &Bar::clock(On::Item),
    )
    .unwrap();
    assert_eq!(local.rows[1].start.unwrap().at, Some(230.0));
    // A copy from the online player keeps its times there, and an item-clock time reaches the
    // online video through the VOD's map.
    let added = apply(
        &item,
        Some(&sources),
        Some(&corrected),
        &db,
        Edit::Add {
            from: Some(Choice::Snapshot(hash(&source))),
            row: NewRow {
                start: Some(500.0),
                title: "Hoshi".into(),
                artist: None,
                non_song: false,
                links: Vec::new(),
            },
        },
        &Bar::clock(On::Remote),
    )
    .unwrap();
    let rows = &added.authored[0].rows;
    assert!(
        rows.iter()
            .all(|row| row.start.unwrap().clock == Timebase::RemoteVod)
    );
    let shown = view(
        &item,
        Some(&sources),
        Some(&added),
        &db,
        &Bar::clock(On::Remote),
    )
    .unwrap();
    let starts: Vec<_> = shown.rows.iter().map(|r| r.start.unwrap().at).collect();
    assert_eq!(starts, [Some(10.0), Some(200.0), Some(360.0), Some(500.0)]);
    assert_eq!(
        place(
            &item,
            SetlistTime {
                clock: Timebase::Item,
                seconds: 530.0
            },
            On::Remote,
            false
        ),
        Some(500.0)
    );
}

#[test]
fn a_copied_range_ends_where_it_closes_at_a_cut() {
    let (_dir, db) = catalog();
    let recording = new_id::<String>();
    // The VOD lacks 300 seconds after its 1000th: its 1000th second ends one span and starts the
    // next.
    let item: Item = serde_json::from_value(json!({
        "format": 1,
        "id": new_id::<ItemId>(),
        "title": "【歌枠】Evening",
        "versions": [
            {
                "id": recording, "file": format!("{recording}.mkv"), "kind": "video", "origin": "recording",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": 7200.0 }],
            },
            {
                "id": new_id::<String>(), "file": "vod.mkv", "kind": "video", "origin": "vod",
                "map": [
                    { "at": 0.0, "broadcast": 30.0, "length": 1000.0 },
                    { "at": 1000.0, "broadcast": 1330.0, "length": 5000.0 },
                ],
            },
        ],
        "representative": recording,
        "live": "settled",
    }))
    .unwrap();
    let source = comment(
        "c1",
        "15:00-16:40 Sora / Kumo\n20:00 Ame / Kumo\n25:00 Yuki / Kumo",
    );
    let sources = sources(&item, std::slice::from_ref(&source));
    let copy = |on: On| {
        let added = apply(
            &item,
            Some(&sources),
            None,
            &db,
            Edit::Add {
                from: Some(Choice::Snapshot(hash(&source))),
                row: NewRow {
                    start: None,
                    title: "Hoshi".into(),
                    artist: None,
                    non_song: false,
                    links: Vec::new(),
                },
            },
            &Bar::clock(on),
        )
        .unwrap();
        let row = &added.authored[0].rows[0];
        (row.start.unwrap(), row.end.unwrap())
    };
    let time = |clock: Timebase, seconds: f64| SetlistTime { clock, seconds };
    assert_eq!(
        copy(On::Item),
        (time(Timebase::Item, 930.0), time(Timebase::Item, 1030.0))
    );
    assert_eq!(
        copy(On::Remote),
        (
            time(Timebase::RemoteVod, 900.0),
            time(Timebase::RemoteVod, 1000.0)
        )
    );
    // Both close the range where the collected line does.
    let end = time(Timebase::RemoteVod, 1000.0);
    assert_eq!(place(&item, end, On::Item, true), Some(1030.0));
}
