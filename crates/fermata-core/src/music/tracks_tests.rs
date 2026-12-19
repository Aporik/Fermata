use jiff::Timestamp;
use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::archive::ItemId;
use crate::archive::music::Choice;
use crate::archive::music::{Correction, Setlist, SetlistSources, Snapshot, SongLink, SourceKind};
use crate::music::{Change, Edit, Layers, NewRow, On, RowTime, Song, Start, apply, view};

fn new_id<T: std::str::FromStr<Err: std::fmt::Debug>>() -> T {
    Uuid::new_v4().to_string().parse().unwrap()
}

fn item(versions: serde_json::Value, representative: &str, live: bool) -> Item {
    let mut record = json!({
        "format": if live { 1 } else { 2 },
        "id": new_id::<ItemId>(),
        "title": "Evening",
        "versions": versions,
        "representative": representative,
    });
    if live {
        record["live"] = json!("settled");
    }
    serde_json::from_value(record).unwrap()
}

/// An item saved once, whose own time is the clock.
fn saved(origin: &str) -> (Item, VersionId) {
    let id = new_id::<String>();
    let item = item(
        json!([{ "id": id, "kind": "video", "origin": origin }]),
        &id,
        false,
    );
    (item, id.parse().unwrap())
}

/// An upload's download, whose seconds are the online video's.
fn upload() -> (Item, VersionId) {
    saved("download")
}

fn at(clock: Timebase, seconds: f64) -> SetlistTime {
    SetlistTime { clock, seconds }
}

fn row(line: u32, title: &str, start: Option<SetlistTime>) -> Row {
    Row {
        key: RowKey::Line {
            snapshot: "list".into(),
            line,
        },
        start: start.map(|time| RowTime {
            clock: time.clock,
            seconds: time.seconds,
            at: None,
        }),
        end: None,
        length_ms: None,
        original: None,
        songs: vec![Song {
            title: title.into(),
            artist: Some("Kumo".into()),
            key: String::new(),
        }],
        non_song: false,
        links: Vec::new(),
        removed: false,
        raw: String::new(),
        first: false,
    }
}

fn song(line: u32, title: &str, seconds: f64) -> Row {
    row(line, title, Some(at(Timebase::Item, seconds)))
}

fn talk(line: u32, seconds: f64) -> Row {
    Row {
        non_song: true,
        ..song(line, "MC", seconds)
    }
}

fn link(title: &str) -> SongLink {
    SongLink {
        kind: SongKind::Work,
        id: Uuid::new_v4().to_string(),
        title: title.into(),
        artist: "Kumo".into(),
        recording: None,
    }
}

fn heard(duration: f64, spans: &[(f64, f64)]) -> Analysis {
    Analysis {
        duration,
        spans: (spans.iter())
            .map(|&(start, end)| Range { start, end })
            .collect(),
    }
}

fn alone(item: &Item, length: f64) -> Bar {
    Bar::alone(item.representative().unwrap().id, length)
}

fn derive(item: &Item, rows: &[Row], audio: &[(Analyzed, Analysis)], bar: &Bar) -> Vec<Track> {
    tracks(item, rows, audio, bar, &Layers(Vec::new())).unwrap()
}

/// Title, start, end and whether the end is estimated.
fn shape(tracks: &[Track]) -> Vec<(&str, f64, f64, bool)> {
    (tracks.iter())
        .map(|t| (t.title.as_str(), t.start, t.end, t.estimated))
        .collect()
}

#[test]
fn a_song_takes_the_span_it_starts_in_and_the_next_falls_back() {
    let (item, id) = upload();
    let rows = [song(1, "Sora", 100.0), song(2, "Ame", 400.0)];
    let audio = [(Analyzed::Version(id), heard(3600.0, &[(95.0, 380.0)]))];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &alone(&item, 3600.0))),
        [("Sora", 95.0, 380.0, false), ("Ame", 400.0, 760.0, true)]
    );
}

#[test]
fn songs_split_a_shared_span_at_each_start() {
    let (item, id) = upload();
    let rows = [song(1, "Sora", 100.0), song(2, "Ame", 200.0)];
    let audio = [(Analyzed::Version(id), heard(3600.0, &[(90.0, 500.0)]))];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &alone(&item, 3600.0))),
        [("Sora", 90.0, 200.0, false), ("Ame", 200.0, 500.0, false)]
    );
}

