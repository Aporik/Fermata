//! Times on the bar past the clock's end, as edits write them and the view and tracks place them.

use serde_json::json;

use super::*;
use crate::archive::music::Choice;
use crate::music::{Change, Edit, NewRow, Start, apply};

/// A live item whose recording maps `clock` seconds, and a VOD that `vod_map` places.
fn recorded(clock: f64, vod_map: serde_json::Value) -> (Item, VersionId, VersionId) {
    let recording = new_id::<String>();
    let vod = new_id::<String>();
    let item = item(
        json!([
            {
                "id": recording, "file": format!("{recording}.mkv"), "kind": "video", "origin": "recording",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": clock }],
            },
            { "id": vod, "file": format!("{vod}.mkv"), "kind": "video", "origin": "vod", "map": vod_map },
        ]),
        &recording,
        true,
    );
    (item, recording.parse().unwrap(), vod.parse().unwrap())
}

/// The clock to `clock`, then the unplaced `vod` on its own time.
fn past_clock(clock: f64, recording: VersionId, vod: VersionId) -> Bar {
    Bar {
        on: On::Item,
        clock_end: clock,
        pieces: vec![
            piece(0.0, clock, recording, 0.0),
            piece(clock, clock + 6000.0, vod, 0.0),
        ],
        remote: None,
    }
}

