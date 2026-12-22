use jiff::Timestamp;
use serde_json::json;
use uuid::Uuid;

use super::view::*;
use crate::archive::{
    EditSegment, GeneratedTranscript, Item, ItemId, Segment, SpeechModel, Transcript,
    TranscriptSource, TranscriptSpan, VersionId,
};
use crate::music::On;
use crate::music::tracks::Bar;
use crate::transcripts::captions;
use crate::transcripts::tests::cue;

#[path = "original_tests.rs"]
mod original;

const SUBTITLES: &str = "subtitles.ja.srv3";
const AUTOMATIC: &str = "automatic_captions.ja.vtt";

/// An upload with publisher and automatic captions, whose version places its first 100 seconds
/// 5 seconds into the item's clock.
fn upload() -> (Item, VersionId) {
    let version = Uuid::new_v4().to_string();
    let item = serde_json::from_value(json!({
        "format": 2,
        "id": Uuid::new_v4().to_string(),
        "title": "Upload",
        "versions": [{
            "id": version, "file": format!("{version}.mkv"), "kind": "video", "origin": "import",
            "map": [{ "at": 0.0, "broadcast": 5.0, "length": 100.0 }],
        }],
        "representative": version,
        "attachments": [
            { "file": "info.json", "kind": "info" },
            { "file": AUTOMATIC, "kind": { "automatic_captions": "ja" } },
            { "file": SUBTITLES, "kind": { "subtitles": "ja" } },
            { "file": "subtitles.txt", "kind": { "subtitles": null } },
        ],
    }))
    .unwrap();
    (item, version.parse().unwrap())
}

fn run(item: &Item, version: VersionId, segments: &[(f64, f64, &str)]) -> Transcript {
    let mut generated = GeneratedTranscript::new(
        item.id(),
        SpeechModel {
            name: "Haas".into(),
            version: 1,
        },
        version,
        Timestamp::UNIX_EPOCH,
        Timestamp::UNIX_EPOCH,
    );
    generated.segments = (segments.iter())
        .map(|(start, end, text)| Segment::new(TranscriptSpan::new(*start, *end, None), *text))
        .collect();
    Transcript {
        generated: Some(generated),
        edits: None,
    }
}

fn bar() -> Bar {
    Bar::clock(On::Item)
}

fn keys(sources: &[TranscriptOption]) -> Vec<&str> {
    sources.iter().map(|source| source.key.as_str()).collect()
}

fn shown_view(item: &Item, transcript: &Transcript) -> TranscriptView {
    let sources = sources(item, transcript, On::Item);
    let shown = shown(&sources, transcript, None).cloned();
    view(item, transcript, sources, shown, Vec::new(), &bar())
}

fn texts(view: &TranscriptView) -> Vec<(TranscriptRowKind, &str)> {
    (view.rows.iter())
        .map(|row| (row.kind, row.text.as_str()))
        .collect()
}

/// Saves `draft` as the archive would, a revision later.
fn saved(mut transcript: Transcript, edit: TranscriptEdit, item: &Item) -> Transcript {
    let sources = sources(item, &transcript, On::Item);
    let draft = apply(item, &transcript, &sources, edit, &bar()).unwrap();
    let json = serde_json::to_value(&draft).unwrap();
    let mut json = json.as_object().unwrap().clone();
    json.insert("revision".into(), json!(draft.revision() + 1));
    transcript.edits = Some(serde_json::from_value(json.into()).unwrap());
    transcript
}