#[test]
fn a_span_needs_five_seconds_after_the_start_or_to_begin_within_fifteen() {
    let (item, id) = upload();
    let bar = alone(&item, 3600.0);
    let rows = [song(1, "Sora", 100.0)];
    let tail = [(Analyzed::Version(id), heard(3600.0, &[(50.0, 103.0)]))];
    assert_eq!(
        shape(&derive(&item, &rows, &tail, &bar)),
        [("Sora", 100.0, 460.0, true)]
    );
    let later = [(
        Analyzed::Version(id),
        heard(3600.0, &[(50.0, 103.0), (110.0, 300.0)]),
    )];
    assert_eq!(
        shape(&derive(&item, &rows, &later, &bar)),
        [("Sora", 100.0, 300.0, false)]
    );
    let too_late = [(Analyzed::Version(id), heard(3600.0, &[(116.0, 300.0)]))];
    assert_eq!(
        shape(&derive(&item, &rows, &too_late, &bar)),
        [("Sora", 100.0, 460.0, true)]
    );
    // A span that begins after the next row belongs to that row.
    let rows = [song(1, "Sora", 100.0), talk(2, 105.0)];
    assert_eq!(
        shape(&derive(&item, &rows, &later, &bar)),
        [("Sora", 100.0, 105.0, true)]
    );
}

#[test]
fn a_start_moves_back_to_its_span_only_without_crossing_what_precedes_it() {
    let (item, id) = upload();
    let bar = alone(&item, 3600.0);
    let audio = [(Analyzed::Version(id), heard(3600.0, &[(90.0, 300.0)]))];
    let mut first = song(1, "Sora", 0.0);
    first.end = Some(at(Timebase::Item, 95.0));
    let rows = [first, song(2, "Ame", 100.0)];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [("Sora", 0.0, 95.0, false), ("Ame", 100.0, 300.0, false)]
    );
    let rows = [talk(1, 92.0), song(2, "Ame", 100.0)];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [("Ame", 100.0, 300.0, false)]
    );
    // More than 15 seconds early stays at the row.
    let audio = [(Analyzed::Version(id), heard(3600.0, &[(80.0, 300.0)]))];
    let rows = [song(1, "Sora", 100.0)];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [("Sora", 100.0, 300.0, false)]
    );
}

#[test]
fn ends_come_from_the_list_then_audio_then_length_then_six_minutes() {
    let (item, id) = upload();
    let bar = alone(&item, 3600.0);
    let audio = [(Analyzed::Version(id), heard(3600.0, &[(95.0, 180.0)]))];
    // A written end beats audio and passes the next row, but not the media's end. The start
    // still moves back to its span.
    let mut written = song(1, "Sora", 100.0);
    written.end = Some(at(Timebase::Item, 330.0));
    let mut past = song(3, "Yuki", 3500.0);
    past.end = Some(at(Timebase::Item, 3700.0));
    let rows = [written, song(2, "Ame", 200.0), past];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [
            ("Sora", 95.0, 330.0, false),
            ("Ame", 200.0, 560.0, true),
            ("Yuki", 3500.0, 3600.0, false)
        ]
    );
    // The recording's length and 15 seconds, else six minutes, capped at the next row.
    let mut known = song(1, "Sora", 1000.0);
    known.links = vec![link("Sora")];
    known.length_ms = Some(240_000);
    let rows = [known.clone(), song(2, "Ame", 2000.0), talk(3, 2100.0)];
    assert_eq!(
        shape(&derive(&item, &rows, &[], &bar)),
        [
            ("Sora", 1000.0, 1255.0, true),
            ("Ame", 2000.0, 2100.0, true)
        ]
    );
    // An end that does not follow the start is no end.
    known.end = Some(at(Timebase::Item, 900.0));
    assert_eq!(
        shape(&derive(&item, &[known], &[], &bar)),
        [("Sora", 1000.0, 1255.0, true)]
    );
}

