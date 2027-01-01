use serde_json::json;
use uuid::Uuid;

use super::*;
use crate::archive::{ItemId, VersionId};
use crate::music::{On, place};

fn new_id<T: std::str::FromStr<Err: std::fmt::Debug>>() -> T {
    Uuid::new_v4().to_string().parse().unwrap()
}

/// An upload saved once and then again, the second copy starting 5 seconds in.
fn redownloaded() -> (Item, VersionId) {
    let first = new_id::<String>();
    let later = new_id::<String>();
    let item = serde_json::from_value(json!({
        "format": 2,
        "id": new_id::<ItemId>(),
        "title": "Upload",
        "versions": [
            {
                "id": first, "file": format!("{first}.mkv"), "kind": "video", "origin": "download",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": 600.0 }],
            },
            {
                "id": later, "file": format!("{later}.mkv"), "kind": "video", "origin": "download",
                "map": [{ "at": 0.0, "broadcast": 5.0, "length": 100.0 }],
            },
        ],
        "representative": first,
    }))
    .unwrap();
    (item, later.parse().unwrap())
}

pub(crate) fn cue(start: f64, end: f64, text: &str) -> Cue {
    Cue {
        start,
        end,
        text: text.to_owned(),
    }
}

/// Seconds on `on` where the line starts and ends.
pub(crate) fn placed(line: &Line, item: &Item, on: On) -> Option<(f64, f64)> {
    Some((
        place(item, line.start, on, false)?,
        place(item, line.end, on, true)?,
    ))
}

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[test]
fn captions_count_the_items_clock_where_nothing_was_downloaded() {
    let imported = new_id::<String>();
    let item: Item = serde_json::from_value(json!({
        "format": 1,
        "id": new_id::<ItemId>(),
        "title": "Imported",
        "versions": [{ "id": imported, "file": format!("{imported}.mkv"), "kind": "video", "origin": "import" }],
        "representative": imported,
    }))
    .unwrap();
    assert_eq!(caption_clock(&item), Timebase::Item);
    let lines = file::rows(&item, [cue(3.0, 4.0, "b"), cue(1.0, 2.0, "a")]);
    assert_eq!(texts(&lines), ["a", "b"]);
    assert_eq!(placed(&lines[0], &item, On::Item), Some((1.0, 2.0)));

    // Without saved media, only the online video plays them.
    let online = crate::archive::Item::new("Online", None);
    assert_eq!(caption_clock(&online), Timebase::RemoteVod);
    let lines = file::rows(&online, [cue(1.0, 2.0, "a")]);
    assert_eq!(placed(&lines[0], &online, On::Remote), Some((1.0, 2.0)));

    let (item, _) = redownloaded();
    assert_eq!(caption_clock(&item), Timebase::RemoteVod);
    let lines = file::rows(&item, [cue(20.0, 21.0, "c")]);
    assert_eq!(placed(&lines[0], &item, On::Item), Some((25.0, 26.0)));
}

#[test]
fn publisher_captions_come_before_automatic_ones() {
    let item: Item = serde_json::from_value(json!({
        "format": 1,
        "id": new_id::<ItemId>(),
        "title": "Online",
        "attachments": [
            { "file": "automatic.vtt", "kind": { "automatic_captions": "ja" } },
            { "file": "notes.txt", "kind": { "subtitles": null } },
            { "file": "empty.vtt", "kind": { "subtitles": "ja" } },
            { "file": "first.vtt", "kind": { "subtitles": "en" } },
            { "file": "second.vtt", "kind": { "subtitles": "ja" } },
        ],
    }))
    .unwrap();
    let found = |empty: &[&str]| {
        let has_rows = |file: &str| !empty.contains(&file);
        preferred(&item, has_rows).map(|a| a.file.as_str())
    };
    assert_eq!(found(&["empty.vtt"]), Some("first.vtt"));
    let none = ["empty.vtt", "first.vtt", "second.vtt"];
    assert_eq!(found(&none), Some("automatic.vtt"));
    assert_eq!(found(&[&none[..], &["automatic.vtt"]].concat()), None);
}
