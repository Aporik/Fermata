use std::fs;

use super::*;
use crate::MediaKind;
use crate::archive::summary::{Audio, Device, Save};
use crate::archive::{
    Archive, Attachment, AttachmentKind, Channel, EditSegment, GeneratedTranscript, Item, Live,
    Origin, Saved, Segment, SourceId, Span, SpeechModel, TranscriptEdits, TranscriptSource,
    TranscriptSpan,
};
use crate::index::Workspace;

const NOW: Timestamp = Timestamp::UNIX_EPOCH;
const CAPTION: &str = "automatic.ja.vtt";

fn indexed(result: crate::archive::Result<Saved>) {
    assert!(matches!(result, Ok(Saved::Indexed)), "{result:?}");
}

fn span(start: u32) -> TranscriptSpan {
    TranscriptSpan::new(f64::from(start), f64::from(start + 1), None)
}

struct Show {
    archive: Archive,
    workspace: Workspace,
    run: GeneratedTranscript,
    audio: [Audio; 1],
    _dir: tempfile::TempDir,
}

impl Show {
    fn new() -> Self {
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
        media.set_map(vec![
            Span {
                at: 0.,
                broadcast: 0.,
                length: 130.,
                estimated: false,
            },
            Span {
                at: 130.,
                broadcast: 140.,
                length: 10.,
                estimated: false,
            },
        ]);
        let caption = archive
            .stage_attachment(Attachment {
                file: CAPTION.into(),
                kind: AttachmentKind::AutomaticCaptions("ja".into()),
                chat: None,
            })
            .unwrap();
        fs::write(caption.path(), "WEBVTT\n\n00:01.000 --> 00:02.000\n朝\n\n00:02.000 --> 00:03.000\n朝\n昼\n\n00:03.000 --> 00:04.000\n昼\n昼\n").unwrap();
        indexed(archive.create_item(
            channel.id(),
            &item,
            Some(&media),
            &[caption],
            &mut workspace,
        ));
        let version = media.version().id;
        let run = GeneratedTranscript::new(
            item.id(),
            SpeechModel {
                name: "test".into(),
                version: 1,
            },
            version,
            NOW,
            NOW,
        );
        Self {
            archive,
            workspace,
            run,
            audio: [Audio {
                version,
                length: 140.,
            }],
            _dir: dir,
        }
    }

    fn snapshot(&self) -> Snapshot {
        self.archive
            .summary_snapshot(self.run.item(), &self.audio)
            .unwrap()
            .unwrap()
    }

    fn edit(&mut self, change: impl FnOnce(&mut TranscriptEdits)) {
        let mut edits = self
            .archive
            .read_transcript(self.run.item())
            .unwrap()
            .edits
            .unwrap_or_else(|| TranscriptEdits::new(self.run.item()));
        change(&mut edits);
        indexed(
            self.archive
                .save_transcript_edits(edits, NOW, &mut self.workspace),
        );
    }
}

fn record(snapshot: &Snapshot, fake: &mut Fake) -> Summary {
    generate(snapshot, fake).unwrap().record(
        summary::Model {
            id: "synthetic".into(),
            version: 1,
            sha256: "a".repeat(64),
        },
        Runtime {
            tag: "test".into(),
            device: Device::Cpu,
        },
        NOW,
    )
}

#[test]
fn shown_edits_and_rolling_cues_survive_source_switches_but_changed_inputs_cannot_publish() {
    let mut show = Show::new();
    show.run.segments = vec![
        Segment::new(span(1), "元"),
        Segment::new(span(2), "隠す"),
        Segment::new(span(3), "最後"),
    ];
    indexed(
        show.archive
            .save_generated_transcript(&show.run, &mut show.workspace),
    );
    show.edit(|edits| {
        edits.segments = vec![
            EditSegment::new(span(1), "訂正"),
            EditSegment::new(span(2), ""),
            EditSegment::new(span(4), "追加"),
        ]
    });
    let mut fake = Fake::new([json!([claim(1, 3)]), json!([1])]);
    let generated = record(&show.snapshot(), &mut fake);
    assert_eq!(
        pairs(&fake.prompts[0]),
        [(1, "訂正".into()), (2, "最後".into()), (3, "追加".into())]
    );
    assert!(matches!(
        generated.claims[0].evidence.rows[0].id,
        RowId::Edit(_)
    ));
    assert_eq!(
        generated.claims[0].evidence.rows[1].id,
        RowId::Segment(position(3))
    );
    show.edit(|edits| edits.source = Some(TranscriptSource::Caption(CAPTION.into())));
    show.archive
        .save_summary(&generated, Save::First, &show.audio)
        .unwrap();
    let mut fake = Fake::new([json!([claim(3, 3)]), json!([1])]);
    let caption = record(&show.snapshot(), &mut fake);
    assert_eq!(
        pairs(&fake.prompts[0]),
        [(1, "朝".into()), (2, "昼".into()), (3, "昼".into())]
    );
    let citation = &caption.claims[0].evidence;
    assert_eq!(citation.rows[0].id, RowId::Cue(position(3)));
    assert_eq!((citation.start, citation.end), (3., 4.));
    show.archive
        .save_summary(&caption, Save::Regenerate, &show.audio)
        .unwrap();
    show.edit(|edits| edits.segments.push(EditSegment::new(span(5), "変更")));
    assert!(
        show.archive
            .save_summary(&generated, Save::Regenerate, &show.audio)
            .is_err()
    );
    assert!(
        show.archive
            .save_summary(&caption, Save::Regenerate, &[])
            .is_err()
    );
    let saved = show
        .archive
        .read_summary(show.run.item(), &show.audio)
        .unwrap()
        .unwrap();
    assert_eq!(saved.record, caption);
}

#[test]
fn skipped_song_at_the_overlap_and_a_clock_cut_restart_local_numbering() {
    let mut show = Show::new();
    show.run.segments = (0..120)
        .chain([125, 129, 140])
        .map(|i| Segment::new(span(i), format!("行{i}")))
        .collect();
    show.run.skipped = vec![TranscriptSpan::new(120., 125., None)];
    indexed(
        show.archive
            .save_generated_transcript(&show.run, &mut show.workspace),
    );
    let mut fake = Fake::new([
        json!([claim(120, 120)]),
        json!([claim(1, 2)]),
        json!([claim(1, 1)]),
        json!([3, 1, 2]),
    ]);
    let result = record(&show.snapshot(), &mut fake);
    assert_eq!(pairs(&fake.prompts[0]).len(), 120);
    assert_eq!(
        pairs(&fake.prompts[1]),
        [(1, "行125".into()), (2, "行129".into())]
    );
    assert_eq!(pairs(&fake.prompts[2]), [(1, "行140".into())]);
    assert_eq!(
        result
            .claims
            .iter()
            .map(|c| (c.evidence.start, c.evidence.end))
            .collect::<Vec<_>>(),
        [(119., 120.), (125., 130.), (140., 141.)]
    );
    show.archive
        .save_summary(&result, Save::First, &show.audio)
        .unwrap();
}