#[test]
fn a_medley_shares_its_span_and_skips_the_length_rule() {
    let (item, id) = upload();
    let bar = alone(&item, 3600.0);
    let mut medley = song(1, "", 100.0);
    medley.songs = vec![
        Song {
            title: "Sora".into(),
            artist: None,
            key: String::new(),
        },
        Song {
            title: "Ame".into(),
            artist: None,
            key: String::new(),
        },
    ];
    medley.links = vec![link("Sora"), link("Ame")];
    medley.length_ms = Some(60_000);
    assert_eq!(
        shape(&derive(&item, std::slice::from_ref(&medley), &[], &bar)),
        [("Sora + Ame", 100.0, 460.0, true)]
    );
    let audio = [(Analyzed::Version(id), heard(3600.0, &[(95.0, 500.0)]))];
    let rows = [medley, song(2, "Yuki", 300.0)];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [
            ("Sora + Ame", 95.0, 300.0, false),
            ("Yuki", 300.0, 500.0, false)
        ]
    );
}

#[test]
fn a_repeated_song_keeps_one_track_per_line() {
    let (item, _) = upload();
    let rows = [
        song(1, "Sora", 100.0),
        song(2, "Ame", 500.0),
        song(3, "Sora", 1000.0),
    ];
    let found = derive(&item, &rows, &[], &alone(&item, 3600.0));
    let keys: Vec<_> = (found.iter())
        .map(|t| (t.title.as_str(), t.start, t.row.clone()))
        .collect();
    assert_eq!(
        keys,
        [
            ("Sora", 100.0, Some(rows[0].key.clone())),
            ("Ame", 500.0, Some(rows[1].key.clone())),
            ("Sora", 1000.0, Some(rows[2].key.clone()))
        ]
    );
}

#[test]
fn removed_rows_neither_name_nor_bound_and_spans_name_themselves_without_songs() {
    let (item, id) = upload();
    let bar = alone(&item, 3600.0);
    let mut removed = song(2, "Ame", 150.0);
    removed.removed = true;
    let rows = [song(1, "Sora", 100.0), removed.clone(), talk(3, 400.0)];
    assert_eq!(
        shape(&derive(&item, &rows, &[], &bar)),
        [("Sora", 100.0, 400.0, true)]
    );
    let audio = [(
        Analyzed::Version(id),
        heard(3600.0, &[(500.0, 700.0), (f64::NAN, 9.0), (100.0, 300.0)]),
    )];
    let rows = [removed, talk(3, 400.0), row(4, "Yuki", None)];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [
            ("노래 1", 100.0, 300.0, false),
            ("노래 2", 500.0, 700.0, false)
        ]
    );
}

/// A live item recorded from its start for 2 hours, and its VOD, which began 30 seconds late
/// and lacks 300 seconds that a Studio cut removed after its first 1000.
fn promoted() -> (Item, VersionId, VersionId) {
    let recording = new_id::<String>();
    let vod = new_id::<String>();
    let item = item(
        json!([
            {
                "id": recording, "kind": "video", "origin": "recording",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": 7200.0 }],
            },
            {
                "id": vod, "kind": "video", "origin": "vod",
                "map": [
                    { "at": 0.0, "broadcast": 30.0, "length": 1000.0 },
                    { "at": 1000.0, "broadcast": 1330.0, "length": 5000.0 },
                ],
            },
        ]),
        &vod,
        true,
    );
    (item, recording.parse().unwrap(), vod.parse().unwrap())
}

fn piece(start: f64, end: f64, version: VersionId, at: f64) -> Piece {
    Piece {
        start,
        end,
        version,
        at,
    }
}

#[test]
fn after_a_promotion_remote_times_and_analyses_land_on_the_broadcast_clock() {
    let (item, recording, vod) = promoted();
    // The VOD plays where it is placed, and the recording fills its start and its cut.
    let bar = Bar {
        on: On::Item,
        clock_end: 7200.0,
        pieces: vec![
            piece(0.0, 30.0, recording, 0.0),
            piece(30.0, 1030.0, vod, 0.0),
            piece(1030.0, 1330.0, recording, 1030.0),
            piece(1330.0, 6330.0, vod, 1000.0),
            piece(6330.0, 7200.0, recording, 6330.0),
        ],
        remote: Some(6000.0),
    };
    let rows = [
        row(1, "Sora", Some(at(Timebase::RemoteVod, 100.0))),
        row(2, "Ame", Some(at(Timebase::RemoteVod, 1100.0))),
        row(3, "Yuki", Some(at(Timebase::Version(recording), 2000.0))),
    ];
    // Only the recording was analyzed, before the VOD replaced it.
    let audio = [(
        Analyzed::Version(recording),
        heard(7200.0, &[(125.0, 400.0), (1420.0, 1700.0)]),
    )];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [
            ("Sora", 125.0, 400.0, false),
            ("Ame", 1420.0, 1700.0, false),
            ("Yuki", 2000.0, 2360.0, true)
        ]
    );
}

