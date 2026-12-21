use std::fs;

use super::*;
use crate::MediaKind;
use crate::archive::summary::{Audio, Device, Runtime, Save, Summary};
use crate::archive::{
    Archive, Attachment, AttachmentKind, Channel, Item, ItemId, Live, Origin, Saved, SourceId, Span,
};
use crate::index::Workspace;
use crate::music::tracks::Track;
use jiff::Timestamp;

const NOW: Timestamp = Timestamp::UNIX_EPOCH;

fn indexed(result: crate::archive::Result<Saved>) {
    assert!(matches!(result, Ok(Saved::Indexed)), "{result:?}");
}

/// A recording with automatic captions, its only transcript.
struct Show {
    archive: Archive,
    item: ItemId,
    audio: [Audio; 1],
    _dir: tempfile::TempDir,
}

impl Show {
    fn new(cues: &[(&str, &str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Test", vec![SourceId::youtube("test")]);
        indexed(archive.create_channel(&channel, &mut workspace));
        let mut item = Item::new("Show", Some(SourceId::youtube("show")));
        item.live = Some(Live::Settled);
        let mut media = archive
            .stage_media(MediaKind::Video, Origin::Recording)
            .unwrap();
        fs::write(media.path(), "media").unwrap();
        media.set_map(vec![Span {
            at: 0.,
            broadcast: 0.,
            length: 140.,
            estimated: false,
        }]);
        let caption = archive
            .stage_attachment(Attachment {
                file: "automatic.ja.vtt".into(),
                kind: AttachmentKind::AutomaticCaptions("ja".into()),
                chat: None,
            })
            .unwrap();
        let mut vtt = String::from("WEBVTT\n");
        for (start, end, text) in cues {
            vtt += &format!("\n{start} --> {end}\n{text}\n");
        }
        fs::write(caption.path(), vtt).unwrap();
        indexed(archive.create_item(
            channel.id(),
            &item,
            Some(&media),
            &[caption],
            &mut workspace,
        ));
        Self {
            archive,
            item: item.id(),
            audio: [Audio {
                version: media.version().id,
                length: 140.,
            }],
            _dir: dir,
        }
    }

    fn snapshot(&self, tracks: &[Track]) -> Option<Snapshot> {
        (self.archive)
            .summary_snapshot(self.item, &self.audio, tracks)
            .unwrap()
    }

    fn save(&mut self, record: &Summary, frozen: &Snapshot, tracks: &[Track]) -> bool {
        (self.archive)
            .save_summary(record, frozen, Save::First, &self.audio, tracks)
            .is_ok()
    }
}

fn song(start: f64, end: f64) -> Track {
    Track {
        row: None,
        title: "song".into(),
        start,
        end,
        estimated: false,
        audio: None,
    }
}

fn record(complete: &Complete) -> Summary {
    Summary::new(
        &complete.snapshot,
        crate::archive::summary::Model::Local {
            id: "test".into(),
            version: 1,
            sha256: "a".repeat(64),
        },
        PROMPT_VERSION,
        DECODING,
        Runtime::Local {
            tag: "b1".into(),
            device: Device::Cpu,
        },
        NOW,
        complete.content.clone(),
    )
}

#[test]
fn a_lone_long_cue_between_songs_stays_out_while_other_talk_is_summarized() {
    let long = ("00:12.000", "01:27.000", "長い独り言");
    let mut show = Show::new(&[
        ("00:01.000", "00:02.000", "朝"),
        long,
        ("01:41.000", "01:42.000", "夜"),
    ]);
    let tracks = [song(5., 10.), song(90., 100.)];
    let snapshot = show.snapshot(&tracks).unwrap();
    let mut fake = Fake::new([said(1, 1), said(1, 1), overview(&[("인사", &[1, 2])])]);
    let complete = fake.run(&snapshot).0.unwrap();
    assert_eq!(data(&fake.prompts[0]), json!({"rows":[[1, "朝"]]}));
    assert_eq!(data(&fake.prompts[1]), json!({"rows":[[1, "夜"]]}));
    let summary = record(&complete);
    let bounds: Vec<_> = (summary.segments.iter())
        .map(|s| (s.start, s.end))
        .collect();
    assert_eq!(bounds, [(1., 2.), (101., 102.)]);
    assert!(show.save(&summary, &complete.snapshot, &tracks));
    let read = show.archive.read_summary(show.item, &show.audio).unwrap();
    assert_eq!(read.unwrap().record, summary);
    // Without other eligible talk, generation never starts.
    assert!(Show::new(&[long]).snapshot(&tracks).is_none());
}

#[test]
fn an_omitted_segment_saves_beside_the_others_and_only_when_named() {
    let texts = [1, 2, 3].map(row);
    let mut show = Show::new(&[
        ("00:01.000", "00:02.000", &texts[0]),
        ("00:11.000", "00:12.000", &texts[1]),
        ("00:21.000", "00:22.000", &texts[2]),
    ]);
    let tracks = [song(5., 10.), song(15., 20.)];
    let snapshot = show.snapshot(&tracks).unwrap();
    let mut fake = Fake::new([
        said(1, 1),
        talk("인사", &[("mrs.", 1, 1)]),
        talk("인사", &[("mrs.", 1, 1)]),
        said(1, 1),
        overview(&[("인사", &[1, 2])]),
    ]);
    let complete = fake.run(&snapshot).0.unwrap();
    let summary = record(&complete);
    let mut silent = complete.snapshot.clone();
    silent.omitted.clear();
    assert!(!show.save(&summary, &silent, &tracks));
    assert!(show.save(&summary, &complete.snapshot, &tracks));
    let bounds: Vec<_> = (summary.segments.iter())
        .map(|s| (s.id, s.start, s.end))
        .collect();
    assert_eq!(bounds, [(1, 1., 2.), (2, 21., 22.)]);
}

#[test]
fn a_dense_passage_saves_as_consecutive_segments_and_only_as_split() {
    let texts = [1, 2, 3, 4].map(row);
    let mut show = Show::new(&[
        ("00:01.000", "00:02.000", &texts[0]),
        ("00:02.000", "00:03.000", &texts[1]),
        ("00:03.000", "00:04.000", &texts[2]),
        ("00:04.000", "00:05.000", &texts[3]),
    ]);
    let snapshot = show.snapshot(&[]).unwrap();
    assert_eq!(snapshot.passages.len(), 1);
    let mut fake = Fake::new([said(1, 2), said(2, 2), overview(&[("인사", &[1, 2])])]);
    fake.cost = (CONTEXT_TOKENS - DECODING.segment_tokens) as usize / 2;
    let complete = fake.run(&snapshot).0.unwrap();
    assert_eq!(complete.snapshot.passages.len(), 2);
    let summary = record(&complete);
    // Neither the unsplit input nor a split that drops a row matches the record.
    assert!(!show.save(&summary, &snapshot, &[]));
    let mut dropped = complete.snapshot.clone();
    dropped.passages[1].rows.pop();
    assert!(!show.save(&summary, &dropped, &[]));
    let mut moved = complete.snapshot.clone();
    let row = moved.passages[1].rows.remove(0);
    moved.passages[0].rows.push(row);
    assert!(!show.save(&summary, &moved, &[]));
    assert!(show.save(&summary, &complete.snapshot, &[]));
    let read = show.archive.read_summary(show.item, &show.audio).unwrap();
    let saved = read.unwrap().record;
    let evidence = &saved.segments[1].sentences[0].evidence;
    assert_eq!(evidence.rows[0].text, texts[3]);
    assert_eq!((saved.segments[1].start, saved.segments[1].end), (3., 5.));
}
