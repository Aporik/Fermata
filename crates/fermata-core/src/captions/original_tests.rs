use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::music::tracks::Piece;

const AUTOMATIC: &str = "auto.vtt";

/// No cue where nothing is published.
fn track(
    item: &Item,
    bar: &Bar,
    alone: Option<VersionId>,
    read: impl Fn(&Attachment) -> Option<Vec<u8>>,
) -> Track {
    published(item, bar, alone, read).unwrap_or_default()
}

fn bar() -> Bar {
    Bar::clock(On::Item)
}

fn video() -> (Item, VersionId, VersionId) {
    let first = Uuid::new_v4().to_string();
    let vod = Uuid::new_v4().to_string();
    let item = serde_json::from_value(json!({
        "format": 2, "id": Uuid::new_v4().to_string(), "title": "Test",
        "versions": [
            {"id": first, "file": format!("{first}.mkv"), "kind":"video", "origin":"import",
             "map":[{"at":0,"broadcast":2,"length":50}]},
            {"id": vod, "file": format!("{vod}.mkv"), "kind":"video","origin":"download",
             "map":[{"at":0,"broadcast":0,"length":5},
                    {"at":5,"broadcast":10,"length":5},
                    {"at":10,"broadcast":15,"length":5,"estimated":true}]}
        ],
        "representative": first,
        "attachments":[
            {"file":"info.json","kind":"info"},
            {"file":"unlabelled.vtt","kind":{"subtitles":null}},
            {"file":"translation.vtt","kind":{"subtitles":"en"}},
            {"file":"empty.vtt","kind":{"subtitles":"ja"}},
            {"file":"original.vtt","kind":{"subtitles":"JA-jp"}},
            {"file":"second.vtt","kind":{"subtitles":"ja"}},
            {"file":AUTOMATIC,"kind":{"automatic_captions":"en-US"}}
        ]
    }))
    .unwrap();
    (item, first.parse().unwrap(), vod.parse().unwrap())
}