#[test]
fn sources_fall_back_from_the_choice_to_the_transcript_then_publisher_then_automatic() {
    let (item, version) = upload();
    let none = Transcript::default();
    // A text file holds no captions Fermata reads.
    assert_eq!(
        keys(&sources(&item, &none, On::Item)),
        [SUBTITLES, AUTOMATIC]
    );
    let found = sources(&item, &none, On::Item);
    assert_eq!(shown(&found, &none, None).unwrap().key, SUBTITLES);
    assert_eq!(found[1].kind, TranscriptSourceKind::Automatic);
    assert_eq!(found[1].language.as_deref(), Some("ja"));

    let mut transcript = run(&item, version, &[(1.0, 2.0, "a")]);
    let found = sources(&item, &transcript, On::Item);
    assert_eq!(keys(&found), [GENERATED, SUBTITLES, AUTOMATIC]);
    assert_eq!(shown(&found, &transcript, None).unwrap().key, GENERATED);
    transcript = saved(
        transcript,
        TranscriptEdit::Choose {
            source: AUTOMATIC.into(),
        },
        &item,
    );
    assert_eq!(
        transcript.edits.as_ref().unwrap().source,
        Some(TranscriptSource::Caption(AUTOMATIC.into()))
    );
    let found = sources(&item, &transcript, On::Item);
    assert_eq!(shown(&found, &transcript, None).unwrap().key, AUTOMATIC);
    assert_eq!(
        shown(&found, &transcript, Some(SUBTITLES)).unwrap().key,
        SUBTITLES
    );
    assert_eq!(
        shown(&found, &transcript, Some("x.vtt")).unwrap().key,
        AUTOMATIC
    );

    // Online Watch shows captions only, and writes nothing.
    let online = sources(&item, &transcript, On::Remote);
    assert_eq!(keys(&online), [SUBTITLES, AUTOMATIC]);
    let edit = TranscriptEdit::Choose {
        source: SUBTITLES.into(),
    };
    let remote = Bar::online(None);
    assert_eq!(
        apply(&item, &transcript, &online, edit, &remote),
        Err(TranscriptEditError::Online)
    );
    let edit = TranscriptEdit::Choose {
        source: "subtitles.txt".into(),
    };
    assert_eq!(
        apply(&item, &transcript, &found, edit, &bar()),
        Err(TranscriptEditError::UnknownSource)
    );
}

#[test]
fn edits_replace_hide_restore_and_add_rows_of_the_transcript_only() {
    let (item, version) = upload();
    let mut transcript = run(
        &item,
        version,
        &[(1.0, 3.0, "a"), (4.0, 6.0, "b"), (30.0, 32.0, "c")],
    );
    let generated = transcript.generated.as_mut().unwrap();
    generated.skipped = vec![TranscriptSpan::new(10.0, 20.0, None)];
    // Kept on the version's own seconds past its map, which leaves the time unplaced.
    generated.segments.push(Segment::new(
        TranscriptSpan::new(200.0, 201.0, Some(version)),
        "unplaced",
    ));
    let view = shown_view(&item, &transcript);
    assert_eq!(
        texts(&view),
        [
            (TranscriptRowKind::Generated, "a"),
            (TranscriptRowKind::Generated, "b"),
            (TranscriptRowKind::Skipped, ""),
            (TranscriptRowKind::Generated, "c"),
            (TranscriptRowKind::Generated, "unplaced"),
        ]
    );
    assert_eq!(view.rows[0].start.at, Some(1.0));
    assert_eq!(
        view.rows[4].start,
        TranscriptTime {
            seconds: 200.0,
            at: None
        }
    );

    let target = |view: &TranscriptView, index: usize| view.rows[index].target.clone().unwrap();
    let text = |target, text: &str| TranscriptEdit::Text {
        target,
        text: text.into(),
    };
    // The same text changes nothing.
    let sources = sources(&item, &transcript, On::Item);
    let same = apply(
        &item,
        &transcript,
        &sources,
        text(target(&view, 0), " a "),
        &bar(),
    );
    assert!(same.unwrap().segments.is_empty());

    let transcript = saved(transcript, text(target(&view, 0), "A"), &item);
    // The row the edit saw is the person's now, so a second edit made on it reloads.
    let sources = super::view::sources(&item, &transcript, On::Item);
    assert_eq!(
        apply(
            &item,
            &transcript,
            &sources,
            text(target(&view, 0), ""),
            &bar()
        ),
        Err(TranscriptEditError::Changed)
    );
    let transcript = saved(transcript, text(target(&view, 1), ""), &item);
    let view = shown_view(&item, &transcript);
    assert_eq!(view.revision, 2);
    assert_eq!(
        texts(&view)[..3],
        [
            (TranscriptRowKind::Edited, "A"),
            (TranscriptRowKind::Hidden, "b"),
            (TranscriptRowKind::Skipped, "")
        ]
    );
    // A rerun's rows are gone, so an edit made on them reloads.
    let gone = TranscriptEdit::Text {
        target: TranscriptTarget::Generated {
            start: 4.5,
            end: 6.0,
            version: None,
        },
        text: "x".into(),
    };
    let sources = super::view::sources(&item, &transcript, On::Item);
    assert_eq!(
        apply(&item, &transcript, &sources, gone, &bar()),
        Err(TranscriptEditError::Changed)
    );

    // Restoring brings the generated row back.
    let hidden = view.rows[1].edit.unwrap();
    let transcript = saved(transcript, TranscriptEdit::Restore { id: hidden }, &item);
    let view = shown_view(&item, &transcript);
    assert_eq!(texts(&view)[1], (TranscriptRowKind::Generated, "b"));

    // A row at the playhead ends at the next row, at most 10 seconds later.
    let add = |at: f64| TranscriptEdit::Add {
        at,
        text: " new ".into(),
    };
    let transcript = saved(transcript, add(21.0), &item);
    let view = shown_view(&item, &transcript);
    let new = view
        .rows
        .iter()
        .find(|row| row.kind == TranscriptRowKind::Added)
        .unwrap();
    assert_eq!(
        (new.start.at, new.end.at, new.text.as_str()),
        (Some(21.0), Some(30.0), "new")
    );
    let transcript = saved(transcript, add(40.0), &item);
    let view = shown_view(&item, &transcript);
    let last = view
        .rows
        .iter()
        .rfind(|row| row.kind == TranscriptRowKind::Added)
        .unwrap();
    assert_eq!((last.start.at, last.end.at), (Some(40.0), Some(50.0)));
    let sources = super::view::sources(&item, &transcript, On::Item);
    let empty = TranscriptEdit::Add {
        at: 60.0,
        text: " ".into(),
    };
    assert_eq!(
        apply(&item, &transcript, &sources, empty, &bar()),
        Err(TranscriptEditError::Empty)
    );

    // Clearing an added row removes it, since it hides nothing.
    let added = last.target.clone().unwrap();
    let transcript = saved(transcript, text(added, ""), &item);
    let view = shown_view(&item, &transcript);
    assert_eq!(
        view.rows
            .iter()
            .filter(|row| row.kind == TranscriptRowKind::Added)
            .count(),
        1
    );
    // Clearing an edited row hides what it replaced.
    let transcript = saved(transcript, text(target(&view, 0), ""), &item);
    let view = shown_view(&item, &transcript);
    assert_eq!(texts(&view)[0], (TranscriptRowKind::Hidden, "a"));
}

