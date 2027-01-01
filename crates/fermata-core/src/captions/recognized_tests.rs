use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::captions::original::published;
use crate::captions::tests::cue;
use crate::index::Workspace;
use crate::music::tracks::Piece;

fn version() -> VersionId {
    Uuid::new_v4().to_string().parse().unwrap()
}

fn piece(start: f64, end: f64, version: VersionId, at: f64) -> Piece {
    Piece {
        start,
        end,
        version,
        at,
    }
}

fn bar(pieces: Vec<Piece>) -> Bar {
    Bar {
        clock_end: pieces.last().map_or(0.0, |piece| piece.end),
        pieces,
        ..Bar::clock(On::Item)
    }
}

/// An item with one version, its `info.json` and the caption files `kinds`, each named by its
/// place.
fn item(kinds: &[serde_json::Value]) -> (Item, VersionId) {
    let id = Uuid::new_v4().to_string();
    let mut attachments = vec![json!({"file": "info.json", "kind": "info"})];
    attachments.extend(
        (kinds.iter().enumerate())
            .map(|(place, kind)| json!({"file": format!("{place}.vtt"), "kind": kind})),
    );
    let item = serde_json::from_value(json!({
        "format": 2, "id": Uuid::new_v4().to_string(), "title": "Import",
        "versions": [
            {"id": id, "file": format!("{id}.mkv"), "kind": "video", "origin": "import"}
        ],
        "representative": id,
        "attachments": attachments,
    }))
    .unwrap();
    (item, id.parse().unwrap())
}