#[test]
fn the_version_that_plays_a_second_names_its_singing() {
    let (item, recording, vod) = promoted();
    let bar = Bar {
        on: On::Item,
        clock_end: 1030.0,
        pieces: vec![
            piece(30.0, 500.0, vod, 0.0),
            piece(500.0, 600.0, recording, 500.0),
            piece(600.0, 1030.0, vod, 570.0),
        ],
        remote: None,
    };
    let rows = [row(1, "Sora", Some(at(Timebase::Item, 400.0)))];
    // The VOD is silent where only the recording plays, and the recording heard the song go on.
    let audio = [
        (
            Analyzed::Version(vod),
            heard(6000.0, &[(370.0, 470.0), (570.0, 800.0)]),
        ),
        (
            Analyzed::Version(recording),
            heard(7200.0, &[(450.0, 650.0)]),
        ),
    ];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [("Sora", 400.0, 830.0, false)]
    );
}

#[test]
fn nothing_matches_or_ends_across_a_cut() {
    let (item, _, vod) = promoted();
    let bar = Bar {
        on: On::Item,
        clock_end: 7200.0,
        pieces: vec![
            piece(30.0, 1030.0, vod, 0.0),
            piece(1330.0, 6330.0, vod, 1000.0),
        ],
        remote: Some(6001.0),
    };
    let mut sora = row(1, "Sora", Some(at(Timebase::RemoteVod, 950.0)));
    sora.end = Some(at(Timebase::RemoteVod, 1000.0));
    let rows = [
        sora,
        row(2, "Ame", Some(at(Timebase::RemoteVod, 990.0))),
        row(3, "Yuki", Some(at(Timebase::RemoteVod, 1100.0))),
    ];
    // The online video's analysis holds one run across the cut, which splits on the clock.
    let audio = [(Analyzed::Remote, heard(6004.0, &[(985.0, 1200.0)]))];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [
            ("Sora", 980.0, 1030.0, false),
            ("Ame", 1020.0, 1030.0, false),
            ("Yuki", 1430.0, 1530.0, false)
        ]
    );
    // Another cut of the online video says nothing of these seconds.
    let audio = [(Analyzed::Remote, heard(6007.0, &[(985.0, 1200.0)]))];
    let found = derive(&item, &rows, &audio, &bar);
    assert!(found.iter().skip(1).all(|t| t.estimated));
}

#[test]
fn an_unplaced_version_keeps_its_times_and_singing_on_its_own_stretch() {
    let recording = new_id::<String>();
    let vod = new_id::<String>();
    // The VOD's comparison placed nothing, so it plays after the broadcast's end.
    let item = item(
        json!([
            {
                "id": recording, "kind": "video", "origin": "recording",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": 3600.0 }],
            },
            { "id": vod, "kind": "video", "origin": "vod" },
        ]),
        &recording,
        true,
    );
    let (recording, vod): (VersionId, VersionId) =
        (recording.parse().unwrap(), vod.parse().unwrap());
    let bar = Bar {
        on: On::Item,
        clock_end: 3600.0,
        pieces: vec![
            piece(0.0, 3600.0, recording, 0.0),
            piece(3600.0, 7200.0, vod, 0.0),
        ],
        remote: Some(3600.0),
    };
    let rows = [
        row(1, "Sora", Some(at(Timebase::RemoteVod, 100.0))),
        row(2, "Ame", Some(at(Timebase::Item, 200.0))),
        row(3, "Yuki", Some(at(Timebase::Version(vod), 300.0))),
    ];
    let audio = [
        (Analyzed::Version(vod), heard(3600.0, &[(290.0, 500.0)])),
        (
            Analyzed::Version(recording),
            heard(3600.0, &[(1000.0, 1200.0)]),
        ),
    ];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [
            ("Ame", 200.0, 560.0, true),
            ("Sora", 3700.0, 3900.0, true),
            ("Yuki", 3900.0, 4100.0, false)
        ]
    );
}

