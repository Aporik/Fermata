use serde_json::json;
use uuid::Uuid;

use super::captions::Cue;
use super::*;
use crate::archive::{ItemId, VersionId};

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

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[test]
fn an_edit_hides_what_it_covers_on_a_shared_clock_or_the_items() {
    let (item, later) = redownloaded();
    // Kept on the later copy's own seconds by a run that ended before a map placed it.
    let generated = [
        Segment::new(TranscriptSpan::new(10.0, 12.0, Some(later)), "copy"),
        Segment::new(TranscriptSpan::new(30.0, 31.0, None), "clock"),
    ];
    let on_item = EditSegment::new(TranscriptSpan::new(15.0, 17.0, None), "fixed");
    let lines = shown(&item, &generated, std::slice::from_ref(&on_item));
    assert_eq!(texts(&lines), ["fixed", "clock"]);
    assert_eq!(lines[0].kind, LineKind::Edited(on_item.id()));

    // The middle, 16 on the item's clock, is where the edit ends.
    let short = EditSegment::new(TranscriptSpan::new(15.0, 16.0, None), "short");
    assert_eq!(
        texts(&shown(&item, &generated, &[short])),
        ["copy", "short", "clock"]
    );

    let hide = EditSegment::new(TranscriptSpan::new(10.5, 11.5, Some(later)), " ");
    let lines = shown(&item, &generated, std::slice::from_ref(&hide));
    assert_eq!(texts(&lines), ["clock"]);
    assert_eq!(shown(&item, &generated, &[]).len(), 2);

    let placed = Line::new(LineKind::Generated, generated[0].span(), "");
    assert_eq!(placed.placed(&item, On::Item), Some((15.0, 17.0)));
}

#[test]
fn a_middle_on_a_millisecond_boundary_is_compared_exactly() {
    let (item, later) = redownloaded();
    for version in [None, Some(later)] {
        let generated = [Segment::new(TranscriptSpan::new(0.1, 0.7, version), "g")];
        let at = |start, end| {
            [EditSegment::new(
                TranscriptSpan::new(start, end, version),
                "",
            )]
        };
        assert!(shown(&item, &generated, &at(0.4, 0.5)).is_empty());
        assert_eq!(shown(&item, &generated, &at(0.2, 0.4)).len(), 1);
    }
    // The later copy's 0.4 is the item's 5.4.
    let generated = [Segment::new(
        TranscriptSpan::new(0.1, 0.7, Some(later)),
        "g",
    )];
    let edit = |start, end| [EditSegment::new(TranscriptSpan::new(start, end, None), "")];
    assert!(shown(&item, &generated, &edit(5.4, 5.5)).is_empty());
    assert_eq!(shown(&item, &generated, &edit(5.2, 5.4)).len(), 1);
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
    let lines = captions::rows(&item, [cue(3.0, 4.0, "b"), cue(1.0, 2.0, "a")]);
    assert_eq!(texts(&lines), ["a", "b"]);
    assert_eq!(lines[0].placed(&item, On::Item), Some((1.0, 2.0)));

    // Without saved media, only the online video plays them.
    let online = crate::archive::Item::new("Online", None);
    assert_eq!(caption_clock(&online), Timebase::RemoteVod);
    let lines = captions::rows(&online, [cue(1.0, 2.0, "a")]);
    assert_eq!(lines[0].placed(&online, On::Remote), Some((1.0, 2.0)));

    let (item, _) = redownloaded();
    assert_eq!(caption_clock(&item), Timebase::RemoteVod);
    let lines = captions::rows(&item, [cue(20.0, 21.0, "c")]);
    assert_eq!(lines[0].placed(&item, On::Item), Some((25.0, 26.0)));
}