#[test]
fn times_written_past_the_clock_keep_their_version_when_the_bar_changes() {
    let (item, recording, vod) = recorded(3600.0, json!([]));
    let bar = past_clock(3600.0, recording, vod);
    let catalog = Layers(Vec::new());
    let new = |from: Option<Choice>, start: f64, title: &str| Edit::Add {
        from,
        row: NewRow {
            start: Some(start),
            title: title.into(),
            artist: Some("Kumo".into()),
            non_song: false,
            links: Vec::new(),
        },
    };
    let sora = new(None, 3700.0, "Sora");
    let mut setlist = apply(&item, None, None, &catalog, sora, &bar).unwrap();
    let list = setlist.authored[0].id();
    let add = new(Some(Choice::Authored(list)), 100.0, "Ame");
    setlist = apply(&item, None, Some(&setlist), &catalog, add, &bar).unwrap();
    let starts: Vec<_> = (setlist.authored[0].rows.iter())
        .map(|row| row.start.unwrap())
        .collect();
    assert_eq!(
        starts,
        [at(Timebase::Version(vod), 100.0), at(Timebase::Item, 100.0)]
    );
    // Moving the start on the bar writes the VOD's own time again.
    let sora = setlist.authored[0].rows[0].id();
    let moved = Edit::Change {
        row: RowKey::Authored { id: sora },
        change: Change {
            start: Some(Start::At { seconds: 3800.0 }),
            ..Change::default()
        },
    };
    setlist = apply(&item, None, Some(&setlist), &catalog, moved, &bar).unwrap();
    assert_eq!(
        setlist.authored[0].rows[0].start,
        Some(at(Timebase::Version(vod), 200.0))
    );
    let shown = |item: &Item, bar: &Bar| {
        let rows = view(item, None, Some(&setlist), &catalog, bar)
            .unwrap()
            .rows;
        let at: Vec<_> = rows.iter().map(|row| row.start.unwrap().at).collect();
        (
            at,
            shape(&derive(item, &rows, &[], bar))
                .into_iter()
                .map(|t| (t.0.to_owned(), t.1))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        shown(&item, &bar),
        (
            vec![Some(100.0), Some(3800.0)],
            vec![("Ame".to_owned(), 100.0), ("Sora".to_owned(), 3800.0)]
        )
    );
    // A longer clock moves the VOD's stretch, and the song with it.
    let longer = past_clock(4000.0, recording, vod);
    assert_eq!(
        shown(&item, &longer),
        (
            vec![Some(100.0), Some(4200.0)],
            vec![("Ame".to_owned(), 100.0), ("Sora".to_owned(), 4200.0)]
        )
    );
    // Once a map places the VOD, its time lands on the clock.
    let placed: Item = {
        let mut record = serde_json::to_value(&item).unwrap();
        record["versions"][1]["map"] = json!([{ "at": 0.0, "broadcast": 50.0, "length": 3500.0 }]);
        serde_json::from_value(record).unwrap()
    };
    let clock = Bar {
        pieces: vec![piece(0.0, 3600.0, recording, 0.0)],
        ..past_clock(3600.0, recording, vod)
    };
    assert_eq!(
        shown(&placed, &clock),
        (
            vec![Some(100.0), Some(250.0)],
            vec![("Ame".to_owned(), 100.0), ("Sora".to_owned(), 250.0)]
        )
    );
}

#[test]
fn remote_times_of_an_unplaced_saved_copy_show_on_its_stretch() {
    let (item, recording, vod) = recorded(3600.0, json!([]));
    let bar = past_clock(3600.0, recording, vod);
    let rows = [row(1, "Sora", Some(at(Timebase::RemoteVod, 100.0)))];
    let time = at(Timebase::RemoteVod, 100.0);
    assert_eq!(bar.place(&item, time, false), Some(3700.0));
    assert_eq!(
        bar.place(&item, at(Timebase::RemoteVod, 6000.0), true),
        Some(9600.0)
    );
    assert_eq!(
        bar.place(&item, at(Timebase::RemoteVod, 6000.0), false),
        None
    );
    assert_eq!(
        shape(&derive(&item, &rows, &[], &bar)),
        [("Sora", 3700.0, 4060.0, true)]
    );
    // Seconds on the clock, or in a gap past it, stay on the clock.
    assert_eq!(bar.written(3599.0), at(Timebase::Item, 3599.0));
    assert_eq!(bar.written(9600.0), at(Timebase::Item, 9600.0));
}

#[test]
fn a_copy_keeps_times_the_player_plays_past_the_clock() {
    // An uncertain comparison left the VOD a map, but the player plays it after the clock.
    let map = json!([{ "at": 0.0, "broadcast": 30.0, "length": 3500.0 }]);
    let (item, recording, vod) = recorded(3600.0, map);
    let bar = Bar {
        pieces: vec![
            piece(0.0, 3600.0, recording, 0.0),
            piece(3600.0, 7100.0, vod, 0.0),
        ],
        ..past_clock(3600.0, recording, vod)
    };
    let snapshot = Snapshot {
        kind: SourceKind::Comment,
        id: "c1".into(),
        text: "1:40-3:20 Sora / Kumo\n5:00 Ame / Kumo".into(),
        stamps: Vec::new(),
        author_handle: Some("@c1".into()),
        author_channel_id: None,
        observed: Timestamp::UNIX_EPOCH,
    };
    let hash = snapshot.hash();
    let sources: SetlistSources = serde_json::from_value(json!({
        "format": 1,
        "item": item.id(),
        "snapshots": { hash.clone(): snapshot },
        "sources": [{ "latest": hash, "pinned": true, "uploader": false, "absent": false }],
    }))
    .unwrap();
    let catalog = Layers(Vec::new());
    let added = apply(
        &item,
        Some(&sources),
        None,
        &catalog,
        Edit::Add {
            from: Some(Choice::Snapshot(hash)),
            row: NewRow {
                start: Some(100.0),
                title: "Hoshi".into(),
                artist: None,
                non_song: false,
                links: Vec::new(),
            },
        },
        &bar,
    )
    .unwrap();
    let rows = &added.authored[0].rows;
    assert_eq!(
        (rows[0].start, rows[0].end),
        (
            Some(at(Timebase::RemoteVod, 100.0)),
            Some(at(Timebase::RemoteVod, 200.0))
        )
    );
    let shown = view(&item, Some(&sources), Some(&added), &catalog, &bar).unwrap();
    let starts: Vec<_> = (shown.rows.iter())
        .map(|row| (row.songs[0].title.clone(), row.start.unwrap().at))
        .collect();
    assert_eq!(
        starts,
        [
            ("Hoshi".to_owned(), Some(100.0)),
            ("Sora".to_owned(), Some(3700.0)),
            ("Ame".to_owned(), Some(3900.0))
        ]
    );
    assert_eq!(
        shape(&derive(&item, &shown.rows, &[], &bar)),
        [
            ("Hoshi", 100.0, 460.0, true),
            ("Sora", 3700.0, 3800.0, false),
            ("Ame", 3900.0, 4260.0, true)
        ]
    );
}
