use super::{bar, run, upload};
use crate::archive::{
    Attachment, EditSegment, Item, Transcript, TranscriptEdits, TranscriptSource, TranscriptSpan,
    VersionId,
};
use crate::music::tracks::{Bar, Piece};
use crate::transcripts::original::{CaptionCue, Track, track};
use serde_json::json;
use uuid::Uuid;

fn resolve(
    item: &Item,
    transcript: &Transcript,
    bar: &Bar,
    alone: Option<VersionId>,
    read: impl Fn(&Attachment) -> Option<Vec<u8>>,
) -> Vec<CaptionCue> {
    track(item, transcript, bar, alone, read).cues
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
        "versions": [{"id":id, "file": format!("{id}.mkv"), "kind":"video", "origin":"download"}],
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

fn parted(track: &Track) -> Vec<(f64, bool)> {
    let starts = track.cues.iter().map(|cue| cue.start);
    starts.zip(track.parted.iter().copied()).collect()
}

#[test]
fn a_cut_parts_the_rows_beside_it() {
    let (item, first, vod) = video();
    let rows = [
        (2.0, 3.0, "one"),
        (3.0, 5.0, "two"),
        (10.0, 11.0, "three"),
        (11.0, 12.0, "four"),
    ];
    let t = run(&item, first, &rows);
    let own = Bar::alone(vod, 15.0);
    // The file plays on over the five seconds that it lacks.
    let found = track(&item, &t, &own, Some(vod), |_| None);
    assert_eq!(
        parted(&found),
        [(2.0, false), (3.0, false), (5.0, true), (6.0, false)]
    );
    let found = track(&item, &t, &bar(), None, |_| None);
    assert_eq!(found.parted, [false; 4]);

    // A row across the cut shows on both sides, and only its second part goes on.
    let t = run(&item, first, &[(4.0, 11.0, "one"), (11.0, 12.0, "two")]);
    let found = track(&item, &t, &own, Some(vod), |_| None);
    assert_eq!(parted(&found), [(4.0, false), (5.0, true), (6.0, false)]);

    let mut gapped = bar();
    gapped.pieces = vec![
        Piece {
            start: 0.0,
            end: 5.0,
            at: 0.0,
            version: vod,
        },
        Piece {
            start: 6.0,
            end: 20.0,
            at: 6.0,
            version: first,
        },
    ];
    let t = run(&item, first, &[(4.0, 5.0, "one"), (6.0, 7.0, "two")]);
    let found = track(&item, &t, &gapped, None, |_| None);
    assert_eq!(parted(&found), [(4.0, false), (6.0, true)]);
}

#[test]
fn a_cut_in_the_playing_file_parts_its_own_captions() {
    let (item, _, vod) = video();
    let captions = |a: &Attachment, middle: u32| match a.file.as_str() {
        "original.vtt" => Some(
            format!(
                "WEBVTT\n\n00:03.000 --> 00:04.000\none\n\n00:04.000 --> 00:0{middle}.000\ntwo\n\n\
                 00:0{middle}.000 --> 00:07.000\nthree\n\n00:07.000 --> 00:08.000\nfour\n"
            )
            .into_bytes(),
        ),
        "info.json" => read(a),
        _ => None,
    };
    for (bar, alone) in [
        (Bar::alone(vod, 15.0), Some(vod)),
        (Bar::online(Some(15.0)), None),
    ] {
        let found = |middle| {
            let read = |a: &Attachment| captions(a, middle);
            track(&item, &Transcript::default(), &bar, alone, read).parted
        };
        assert_eq!(found(5), [false, false, true, false]);
        // A cue over the cut shows whole, so neither neighbour joins it.
        assert_eq!(found(6), [false, true, true, false]);
    }
}

#[test]
fn a_skipped_song_parts_only_the_generated_rows_around_it() {
    let (item, first) = upload();
    let rows = [(1.0, 2.0, "one"), (2.0, 3.0, "two"), (3.8, 5.0, "three")];
    let mut t = run(&item, first, &rows);
    let generated = t.generated.as_mut().unwrap();
    generated.skipped = vec![TranscriptSpan::new(3.1, 3.7, None)];
    let found = track(&item, &t, &bar(), None, |_| None);
    assert_eq!(parted(&found), [(1.0, false), (2.0, false), (3.8, true)]);
    assert_eq!(
        resolve(&item, &t, &bar(), None, |_| None),
        found.cues,
        "CC shows the same cues"
    );
}

#[test]
fn rolling_automatic_captions_join_without_their_repeats() {
    let (item, _) = upload();
    let rolling = |a: &Attachment| {
        (a.file == super::AUTOMATIC).then(|| {
            "WEBVTT\n\n00:00.000 --> 00:03.000\n今日は\n\n00:01.500 --> 00:05.000\n今日は\n\
             とても寒い\n\n00:03.000 --> 00:05.000\nとても寒い\n日です\n"
                .as_bytes()
                .to_vec()
        })
    };
    let found = track(&item, &Transcript::default(), &bar(), None, rolling);
    let sentences = crate::translation::sentences::sentences(&found);
    assert_eq!(sentences.len(), 1);
    assert_eq!(sentences[0].text, "今日は とても寒い 日です");
    assert_eq!((sentences[0].start, sentences[0].end), (0.0, 5.0));
}
