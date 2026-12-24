use std::fs;

use super::*;
use crate::MediaKind;
use crate::archive::{
    Archive, Attachment, AttachmentKind, Channel, GeneratedTranscript, Item, Live, Origin, Span,
    SpeechModel, TranscriptEdits, VersionId,
};

const START: jiff::Timestamp = jiff::Timestamp::UNIX_EPOCH;
const FILES: [&str; 2] = ["subtitles.ja.srt", "automatic_captions.ja.srt"];
const TEXTS: [&str; 6] = [
    "",
    "。",
    "今日は",
    "カラオケ",
    "ＦＵＬＬ song",
    "ありがとう 散歩",
];

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    channel: crate::archive::ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            archive,
            workspace,
            channel: channel.id(),
            dir,
        }
    }

    /// An item whose recording's map places its first 100 seconds, with two caption files.
    fn item(&mut self) -> (ItemId, VersionId) {
        let mut media = (self.archive)
            .stage_media(MediaKind::Video, Origin::Recording)
            .unwrap();
        fs::write(media.path(), "media").unwrap();
        media.set_map(vec![Span {
            at: 0.0,
            broadcast: 0.0,
            length: 100.0,
            estimated: false,
        }]);
        let captions = FILES.map(|file| {
            let kind = match file.starts_with("subtitles") {
                true => AttachmentKind::Subtitles(Some("ja".into())),
                false => AttachmentKind::AutomaticCaptions("ja".into()),
            };
            let attachment = Attachment {
                file: file.into(),
                kind,
                chat: None,
            };
            let staged = self.archive.stage_attachment(attachment).unwrap();
            let cue = |at| format!("{at}\n00:00:0{at},000 --> 00:00:0{at},900\n字幕 {at}\n\n");
            fs::write(staged.path(), (1..5).map(cue).collect::<String>()).unwrap();
            staged
        });
        let mut item = Item::new("Broadcast", None);
        item.live = Some(Live::Settled);
        let workspace = &mut self.workspace;
        let _ = (self.archive)
            .create_item(self.channel, &item, Some(&media), &captions, workspace)
            .unwrap();
        (item.id(), media.version().id)
    }

    fn generate(&mut self, item: ItemId, input: VersionId, segments: Vec<Segment>) {
        let model = SpeechModel {
            name: "synthetic".into(),
            version: 1,
        };
        let mut run = GeneratedTranscript::new(item, model, input, START, START);
        run.segments = segments;
        let _ = (self.archive)
            .save_generated_transcript(&run, &mut self.workspace)
            .unwrap();
    }

    fn edit(&mut self, item: ItemId, change: impl FnOnce(&mut TranscriptEdits)) {
        let mut draft = (self.archive.read_transcript(item).unwrap().edits)
            .unwrap_or_else(|| TranscriptEdits::new(item));
        change(&mut draft);
        let _ = (self.archive)
            .save_transcript_edits(&mut draft, START, &mut self.workspace)
            .unwrap();
        let saved = self.archive.read_transcript(item).unwrap().edits;
        assert_eq!(saved.unwrap_or_else(|| TranscriptEdits::new(item)), draft);
    }

    /// Fails unless the cache holds what a new Workspace would.
    fn assert_as_new(&mut self) {
        let mut new = Workspace::open(":memory:").unwrap();
        self.archive.reindex(&mut new).unwrap();
        assert_eq!(rows(&self.workspace), rows(&new));
    }
}

/// Every cached row with its grams, whatever rowids they have.
fn rows(workspace: &Workspace) -> Vec<String> {
    (workspace.db)
        .execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS temp.grams
             USING fts5vocab('main', 'transcript_grams', 'instance')",
        )
        .unwrap();
    let read = |select: &str| -> Vec<String> {
        let mut statement = workspace.db.prepare(select).unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    };
    let grams = read(
        "SELECT json_array(s.item, s.position, g.offset, g.term) FROM temp.grams g
         LEFT JOIN transcript_segments s ON s.rowid = g.doc
         ORDER BY s.item, s.position, g.offset",
    );
    let mut found = read(
        "SELECT json_array(item, stamp, generated, source, fermata, deferred, captions)
         FROM transcripts ORDER BY item",
    );
    found.extend(read(
        "SELECT json_array(item, position, caption, edit, version, start, finish, text, folded,
            shown, next)
         FROM transcript_segments ORDER BY item, position",
    ));
    found.extend(grams);
    found
}