#[test]
fn an_added_row_stays_within_the_clock_that_plays_its_start() {
    let (item, version) = upload();
    let transcript = run(&item, version, &[(1.0, 3.0, "a")]);
    let alone = Bar::alone(version, 104.0);
    let sources = sources(&item, &transcript, On::Item);
    let add = |at: f64| TranscriptEdit::Add {
        at,
        text: "x".into(),
    };
    let draft = apply(&item, &transcript, &sources, add(100.0), &alone).unwrap();
    let span = draft.segments[0].span();
    assert_eq!(
        (span.start(), span.end(), span.version()),
        (100.0, 104.0, None)
    );
    assert_eq!(
        apply(&item, &transcript, &sources, add(104.0), &alone),
        Err(TranscriptEditError::NoRoom)
    );
}

#[test]
fn captions_show_as_served_and_place_on_the_bar() {
    let (item, version) = upload();
    let transcript = run(&item, version, &[(1.0, 3.0, "a")]);
    let sources = sources(&item, &transcript, On::Item);
    let shown = shown(&sources, &transcript, Some(SUBTITLES)).cloned();
    let attachment = attachment(&item, shown.as_ref().unwrap()).unwrap();
    assert_eq!(attachment.file, SUBTITLES);
    let lines = captions::rows(&item, [cue(2.0, 3.0, "b"), cue(1.0, 2.0, "a")]);
    let view = view(&item, &transcript, sources, shown, lines, &bar());
    assert_eq!(
        texts(&view),
        [
            (TranscriptRowKind::Caption, "a"),
            (TranscriptRowKind::Caption, "b")
        ]
    );
    assert!(
        view.rows
            .iter()
            .all(|row| row.target.is_none() && row.edit.is_none())
    );
    assert!(view.generated);
    assert_eq!(view.shown.as_deref(), Some(SUBTITLES));
}

#[test]
fn the_persons_rows_alone_make_a_transcript_source() {
    let (item, _) = upload();
    let mut transcript = Transcript::default();
    let mut edits = crate::archive::TranscriptEdits::new(item.id());
    edits.segments.push(EditSegment::new(
        TranscriptSpan::new(1.0, 2.0, None),
        "mine",
    ));
    transcript.edits = Some(edits);
    let view = shown_view(&item, &transcript);
    assert_eq!(view.shown.as_deref(), Some(GENERATED));
    assert!(!view.generated);
    assert_eq!(texts(&view), [(TranscriptRowKind::Added, "mine")]);
    let _: ItemId = item.id();
}