#[test]
fn unrelated_clocks_place_nothing() {
    let (item, _) = saved("import");
    let other = new_id::<VersionId>();
    let bar = alone(&item, 3600.0);
    // An import is not the online video, and `other` is no version of the item.
    let rows = [
        row(1, "Sora", Some(at(Timebase::RemoteVod, 100.0))),
        row(2, "Ame", Some(at(Timebase::Version(other), 200.0))),
    ];
    let audio = [
        (Analyzed::Version(other), heard(3600.0, &[(100.0, 300.0)])),
        (Analyzed::Remote, heard(3600.0, &[(500.0, 700.0)])),
    ];
    assert!(
        derive(
            &item,
            &rows,
            &audio,
            &Bar {
                on: On::Item,
                remote: Some(3600.0),
                ..bar.clone()
            }
        )
        .is_empty()
    );
    // A download saved later without a map neither places times nor lends its singing, even
    // when it is as long as the import.
    let mut record = serde_json::to_value(&item).unwrap();
    let download = new_id::<String>();
    record["versions"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": download, "kind": "video", "origin": "download" }));
    let item: Item = serde_json::from_value(record).unwrap();
    let download: VersionId = download.parse().unwrap();
    let rows = [
        row(1, "Sora", Some(at(Timebase::Version(download), 100.0))),
        row(2, "Ame", Some(at(Timebase::RemoteVod, 200.0))),
    ];
    let audio = [
        (
            Analyzed::Version(download),
            heard(3600.0, &[(100.0, 300.0)]),
        ),
        (Analyzed::Remote, heard(3600.0, &[(500.0, 700.0)])),
    ];
    assert!(
        derive(
            &item,
            &rows,
            &audio,
            &Bar {
                on: On::Item,
                remote: Some(3600.0),
                ..bar
            }
        )
        .is_empty()
    );
}

#[test]
fn the_shown_list_brings_corrections_and_written_ranges() {
    let (item, _) = upload();
    let snapshot = Snapshot {
        kind: SourceKind::Comment,
        id: "c1".into(),
        text: "0:10-4:00 Sora / Kumo\n5:00 Ame / Kumo\n9:00 Yuki / Kumo".into(),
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
    let mut setlist = Setlist::new(item.id());
    setlist.corrections.push(Correction {
        snapshot: hash.clone(),
        line: 2,
        start: Some(at(Timebase::Item, 420.0)),
        non_song: None,
        removed: false,
        links: None,
    });
    setlist.corrections.push(Correction {
        snapshot: hash,
        line: 3,
        start: None,
        non_song: Some(true),
        removed: false,
        links: None,
    });
    let catalog = Layers(Vec::new());
    let shown = view(
        &item,
        Some(&sources),
        Some(&setlist),
        &catalog,
        &Bar::clock(On::Item),
    )
    .unwrap();
    let found = tracks(&item, &shown.rows, &[], &alone(&item, 3600.0), &catalog).unwrap();
    assert_eq!(
        shape(&found),
        [("Sora", 10.0, 240.0, false), ("Ame", 420.0, 540.0, true)]
    );
}

#[test]
fn a_link_the_person_chose_ends_by_its_recording_else_its_work() {
    let mut db = super::super::fixture::Db::new();
    let kumo = db.artist("Kumo", &[]);
    let sora = db.work("Sora", &[]);
    let recording = db.simple(
        "Sora",
        (kumo, "Kumo"),
        &[super::super::fixture::Link::of(sora)],
    );
    // Links saved before a merge reach the same recording and Work.
    let (merged_recording, merged_work) = (Uuid::new_v4(), Uuid::new_v4());
    db.redirect("recording", merged_recording, recording);
    db.redirect("work", merged_work, sora);
    let (_dir, installed) = db.install();
    let (item, _) = upload();
    let mut by_recording = song(1, "Sora", 100.0);
    by_recording.links = vec![SongLink {
        recording: Some(recording),
        ..link("Sora")
    }];
    let mut by_work = song(2, "Sora", 1000.0);
    by_work.links = vec![SongLink {
        id: sora.to_string(),
        ..link("Sora")
    }];
    let mut by_merged_recording = song(3, "Sora", 2000.0);
    by_merged_recording.links = vec![SongLink {
        recording: Some(merged_recording),
        ..link("Sora")
    }];
    let mut by_merged_work = song(4, "Sora", 3000.0);
    by_merged_work.links = vec![SongLink {
        id: merged_work.to_string(),
        ..link("Sora")
    }];
    let found = tracks(
        &item,
        &[by_recording, by_work, by_merged_recording, by_merged_work],
        &[],
        &alone(&item, 3600.0),
        &installed,
    )
    .unwrap();
    assert_eq!(
        shape(&found),
        [
            ("Sora", 100.0, 315.0, true),
            ("Sora", 1000.0, 1215.0, true),
            ("Sora", 2000.0, 2215.0, true),
            ("Sora", 3000.0, 3215.0, true)
        ]
    );
    drop(installed);
}

#[test]
fn a_piece_that_runs_on_past_the_clock_splits_at_its_end() {
    let recording = new_id::<String>();
    let vod = new_id::<String>();
    // The VOD outlasts the recording it was compared with, so its tail is only estimated.
    let item = item(
        json!([
            {
                "id": recording, "kind": "video", "origin": "recording",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": 1800.0 }],
            },
            {
                "id": vod, "kind": "video", "origin": "vod",
                "map": [
                    { "at": 0.0, "broadcast": 0.0, "length": 1800.0 },
                    { "at": 1800.0, "broadcast": 1800.0, "length": 600.0, "estimated": true },
                ],
            },
        ]),
        &vod,
        true,
    );
    let vod: VersionId = vod.parse().unwrap();
    // The player merged the placed stretch and the tail that follows it into one piece.
    let bar = Bar {
        on: On::Item,
        clock_end: 1800.0,
        pieces: vec![piece(0.0, 2400.0, vod, 0.0)],
        remote: Some(2400.0),
    };
    let rows = [
        row(1, "Sora", Some(at(Timebase::RemoteVod, 100.0))),
        row(2, "Ame", Some(at(Timebase::RemoteVod, 2000.0))),
    ];
    let audio = [(Analyzed::Version(vod), heard(2400.0, &[(1990.0, 2200.0)]))];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [("Sora", 100.0, 460.0, true), ("Ame", 1990.0, 2200.0, false)]
    );
}

#[test]
fn a_map_the_player_does_not_trust_places_nothing_on_the_clock() {
    let recording = new_id::<String>();
    let vod = new_id::<String>();
    // An uncertain comparison left the VOD a map, but the player plays it after the clock.
    let item = item(
        json!([
            {
                "id": recording, "kind": "video", "origin": "recording",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": 3600.0 }],
            },
            {
                "id": vod, "kind": "video", "origin": "vod",
                "map": [{ "at": 0.0, "broadcast": 30.0, "length": 3500.0 }],
            },
        ]),
        &recording,
        true,
    );
    let (recording, vod): (VersionId, VersionId) =
        (recording.parse().unwrap(), vod.parse().unwrap());
    let bar = Bar {
        on: On::Item,
        clock_end: 3600.0,
        pieces: vec![
            piece(0.0, 3600.0, recording, 0.0),
            piece(3600.0, 7100.0, vod, 0.0),
        ],
        remote: Some(3500.0),
    };
    let rows = [row(1, "Sora", Some(at(Timebase::RemoteVod, 100.0)))];
    let audio = [(Analyzed::Version(vod), heard(3500.0, &[(95.0, 300.0)]))];
    assert_eq!(
        shape(&derive(&item, &rows, &audio, &bar)),
        [("Sora", 3695.0, 3900.0, false)]
    );
}

/// A live item whose recording maps `clock` seconds, and a VOD that `vod_map` places.
fn recorded(clock: f64, vod_map: serde_json::Value) -> (Item, VersionId, VersionId) {
    let recording = new_id::<String>();
    let vod = new_id::<String>();
    let item = item(
        json!([
            {
                "id": recording, "kind": "video", "origin": "recording",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": clock }],
            },
            { "id": vod, "kind": "video", "origin": "vod", "map": vod_map },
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

/// Tracks on the online video `length` seconds long, which `audio` analyzed.
fn remote(item: &Item, rows: &[Row], audio: Option<&Analysis>, length: f64) -> Vec<Track> {
    let audio: Vec<_> = (audio.iter())
        .map(|analysis| (Analyzed::Remote, (*analysis).clone()))
        .collect();
    derive(item, rows, &audio, &Bar::online(Some(length)))
}

#[test]
fn spans_no_row_names_keep_the_analysis_and_its_own_start() {
    let (item, recording, vod) = promoted();
    let bar = Bar {
        on: On::Item,
        clock_end: 7200.0,
        pieces: vec![
            piece(0.0, 30.0, recording, 0.0),
            piece(30.0, 1030.0, vod, 0.0),
            piece(1030.0, 7200.0, recording, 1030.0),
        ],
        remote: None,
    };
    let audio = [(Analyzed::Version(vod), heard(6000.0, &[(100.0, 400.0)]))];
    let found = derive(&item, &[], &audio, &bar);
    assert_eq!(shape(&found), [("노래 1", 130.0, 430.0, false)]);
    // The bar's seconds follow the map. Where the VOD heard it does not.
    assert_eq!(
        found[0].audio,
        Some(Heard {
            version: Some(vod),
            start: 100.0
        })
    );
    let rows = [song(1, "Sora", 100.0)];
    assert_eq!(derive(&item, &rows, &audio, &bar)[0].audio, None);
}

#[test]
fn a_span_a_cut_splits_gives_parts_that_start_apart_in_the_sound() {
    let (item, recording, vod) = promoted();
    let bar = Bar {
        on: On::Item,
        clock_end: 7200.0,
        pieces: vec![
            piece(0.0, 30.0, recording, 0.0),
            piece(30.0, 1030.0, vod, 0.0),
            piece(1030.0, 7200.0, recording, 1030.0),
        ],
        remote: None,
    };
    let audio = [(Analyzed::Version(vod), heard(6000.0, &[(985.0, 1200.0)]))];
    let found = derive(&item, &[], &audio, &bar);
    let starts: Vec<f64> = (found.iter())
        .map(|track| track.audio.as_ref().unwrap().start)
        .collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(starts[0], 985.0);
    assert!(starts[1] > 985.0, "{starts:?}");
}

fn download(version: VersionId, second: i64) -> serde_json::Value {
    json!({
        "version": version, "formats": "137+251", "size": 1, "sha256": "0".repeat(64),
        "at": Timestamp::from_second(second).unwrap(),
    })
}

/// A second save that leaves the first download as representative.
fn redownload(map: serde_json::Value) -> (Item, VersionId) {
    let (saved, original) = upload();
    let current = new_id::<VersionId>();
    let mut record = serde_json::to_value(saved).unwrap();
    record["downloads"] = json!([download(original, 1), download(current, 2)]);
    if map != json!([]) {
        record["versions"][0]["map"] = json!([{ "at": 0, "broadcast": 0, "length": 600 }]);
    }
    record["versions"].as_array_mut().unwrap().push(json!({
        "id": current, "kind": "video", "origin": "download", "map": map,
    }));
    (serde_json::from_value(record).unwrap(), original)
}

#[test]
fn a_cut_redownload_places_remote_times_even_when_the_original_stays_representative() {
    let (item, original) = redownload(json!([
        { "at": 0, "broadcast": 0, "length": 100 },
        { "at": 100, "broadcast": 120, "length": 480 },
    ]));
    let cut = at(Timebase::RemoteVod, 100.0);
    assert_eq!(place(&item, cut, On::Item, false), Some(120.0));
    assert_eq!(place(&item, cut, On::Item, true), Some(100.0));
    let rows = [
        song(1, "Sora", 110.0),
        row(2, "Ame", Some(at(Timebase::Version(original), 150.0))),
    ];
    assert_eq!(
        shape(&remote(&item, &rows, None, 580.0)),
        [("Ame", 130.0, 490.0, true)]
    );
}

#[test]
fn an_unplaced_redownload_keeps_remote_times_and_singing_off_the_item_clock() {
    let (item, _) = redownload(json!([]));
    let time = at(Timebase::RemoteVod, 100.0);
    assert_eq!(place(&item, time, On::Item, false), None);
    assert_eq!(
        place(&item, at(Timebase::Item, 100.0), On::Remote, false),
        None
    );
    let bar = Bar {
        remote: Some(600.0),
        ..alone(&item, 600.0)
    };
    let audio = [(Analyzed::Remote, heard(600.0, &[(100.0, 300.0)]))];
    assert!(derive(&item, &[], &audio, &bar).is_empty());
}

#[test]
fn a_manual_save_after_promotion_decides_placement_across_restore_and_discard() {
    let (promoted, _, vod) = promoted();
    let current = new_id::<VersionId>();
    let mut record = serde_json::to_value(promoted).unwrap();
    record["downloads"] = json!([download(vod, 1), download(current, 2)]);
    let versions = record["versions"].as_array_mut().unwrap();
    versions.insert(
        1,
        json!({
            "id": current, "kind": "video", "origin": "download",
            "map": [{ "at": 0, "broadcast": 60, "length": 6000 }],
        }),
    );
    let item: Item = serde_json::from_value(record.clone()).unwrap();
    let time = at(Timebase::RemoteVod, 100.0);
    assert_eq!(place(&item, time, On::Item, false), Some(160.0));

    let discarded = record["versions"].as_array_mut().unwrap().remove(1);
    record["trash"] = json!([{
        "version": discarded, "reason": "requested", "at": Timestamp::from_second(3).unwrap(),
    }]);
    let item: Item = serde_json::from_value(record).unwrap();
    assert_eq!(place(&item, time, On::Item, false), None);
}

#[test]
fn online_tracks_place_remote_times_as_written_and_others_through_the_saved_copy() {
    let (item, _, vod) = promoted();
    // The broadcast clock reaches the VOD through its map, which lacks the cut.
    let rows = [
        row(1, "Sora", Some(at(Timebase::RemoteVod, 100.0))),
        row(2, "Ame", Some(at(Timebase::Item, 1530.0))),
        row(3, "Yuki", Some(at(Timebase::Item, 1100.0))),
        row(4, "Kaze", Some(at(Timebase::Version(vod), 2000.0))),
    ];
    let found = remote(&item, &rows, None, 6000.0);
    assert_eq!(
        shape(&found),
        [
            ("Sora", 100.0, 460.0, true),
            ("Ame", 1200.0, 1560.0, true),
            ("Kaze", 2000.0, 2360.0, true),
        ]
    );
    // A written end at a cut maps through the span it closes.
    let closed = [Row {
        end: Some(at(Timebase::Item, 1030.0)),
        ..row(1, "Sora", Some(at(Timebase::Item, 980.0)))
    }];
    assert_eq!(
        shape(&remote(&item, &closed, None, 6000.0)),
        [("Sora", 950.0, 1000.0, false)]
    );
    // An online-only item places only remote times.
    let online: Item = serde_json::from_value(json!({
        "format": 1, "id": new_id::<ItemId>(), "title": "Evening", "versions": [],
    }))
    .unwrap();
    assert_eq!(
        shape(&remote(&online, &rows, None, 6000.0)),
        [("Sora", 100.0, 460.0, true)]
    );
}

#[test]
fn online_analysis_applies_within_five_seconds_of_the_embed() {
    let (item, _) = saved("import");
    let analysis = heard(3600.0, &[(500.0, 700.0), (3500.0, 3600.0)]);
    let found = remote(&item, &[], Some(&analysis), 3596.0);
    assert_eq!(
        shape(&found),
        [
            ("노래 1", 500.0, 700.0, false),
            ("노래 2", 3500.0, 3596.0, false)
        ]
    );
    assert_eq!(
        found[0].audio,
        Some(Heard {
            version: None,
            start: 500.0
        })
    );
    assert!(remote(&item, &[], Some(&analysis), 3606.0).is_empty());
    let rows = [row(1, "Sora", Some(at(Timebase::RemoteVod, 498.0)))];
    assert_eq!(
        shape(&remote(&item, &rows, Some(&analysis), 3600.0)),
        [("Sora", 498.0, 700.0, false)]
    );
}