/// Different numbers below `end`, the same on every run.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, end: usize) -> usize {
        self.0 = (self.0.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1_442_695_040_888);
        usize::try_from(self.0 >> 33).unwrap() % end
    }

    /// A stretch of `input`'s own seconds now and then, else of the item's clock.
    fn span(&mut self, input: VersionId) -> TranscriptSpan {
        let start = self.below(40) as f64 / 2.0;
        let version = (self.below(8) == 0).then_some(input);
        TranscriptSpan::new(start, start + 1.0 + self.below(3) as f64, version)
    }
}

#[test]
fn saves_leave_what_a_new_workspace_holds() {
    let mut f = Fixture::new();
    let mut numbers = Numbers(7);
    let (item, input) = f.item();
    let (other, other_input) = f.item();
    let one = Segment::new(TranscriptSpan::new(0.0, 1.0, None), "別の配信");
    f.generate(other, other_input, vec![one]);
    let mut deferred = BTreeSet::new();
    for step in 0..80 {
        if step % 16 == 0 {
            let segments = (0..12 + numbers.below(8))
                .map(|at| {
                    let span = TranscriptSpan::new(at as f64, at as f64 + 1.0, None);
                    Segment::new(span, TEXTS[2 + numbers.below(4)])
                })
                .collect();
            f.generate(item, input, segments);
        } else {
            let (span, text) = (numbers.span(input), TEXTS[numbers.below(6)]);
            let (kind, at) = (numbers.below(6), numbers.below(20));
            f.edit(item, |draft| {
                let segments = &mut draft.segments;
                let at = at % segments.len().max(1);
                match kind {
                    0 => draft.source = Some(TranscriptSource::Caption(FILES[at % 2].into())),
                    1 if !segments.is_empty() => segments[at].text = text.into(),
                    2 if !segments.is_empty() => {
                        let (id, text) = (segments[at].id(), segments[at].text.clone());
                        segments[at] = EditSegment::with_id(id, span, text);
                    }
                    3 if !segments.is_empty() => drop(segments.remove(at)),
                    _ => segments.insert(at.min(segments.len()), EditSegment::new(span, text)),
                }
            });
        }
        f.assert_as_new();
        deferred.insert(f.workspace.transcript_heads(&[item].into()).unwrap()[&item].deferred);
    }
    assert_eq!(deferred.len(), 2);
}

#[test]
fn an_edit_writes_only_the_rows_it_changes() {
    let mut f = Fixture::new();
    let (item, input) = f.item();
    let segments = (0..50).map(|at| {
        Segment::new(
            TranscriptSpan::new(at.into(), at as f64 + 1.0, None),
            "今日は",
        )
    });
    f.generate(item, input, segments.collect());
    // Counts the rows that a statement writes, and those that FTS5 writes for it.
    let mut writes = |change: &mut dyn FnMut(&mut TranscriptEdits)| {
        let before = f.workspace.db.total_changes();
        f.edit(item, change);
        f.workspace.db.total_changes() - before
    };
    let choice = Some(TranscriptSource::Generated);
    assert_eq!(writes(&mut |draft| draft.source.clone_from(&choice)), 1);
    let fixed = EditSegment::new(TranscriptSpan::new(20.0, 21.0, None), "直した");
    let written = writes(&mut |draft| draft.segments.push(fixed.clone()));
    assert!(written < 40, "{written} rows for one edit");
}

#[test]
fn a_scan_indexes_many_items_in_one_commit() {
    let mut f = Fixture::new();
    for _ in 0..5 {
        f.item();
    }
    let path = f.dir.path().join("new.db");
    let mut new = Workspace::open(&path).unwrap();
    // The file's header counts the commits that changed it.
    let commits = || {
        let bytes = fs::read(&path).unwrap();
        u32::from_be_bytes(bytes[24..28].try_into().unwrap())
    };
    let before = commits();
    f.archive.reindex(&mut new).unwrap();
    // The other one is that of the records.
    assert_eq!(commits() - before, 2);
    assert_eq!(new.transcript_stamps().unwrap().len(), 5);
}