/// Reads an `info.json` in `language`, and a cue in the caption files at `full`.
fn read<'a>(language: &'a str, full: &'a [usize]) -> impl Fn(&Attachment) -> Option<Vec<u8>> + 'a {
    move |a| {
        if a.file == "info.json" {
            return Some(format!(r#"{{"language":"{language}"}}"#).into_bytes());
        }
        let place: usize = a.file.strip_suffix(".vtt")?.parse().unwrap();
        let cue = if full.contains(&place) {
            format!("00:04.000 --> 00:06.000\n{place}\n")
        } else {
            String::new()
        };
        Some(format!("WEBVTT\n\n{cue}").into_bytes())
    }
}

fn texts(track: &Track) -> Vec<&str> {
    track.cues.iter().map(|cue| cue.text.as_str()).collect()
}

fn times(track: &Track) -> Vec<(f64, f64)> {
    track.cues.iter().map(|cue| (cue.start, cue.end)).collect()
}

#[test]
fn published_captions_win_and_an_empty_track_does_not() {
    let (item, id) = item(&[
        json!({"subtitles": "ja"}),
        json!({"automatic_captions": "ja"}),
    ]);
    let bar = Bar::alone(id, 100.0);
    let shown = |full: &[usize]| {
        let found = published(&item, &bar, None, read("ja", full))?;
        Some(texts(&found).join(" "))
    };
    assert_eq!(shown(&[0, 1]), Some("0".into()));
    assert_eq!(shown(&[1]), Some("1".into()));
    assert_eq!(shown(&[]), None);
}

#[test]
fn cues_show_where_the_bar_plays_their_version() {
    let [first, second] = [version(), version()];
    let rows = [
        (
            first,
            vec![
                cue(8.0, 11.0, "a"),
                cue(11.0, 13.0, "b"),
                cue(19.0, 22.0, "c"),
                cue(30.0, 31.0, "d"),
            ],
        ),
        (second, vec![cue(4.0, 7.0, "e"), cue(6.0, 8.0, "f")]),
    ];
    // The first version plays from its second 10, and the second one after a gap.
    let bar = bar(vec![
        piece(0.0, 10.0, first, 10.0),
        piece(15.0, 40.0, second, 5.0),
    ]);
    let found = cues_on(&bar, &rows);
    assert_eq!(texts(&found), ["a", "b", "c", "e", "f"]);
    assert_eq!(
        times(&found),
        [
            (0.0, 1.0),
            (1.0, 3.0),
            (9.0, 10.0),
            (15.0, 16.0),
            (16.0, 18.0)
        ]
    );
    assert_eq!(found.parted, [false, false, false, true, false]);
    // A version that plays silent, or none at all, has no rows.
    assert_eq!(cues_on(&bar, &[]), Track::default());
}

#[test]
fn a_cue_stays_until_a_next_one_that_starts_within_a_second_of_its_end() {
    let id = version();
    let shown =
        |length, cues: &[Cue]| times(&cues_on(&Bar::alone(id, length), &[(id, cues.to_vec())]));
    let first = cue(1.0, 4.0, "a");
    // The next one starts before the end, at it, and up to a second after it.
    for next in [2.0, 4.0, 4.5, 5.0] {
        assert_eq!(
            shown(100.0, &[first.clone(), cue(next, 8.0, "b")]),
            [(1.0, next), (next, 8.0)]
        );
    }
    assert_eq!(
        shown(100.0, &[first.clone(), cue(5.01, 8.0, "b")]),
        [(1.0, 4.0), (5.01, 8.0)]
    );
    // The piece ends first, before the next one and before the cue's own end.
    assert_eq!(
        shown(4.5, &[first.clone(), cue(5.0, 8.0, "b")]),
        [(1.0, 4.5)]
    );
    assert_eq!(shown(3.0, &[first]), [(1.0, 3.0)]);
}

#[test]
fn a_cue_stays_until_the_first_one_of_the_next_chunk_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = Workspace::open(dir.path().join("w.db")).unwrap();
    let id = version();
    let chunks = [
        [cue(1.0, 4.0, "a"), cue(23.0, 27.0, "b")],
        [cue(26.0, 29.0, "c"), cue(48.0, 51.0, "d")],
        [cue(52.0, 55.0, "e"), cue(74.0, 77.0, "f")],
        [cue(78.5, 81.0, "g"), cue(90.0, 93.0, "h")],
    ];
    for (chunk, cues) in (0..).zip(&chunks) {
        workspace.save_recognized(id, chunk, cues).unwrap();
    }
    let rows = workspace.recognized(&[id]).unwrap();
    assert_eq!(
        times(&cues_on(&Bar::alone(id, 100.0), &rows)),
        [
            (1.0, 4.0),
            (23.0, 26.0),
            (26.0, 29.0),
            (48.0, 52.0),
            (52.0, 55.0),
            (74.0, 77.0),
            (78.5, 81.0),
            (90.0, 93.0)
        ]
    );
}

#[test]
fn a_version_alone_shows_its_rows_and_the_online_video_none() {
    let id = version();
    let shown = |bar: &Bar| times(&cues_on(bar, &[(id, vec![cue(1.0, 2.0, "recognized")])]));
    assert_eq!(shown(&Bar::alone(id, 100.0)), [(1.0, 2.0)]);
    assert!(shown(&Bar::online(Some(100.0))).is_empty());
    assert!(shown(&Bar::clock(On::Item)).is_empty());
}

#[test]
fn an_item_is_recognizable_with_japanese_sound_and_no_published_cue() {
    let (item, id) = item(&[
        json!({"subtitles": "en"}),
        json!({"automatic_captions": "ja"}),
    ]);
    let bar = Bar::alone(id, 100.0);
    let sound = Lengths::from([(id, 100.0)]);
    let found = |recording, bar: &Bar, alone, lengths: &Lengths, language, full: &[usize]| {
        let track = published(&item, bar, alone, read(language, full));
        let read = read(language, full);
        recognizable(&item, recording, bar, lengths, track.as_ref(), read)
    };
    // Publisher captions in another language do not count.
    assert!(found(false, &bar, None, &sound, "ja", &[0]));
    assert!(found(false, &bar, Some(id), &sound, "ja", &[0]));
    assert!(found(false, &bar, None, &sound, "und", &[]));

    assert!(!found(true, &bar, None, &sound, "ja", &[0]));
    assert!(!found(false, &bar, None, &Lengths::new(), "ja", &[0]));
    assert!(!found(false, &bar, None, &sound, "ko", &[0]));
    assert!(!found(false, &bar, None, &sound, "ja", &[1]));
    // A version alone whose file tells no length.
    let unknown = Bar::alone(id, f64::INFINITY);
    let other = Lengths::from([(version(), 100.0)]);
    for alone in [None, Some(id)] {
        assert!(!found(false, &unknown, alone, &other, "ja", &[0]));
    }
    let online = Bar::online(Some(100.0));
    assert!(!found(false, &online, None, &sound, "ja", &[0]));
}

#[test]
fn work_goes_from_the_playhead_to_the_end_and_then_from_the_start() {
    let id = version();
    let bar = Bar::alone(id, 130.0);
    let lengths = Lengths::from([(id, 130.0)]);
    let order = |playhead, done: &[u32]| -> Vec<u32> {
        let done = Done::from([(id, done.iter().copied().collect())]);
        (order(&bar, &lengths, &done, playhead).iter())
            .map(|missing| missing.chunk)
            .collect()
    };
    assert_eq!(order(0.0, &[]), [0, 1, 2, 3, 4]);
    assert_eq!(order(60.0, &[]), [2, 3, 4, 0, 1]);
    assert_eq!(order(60.0, &[2, 0]), [3, 4, 1]);
    assert_eq!(order(129.9, &[]), [4, 0, 1, 2, 3]);
    assert_eq!(order(500.0, &[]), [0, 1, 2, 3, 4]);
    assert!(order(60.0, &[0, 1, 2, 3, 4]).is_empty());
}

#[test]
fn work_follows_the_pieces_of_the_bar() {
    let [first, second, silent] = [version(), version(), version()];
    let bar = bar(vec![
        piece(0.0, 49.0, first, 30.0),
        piece(49.0, 60.0, silent, 0.0),
        piece(100.0, 140.0, second, 0.0),
        // The first version again, from a chunk that played before.
        piece(140.0, 150.0, first, 60.0),
    ]);
    let lengths = Lengths::from([(first, 79.0), (second, 40.0)]);
    let order = |playhead| -> Vec<_> {
        (order(&bar, &lengths, &Done::new(), playhead).iter())
            .map(|missing| (missing.version, missing.chunk))
            .collect()
    };
    let all = [(first, 1), (first, 2), (second, 0), (second, 1)];
    assert_eq!(order(0.0), all);
    // In a gap, and where a silent version plays.
    for playhead in [55.0, 80.0] {
        assert_eq!(
            order(playhead),
            [(second, 0), (second, 1), (first, 2), (first, 1)]
        );
    }
}

#[test]
fn a_missing_chunk_tells_how_far_ahead_it_plays() {
    let [first, second] = [version(), version()];
    let bar = bar(vec![
        piece(0.0, 69.0, first, 10.0),
        piece(100.0, 120.0, second, 0.0),
    ]);
    let lengths = Lengths::from([(first, 79.0), (second, 20.0)]);
    let ahead = |playhead| -> Vec<(u32, f64)> {
        (order(&bar, &lengths, &Done::new(), playhead).iter())
            .map(|missing| (missing.chunk, missing.ahead))
            .collect()
    };
    let past = f64::INFINITY;
    assert_eq!(ahead(0.0), [(0, 0.0), (1, 16.0), (2, 42.0), (0, 100.0)]);
    assert_eq!(ahead(20.0), [(1, 0.0), (2, 22.0), (0, 80.0), (0, past)]);
    assert_eq!(ahead(500.0), [(0, past), (1, past), (2, past), (0, past)]);
}

#[test]
fn a_piece_takes_the_chunks_whose_cuts_can_reach_into_it() {
    let id = version();
    let lengths = Lengths::from([(id, 200.0)]);
    let chunks = |at: f64, length: f64| -> Vec<u32> {
        let bar = bar(vec![piece(0.0, length, id, at)]);
        (order(&bar, &lengths, &Done::new(), 0.0).iter())
            .map(|missing| missing.chunk)
            .collect()
    };
    assert_eq!(chunks(30.0, 15.0), [1]);
    assert_eq!(chunks(30.0, 21.0), [1, 2]);
    // The chunk before comes last, since the grid has the playhead in the next one.
    assert_eq!(chunks(27.0, 15.0), [1, 0]);
}

#[test]
fn the_percent_is_0_only_for_nothing_and_100_only_for_all() {
    let [id, silent] = [version(), version()];
    let length = 300.0 * 26.0;
    let bar = bar(vec![
        piece(0.0, length, id, 0.0),
        piece(length, 2.0 * length, silent, 0.0),
    ]);
    let lengths = Lengths::from([(id, length)]);
    let percent = |made: u32| {
        // Rows of a version that no longer plays count for nothing.
        let done = Done::from([(id, (0..made).collect()), (version(), (0..9).collect())]);
        percent(&bar, &lengths, &done)
    };
    assert_eq!([0, 1, 150, 299, 300].map(percent), [0, 1, 50, 99, 100]);
}
