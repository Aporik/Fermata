use super::{bar, run, upload};
use crate::archive::{
    Attachment, EditSegment, Item, Transcript, TranscriptEdits, TranscriptSource, TranscriptSpan,
    VersionId,
};
use crate::music::tracks::{Bar, Piece};
use crate::transcripts::original::{CaptionCue, resolve};
use serde_json::json;
use uuid::Uuid;

fn video() -> (Item, VersionId, VersionId) {
    let first = Uuid::new_v4().to_string();
    let vod = Uuid::new_v4().to_string();
    let item = serde_json::from_value(json!({
        "format": 2, "id": Uuid::new_v4().to_string(), "title": "Test",
        "versions": [
            {"id": first, "kind":"video", "origin":"import",
             "map":[{"at":0,"broadcast":2,"length":50}]},
            {"id": vod, "kind":"video","origin":"download",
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
            {"file":"auto.vtt","kind":{"automatic_captions":"en-US"}}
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

fn times(cues: &[CaptionCue]) -> Vec<(f64, f64)> {
    cues.iter().map(|c| (c.start, c.end)).collect()
}

#[test]
fn spoken_publisher_wins_in_attachment_order_regardless_of_reader() {
    let (item, first, _) = video();
    let mut transcript = run(&item, first, &[(1.0, 3.0, "generated")]);
    let mut edits = TranscriptEdits::new(item.id());
    edits.source = Some(TranscriptSource::Caption("translation.vtt".into()));
    transcript.edits = Some(edits);
    let cues = resolve(&item, &transcript, &bar(), None, read);
    assert_eq!(times(&cues), [(4.0, 5.0), (10.0, 11.0)]);
    assert!(cues.iter().all(|c| c.text == "original.vtt"));
    for info in [None, Some(br#"{"language":"und"}"#.to_vec())] {
        let cues = resolve(&item, &transcript, &bar(), None, |a| {
            if a.file == "info.json" {
                info.clone()
            } else {
                read(a)
            }
        });
        assert_eq!(cues[0].text, "translation.vtt");
    }
    let mut record = serde_json::to_value(&item).unwrap();
    record["attachments"].as_array_mut().unwrap().pop();
    let item = serde_json::from_value(record).unwrap();
    let cues = resolve(&item, &transcript, &bar(), None, |a| {
        (a.file != "info.json").then(|| read(a)).flatten()
    });
    assert_eq!(cues[0].text, "original.vtt");
    let cues = resolve(&item, &transcript, &bar(), None, |a| {
        if a.file == "info.json" {
            Some(br#"{"automatic_captions":{"ja":[{}],"en-orig":[{}]}}"#.to_vec())
        } else {
            read(a)
        }
    });
    assert_eq!(cues[0].text, "translation.vtt");
}

#[test]
fn automatic_until_transcribed_then_only_visible_edits_even_when_all_hidden() {
    let (item, first) = upload();
    let cc = |t: &Transcript| {
        resolve(&item, t, &bar(), None, |a| {
            if a.file == super::AUTOMATIC {
                read(a)
            } else {
                None
            }
        })
    };
    assert_eq!(cc(&Transcript::default())[0].text, super::AUTOMATIC);
    let mut t = run(&item, first, &[(1.0, 3.0, "before"), (5.0, 6.0, "hidden")]);
    let mut edits = TranscriptEdits::new(item.id());
    for (start, end, text) in [(1.0, 3.0, "fixed"), (5.0, 6.0, ""), (9.0, 10.0, "added")] {
        edits.segments.push(EditSegment::new(
            TranscriptSpan::new(start, end, None),
            text,
        ));
    }
    t.edits = Some(edits);
    let cues = cc(&t);
    assert_eq!(times(&cues), [(1.0, 3.0), (9.0, 10.0)]);
    assert_eq!((&*cues[0].text, &*cues[1].text), ("fixed", "added"));
    for edit in &mut t.edits.as_mut().unwrap().segments {
        edit.text.clear();
    }
    assert!(cc(&t).is_empty());
}

#[test]
fn embed_uses_direct_captions_and_only_measured_generated_ranges() {
    let (item, first, _) = video();
    let t = run(
        &item,
        first,
        &[
            (6.0, 8.0, "cut"),
            (11.0, 12.0, "measured"),
            (16.0, 17.0, "estimate"),
        ],
    );
    let online = Bar::online(Some(20.0));
    assert_eq!(
        times(&resolve(&item, &t, &online, None, read)),
        [(4.0, 6.0)]
    );
    assert_eq!(
        times(&resolve(&item, &t, &online, None, |_| None)),
        [(6.0, 7.0)]
    );
    let (item, first) = upload();
    let t = run(&item, first, &[(11.0, 12.0, "unmapped")]);
    assert!(resolve(&item, &t, &online, None, |_| None).is_empty());
}

#[test]
fn the_download_that_defines_the_clock_needs_no_conversion_online() {
    let id = Uuid::new_v4().to_string();
    let item = serde_json::from_value(json!({
        "format": 2, "id": Uuid::new_v4().to_string(), "title": "Test",
        "versions": [{"id":id, "kind":"video", "origin":"download"}],
        "representative": id,
    }))
    .unwrap();
    let t = run(&item, id.parse().unwrap(), &[(1.0, 2.0, "same clock")]);
    let cues = resolve(&item, &t, &Bar::online(Some(10.0)), None, |_| None);
    assert_eq!(times(&cues), [(1.0, 2.0)]);
}

#[test]
fn a_version_alone_uses_its_own_seconds_and_the_bar_skips_gaps() {
    let (item, first, vod) = video();
    let t = run(
        &item,
        first,
        &[(7.0, 9.0, "in gap"), (12.0, 13.0, "on bar")],
    );
    let own = Bar::alone(first, 50.0);
    assert_eq!(
        times(&resolve(&item, &t, &own, Some(first), read)),
        [(2.0, 3.0), (8.0, 9.0)]
    );
    assert_eq!(
        times(&resolve(&item, &t, &own, Some(first), |_| None)),
        [(5.0, 7.0), (10.0, 11.0)]
    );
    assert_eq!(
        times(&resolve(&item, &t, &Bar::alone(vod, 15.0), Some(vod), read)),
        [(4.0, 6.0)]
    );
    let mut gapped = own;
    gapped.pieces = vec![Piece {
        start: 12.0,
        end: 15.0,
        at: 10.0,
        version: first,
    }];
    let cues = resolve(&item, &t, &gapped, None, read);
    assert_eq!(times(&cues), [(12.0, 13.0)]);
    assert_eq!(cues[0].text, "on bar");
}