fn read(a: &Attachment) -> Option<Vec<u8>> {
    match a.file.as_str() {
        "info.json" => Some(br#"{"language":"jpn_JP"}"#.to_vec()),
        "empty.vtt" => Some(Vec::new()),
        file => Some(format!("WEBVTT\n\n00:04.000 --> 00:06.000\n{file}\n").into_bytes()),
    }
}

/// Reads `original.vtt` as these whole seconds.
fn cues(seconds: &[(u32, u32)]) -> impl Fn(&Attachment) -> Option<Vec<u8>> {
    let cues: String = (seconds.iter())
        .map(|(start, end)| format!("00:{start:02}.000 --> 00:{end:02}.000\n{start}\n\n"))
        .collect();
    move |a| match a.file.as_str() {
        "original.vtt" => Some(format!("WEBVTT\n\n{cues}").into_bytes()),
        "info.json" => read(a),
        _ => None,
    }
}

fn times(track: &Track) -> Vec<(f64, f64)> {
    track.cues.iter().map(|c| (c.start, c.end)).collect()
}

fn parted(track: &Track) -> Vec<(f64, bool)> {
    let starts = track.cues.iter().map(|cue| cue.start);
    starts.zip(track.parted.iter().copied()).collect()
}

#[test]
fn publisher_captions_in_the_spoken_language_win_in_attachment_order() {
    let (item, ..) = video();
    let found = track(&item, &bar(), None, read);
    assert_eq!(times(&found), [(4.0, 5.0), (10.0, 11.0)]);
    assert!(found.cues.iter().all(|c| c.text == "original.vtt"));
    for info in [None, Some(br#"{"language":"und"}"#.to_vec())] {
        let found = track(&item, &bar(), None, |a| {
            if a.file == "info.json" {
                info.clone()
            } else {
                read(a)
            }
        });
        assert_eq!(found.cues[0].text, "translation.vtt");
    }
    let mut record = serde_json::to_value(&item).unwrap();
    record["attachments"].as_array_mut().unwrap().pop();
    let item = serde_json::from_value(record).unwrap();
    let found = track(&item, &bar(), None, |a| {
        (a.file != "info.json").then(|| read(a)).flatten()
    });
    assert_eq!(found.cues[0].text, "original.vtt");
    let found = track(&item, &bar(), None, |a| {
        if a.file == "info.json" {
            Some(br#"{"automatic_captions":{"ja":[{}],"en-orig":[{}]}}"#.to_vec())
        } else {
            read(a)
        }
    });
    assert_eq!(found.cues[0].text, "translation.vtt");
}

#[test]
fn automatic_captions_show_without_spoken_publisher_captions_on_the_playing_clock() {
    let (item, ..) = video();
    // Neither captions in another language nor ones past the map's measured spans count.
    let found = track(&item, &bar(), None, |a| match a.file.as_str() {
        "original.vtt" | "second.vtt" => {
            Some(b"WEBVTT\n\n00:16.000 --> 00:17.000\nunplaced\n".to_vec())
        }
        _ => read(a),
    });
    assert_eq!(times(&found), [(4.0, 5.0), (10.0, 11.0)]);
    assert_eq!(found.cues[0].text, AUTOMATIC);
    assert_eq!(track(&item, &bar(), None, |_| None), Track::default());
}

#[test]
fn a_file_that_plays_shows_its_captions_on_its_own_seconds() {
    let (item, first, vod) = video();
    let found = |bar: &Bar, alone| times(&track(&item, bar, alone, read));
    assert_eq!(found(&Bar::online(Some(20.0)), None), [(4.0, 6.0)]);
    assert_eq!(found(&Bar::alone(vod, 15.0), Some(vod)), [(4.0, 6.0)]);
    let own = Bar::alone(first, 50.0);
    assert_eq!(found(&own, Some(first)), [(2.0, 3.0), (8.0, 9.0)]);
}

#[test]
fn the_bar_shows_only_what_its_pieces_hold() {
    let (item, first, _) = video();
    let mut gapped = Bar::alone(first, 50.0);
    gapped.pieces = vec![Piece {
        start: 10.5,
        end: 15.0,
        at: 8.5,
        version: first,
    }];
    let found = track(&item, &gapped, None, read);
    assert_eq!(times(&found), [(10.5, 11.0)]);
}

#[test]
fn cues_that_start_to_show_together_go_by_where_each_starts() {
    let (item, first, vod) = video();
    let mut record = serde_json::to_value(&item).unwrap();
    record["versions"][1]["map"][0]["estimated"] = true.into();
    let item: Item = serde_json::from_value(record).unwrap();
    let found = |bar: &Bar, alone| -> Vec<(f64, f64, String)> {
        let file =
            b"WEBVTT\n\n00:05.000 --> 00:07.000\nlong\n\n00:03.000 --> 00:06.000\nbefore\n\n\
            00:05.000 --> 00:06.000\nshort\n\n00:06.000 --> 00:07.000\n<i> </i>\n";
        let cues = track(&item, bar, alone, |a| match a.file.as_str() {
            "original.vtt" => Some(file.to_vec()),
            "info.json" => read(a),
            _ => None,
        })
        .cues;
        (cues.into_iter())
            .map(|cue| (cue.start, cue.end, cue.text))
            .collect()
    };
    let own = [
        (3.0, 6.0, "before".to_owned()),
        (5.0, 6.0, "short".to_owned()),
        (5.0, 7.0, "long".to_owned()),
    ];
    assert_eq!(found(&Bar::online(Some(20.0)), None), own);
    assert_eq!(found(&Bar::alone(vod, 15.0), Some(vod)), own);

    // Nothing measured where `before` starts, so it follows the two that start at the cut.
    let placed = |from: f64| {
        [
            (from, 11.0, "short".to_owned()),
            (from, 12.0, "long".to_owned()),
            (from, 11.0, "before".to_owned()),
        ]
    };
    assert_eq!(found(&bar(), None), placed(10.0));
    let mut gapped = Bar::alone(first, 50.0);
    gapped.pieces[0].start = 10.5;
    assert_eq!(found(&gapped, None), placed(10.5));
}

#[test]
fn a_cut_parts_the_rows_beside_it() {
    let (item, first, vod) = video();
    let found = track(&item, &bar(), None, cues(&[(3, 4), (4, 5), (5, 6), (6, 7)]));
    assert_eq!(
        parted(&found),
        [(3.0, false), (4.0, false), (10.0, true), (11.0, false)]
    );

    // A row across the cut shows on both sides, and only its second part goes on.
    let found = track(&item, &bar(), None, cues(&[(4, 6), (6, 7)]));
    assert_eq!(parted(&found), [(4.0, false), (10.0, true), (11.0, false)]);

    let mut gapped = bar();
    gapped.pieces = vec![
        Piece {
            start: 0.0,
            end: 3.0,
            at: 0.0,
            version: vod,
        },
        Piece {
            start: 4.0,
            end: 20.0,
            at: 2.0,
            version: first,
        },
    ];
    let found = track(&item, &gapped, None, cues(&[(2, 3), (4, 5)]));
    assert_eq!(parted(&found), [(2.0, false), (4.0, true)]);
}

#[test]
fn a_cut_in_the_playing_file_parts_its_own_captions() {
    let (item, _, vod) = video();
    for (bar, alone) in [
        (Bar::alone(vod, 15.0), Some(vod)),
        (Bar::online(Some(15.0)), None),
    ] {
        let found = |middle| {
            let rows = [(3, 4), (4, middle), (middle, 7), (7, 8)];
            track(&item, &bar, alone, cues(&rows)).parted
        };
        assert_eq!(found(5), [false, false, true, false]);
        // A cue over the cut shows whole, so neither neighbour joins it.
        assert_eq!(found(6), [false, true, true, false]);
    }
}

#[test]
fn rolling_automatic_captions_join_without_their_repeats() {
    let item = serde_json::from_value(json!({
        "format": 2, "id": Uuid::new_v4().to_string(), "title": "Test",
        "versions": [{"id": "2b1c8f0e-6a55-4a63-9d8e-0d6c5b9a7f10", "file": "imported.mkv",
                      "kind": "video", "origin": "import"}],
        "representative": "2b1c8f0e-6a55-4a63-9d8e-0d6c5b9a7f10",
        "attachments": [{"file": AUTOMATIC, "kind": {"automatic_captions": "ja"}}]
    }))
    .unwrap();
    let rolling = |_: &Attachment| {
        Some(
            "WEBVTT\n\n00:00.000 --> 00:03.000\n今日は\n\n00:01.500 --> 00:05.000\n今日は\n\
             とても寒い\n\n00:03.000 --> 00:05.000\nとても寒い\n日です\n"
                .as_bytes()
                .to_vec(),
        )
    };
    let found = track(&item, &bar(), None, rolling);
    let sentences = crate::translation::sentences::sentences(&found);
    assert_eq!(sentences.len(), 1);
    assert_eq!(sentences[0].text, "今日は とても寒い 日です");
    assert_eq!((sentences[0].start, sentences[0].end), (0.0, 5.0));
}
