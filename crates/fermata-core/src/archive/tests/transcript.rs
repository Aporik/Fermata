use jiff::Timestamp;

use super::*;
use crate::music::On;
use crate::transcripts::{self, LineKind};

const CAPTIONS: &str = "subtitles.ja.srv3";
const AUTOMATIC: &str = "automatic_captions.ja.srv3";

/// A shown line's kind, its times on the item's clock where placed, and its text.
type Shown = (LineKind, Option<(f64, f64)>, String);

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

fn span(at: f64, broadcast: f64, length: f64) -> Span {
    Span {
        at,
        broadcast,
        length,
        estimated: false,
    }
}

/// A live item whose recording's map places its first hour on the broadcast clock, with
/// publisher captions.
struct Broadcast {
    f: Fixture,
    item: ItemId,
    recording: VersionId,
}

impl Broadcast {
    fn new() -> Self {
        let mut f = Fixture::new();
        let mut recording = f.staged_from(Origin::Recording, "recording");
        recording.set_map(vec![span(0.0, 0.0, 3600.0)]);
        let mut item = Item::new("Broadcast", Some(SourceId::youtube("live")));
        item.live = Some(Live::Provisional);
        let captions = Attachment {
            file: CAPTIONS.into(),
            kind: AttachmentKind::Subtitles(Some("ja".into())),
            chat: None,
        };
        let staged = f.archive.stage_attachment(captions).unwrap();
        fs::write(staged.path(), "<timedtext/>").unwrap();
        let automatic = Attachment {
            file: AUTOMATIC.into(),
            kind: AttachmentKind::AutomaticCaptions("ja".into()),
            chat: None,
        };
        let automatic = f.archive.stage_attachment(automatic).unwrap();
        fs::write(automatic.path(), "<timedtext/>").unwrap();
        indexed(f.archive.create_item(
            f.channel,
            &item,
            Some(&recording),
            &[staged, automatic],
            &mut f.workspace,
        ));
        Self {
            item: item.id(),
            recording: recording.version().id,
            f,
        }
    }

    fn record(&self) -> &Item {
        &self.f.archive.catalog().items[&self.item].record
    }

    /// A run over the recording, with one segment past its map.
    fn generated(&self, text: &str) -> GeneratedTranscript {
        let item = self.record();
        let model = SpeechModel {
            name: "haas".into(),
            version: 1,
        };
        let mut run = GeneratedTranscript::new(self.item, model, self.recording, at(10), at(20));
        run.singing = Some(1);
        run.skipped = vec![TranscriptSpan::on_version(item, self.recording, 30.0, 40.0)];
        run.segments = [
            (10.0, 12.5, text),
            (20.0, 21.0, "二つ目"),
            (50.0, 52.0, "三つ目"),
            (3700.0, 3702.0, "地図の外"),
        ]
        .into_iter()
        .map(|(start, end, text)| {
            Segment::new(
                TranscriptSpan::on_version(item, self.recording, start, end),
                text,
            )
        })
        .collect();
        run
    }

    fn edits(&self) -> TranscriptEdits {
        (self.f.archive.read_transcript(self.item).unwrap().edits)
            .unwrap_or_else(|| TranscriptEdits::new(self.item))
    }

    fn save_generated(&mut self, run: &GeneratedTranscript) -> Result<Saved> {
        (self.f.archive).save_generated_transcript(run, &mut self.f.workspace)
    }

    fn save_edits(&mut self, mut draft: TranscriptEdits, second: i64) -> Result<Saved> {
        (self.f.archive).save_transcript_edits(&mut draft, at(second), &mut self.f.workspace)
    }

    fn dir(&self) -> PathBuf {
        self.f.item_dir(self.item)
    }

    /// The shown lines from the Workspace's cache, with times on the item's clock.
    fn shown(&self, workspace: &Workspace, item: &Item) -> Vec<Shown> {
        let cached = workspace.transcript(self.item).unwrap().unwrap();
        (transcripts::shown(
            item,
            cached.generated.as_deref().unwrap_or_default(),
            &cached.edits,
        )
        .into_iter())
        .map(|line| (line.kind, line.placed(item, On::Item), line.text))
        .collect()
    }

    /// Promotes the VOD, whose first second is the broadcast's 30th and which lacks the 300
    /// seconds a cut removed after its first 1000, and discards the recording.
    fn promote(&mut self) -> VersionId {
        let mut vod = self.f.staged_from(Origin::Vod, "vod");
        vod.set_map(vec![span(0.0, 30.0, 1000.0), span(1000.0, 1330.0, 5000.0)]);
        let id = vod.version().id;
        let workspace = &mut self.f.workspace;
        indexed(
            self.f
                .archive
                .update_item(self.item, Some(&vod), &[], workspace, |item| {
                    item.live = Some(Live::Settled);
                }),
        );
        indexed(self.f.archive.discard(
            self.item,
            &[self.recording],
            Reason::Covered,
            &mut self.f.workspace,
            |item| assert!(item.set_representative(id)),
        ));
        id
    }
}

fn assert_cached(b: &Broadcast, workspace: &Workspace) {
    let transcript = b.f.archive.read_transcript(b.item).unwrap();
    let cached = workspace.transcript(b.item).unwrap().unwrap();
    let generated = transcript.generated.map(|run| run.segments);
    let edits = transcript
        .edits
        .unwrap_or_else(|| TranscriptEdits::new(b.item));
    assert_eq!(cached.generated, generated);
    assert_eq!(cached.edits, edits.segments);
    assert_eq!(cached.source, edits.source);
}

#[test]
fn both_records_save_scan_and_index_before_and_after_promotion() {
    let mut b = Broadcast::new();
    let run = b.generated("一つ目");
    assert_eq!(
        run.segments[0].span(),
        TranscriptSpan::new(10.0, 12.5, None)
    );
    assert_eq!(
        run.segments[3].span(),
        TranscriptSpan::new(3700.0, 3702.0, Some(b.recording))
    );
    indexed(b.save_generated(&run));
    let mut draft = b.edits();
    draft.source = Some(TranscriptSource::Caption(CAPTIONS.into()));
    let fixed = EditSegment::new(TranscriptSpan::new(10.0, 12.5, None), "直した");
    let hidden = EditSegment::new(TranscriptSpan::new(19.5, 21.5, None), "");
    draft.segments = vec![fixed.clone(), hidden.clone()];
    indexed(b.save_edits(draft, 100));
    assert_cached(&b, &b.f.workspace);
    let before = b.shown(&b.f.workspace, b.record());
    assert_eq!(
        before,
        [
            (
                LineKind::Edited(fixed.id()),
                Some((10.0, 12.5)),
                "直した".into()
            ),
            (LineKind::Generated, Some((50.0, 52.0)), "三つ目".into()),
            (LineKind::Generated, None, "地図の外".into()),
        ]
    );

    let vod = b.promote();
    assert_cached(&b, &b.f.workspace);
    let mut draft = b.edits();
    let added = EditSegment::new(TranscriptSpan::new(60.0, 61.0, None), "足した");
    draft.segments.push(added.clone());
    indexed(b.save_edits(draft, 200));
    assert!(matches!(
        b.save_generated(&b.generated("古い")),
        Err(Error::UnknownVersion(id)) if id == b.recording
    ));
    // A rerun on the VOD replaces the text, and the edits stay at their times over it.
    let item = b.record().clone();
    assert_eq!(item.representative().unwrap().id, vod);
    let model = SpeechModel {
        name: "haas".into(),
        version: 2,
    };
    let mut rerun = GeneratedTranscript::new(b.item, model, vod, at(300), at(310));
    rerun.segments = [
        (-15.0, -12.0, "直る前"),
        (0.0, 2.0, "新しい"),
        (1990.0, 1991.0, "切れた後"),
    ]
    .into_iter()
    .map(|(start, end, text)| {
        Segment::new(TranscriptSpan::on_version(&item, vod, start, end), text)
    })
    .collect();
    assert!(matches!(
        b.save_generated(&rerun),
        Err(Error::InvalidRecord { .. })
    ));
    rerun.segments.remove(0);
    indexed(b.save_generated(&rerun));
    assert_eq!(
        b.shown(&b.f.workspace, &item),
        [
            (
                LineKind::Edited(fixed.id()),
                Some((10.0, 12.5)),
                "直した".into()
            ),
            (LineKind::Generated, Some((30.0, 32.0)), "新しい".into()),
            (
                LineKind::Edited(added.id()),
                Some((60.0, 61.0)),
                "足した".into()
            ),
            (
                LineKind::Generated,
                Some((2320.0, 2321.0)),
                "切れた後".into()
            ),
        ]
    );
    let cached = b.f.workspace.transcript(b.item).unwrap().unwrap();
    let lines = transcripts::shown(
        &item,
        cached.generated.as_deref().unwrap_or_default(),
        &cached.edits,
    );
    assert_eq!(lines[1].placed(&item, On::Remote), Some((0.0, 2.0)));
    assert_eq!(lines[3].placed(&item, On::Remote), Some((1990.0, 1991.0)));

    let b = Broadcast {
        f: b.f.reopen(),
        ..b
    };
    assert_eq!(b.f.archive.catalog().problems, []);
    let mut f = b.f;
    f.archive.reindex(&mut f.workspace).unwrap();
    let b = Broadcast { f, ..b };
    assert_cached(&b, &b.f.workspace);
    let edits = b.edits();
    assert_eq!(edits.revision(), 2);
    assert_eq!(edits.edited(), at(200));
}

#[test]
fn stale_edits_are_rejected_and_history_groups_edits_10_minutes_apart() {
    let mut b = Broadcast::new();
    let path = b.dir().join(TranscriptEdits::FILE);
    // A first edit that adds nothing writes nothing.
    indexed(b.save_edits(b.edits(), 0));
    assert!(!path.exists());
    let mut first = b.edits();
    first
        .segments
        .push(EditSegment::new(TranscriptSpan::new(1.0, 2.0, None), "a"));
    let stale = b.edits();
    indexed(b.save_edits(first, 0));
    let saved = fs::read(&path).unwrap();
    let mut late = stale;
    late.source = Some(TranscriptSource::Generated);
    assert!(matches!(b.save_edits(late, 1), Err(Error::Changed(p)) if p == path));
    assert_eq!(fs::read(&path).unwrap(), saved);

    let history = b.dir().join("history/transcript");
    fn edit(b: &mut Broadcast, second: i64, text: &str) {
        let mut draft = b.edits();
        draft.segments[0].text = text.into();
        indexed(b.save_edits(draft, second));
    }
    edit(&mut b, 599, "b");
    assert!(!history.exists());
    edit(&mut b, 1199, "c");
    let kept = fs::read(&path).unwrap();
    edit(&mut b, 1799, "d");
    assert_eq!(file_count(&history), 2);
    assert_eq!(fs::read(history.join("000002.json")).unwrap(), kept);
    // An edit that changes nothing writes nothing.
    let bytes = fs::read(&path).unwrap();
    indexed(b.save_edits(b.edits(), 5000));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(b.edits().revision(), 4);

    for listed_first in [true, false] {
        let mut draft = b.edits();
        let stray = VersionId::generate();
        let mut segments = [
            EditSegment::new(TranscriptSpan::new(3.0, 4.0, Some(b.recording)), "listed"),
            EditSegment::new(TranscriptSpan::new(5.0, 6.0, Some(stray)), "stray"),
        ];
        if !listed_first {
            segments.reverse();
        }
        draft.segments.extend(segments);
        assert!(matches!(b.save_edits(draft, 6000), Err(Error::UnknownVersion(id)) if id == stray));
    }
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(file_count(&history), 2);
    for name in ["Transcript.json", "TRANSCRIPT-GENERATED.JSON"] {
        assert!(!Attachment::is_valid_name(name));
    }
    let precise = r#"{"format": 1, "item": "ITEM", "revision": 1, "edited": "2025-01-01T00:00:00Z",
        "segments": [{"id": "ID", "start": 1.0001, "end": 2.0, "text": ""}]}"#
        .replace("ITEM", &b.item.to_string())
        .replace("ID", &uuid::Uuid::new_v4().to_string());
    assert!(matches!(
        parse::<TranscriptEdits>(precise.as_bytes()),
        Err(RecordError::Transcript)
    ));
    assert!(parse::<TranscriptEdits>(precise.replace("1.0001", "1.001").as_bytes()).is_ok());

    let mut draft = b.edits();
    let stray = VersionId::generate();
    draft.segments.push(EditSegment::new(
        TranscriptSpan::new(1.0, 2.0, Some(stray)),
        "x",
    ));
    assert!(matches!(b.save_edits(draft, 6000), Err(Error::UnknownVersion(id)) if id == stray));
    let mut draft = b.edits();
    draft.source = Some(TranscriptSource::Caption("subtitles.en.vtt".into()));
    assert!(matches!(
        b.save_edits(draft, 6000),
        Err(Error::AttachmentName(_))
    ));
    let mut draft = b.edits();
    draft.source = Some(TranscriptSource::Caption("info.json".into()));
    assert!(matches!(
        b.save_edits(draft, 6000),
        Err(Error::AttachmentName(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);

    // Automatic captions are a source the person may choose too.
    let mut draft = b.edits();
    draft.source = Some(TranscriptSource::Caption(AUTOMATIC.into()));
    indexed(b.save_edits(draft, 6000));
    assert_eq!(
        b.edits().source,
        Some(TranscriptSource::Caption(AUTOMATIC.into()))
    );
}

#[test]
fn an_interrupted_write_keeps_the_generated_file() {
    for step in [Step::RecordWritten, Step::RecordPublished] {
        let mut b = Broadcast::new();
        let first = b.generated("一つ目");
        indexed(b.save_generated(&first));
        let path = b.dir().join(GeneratedTranscript::FILE);
        let bytes = fs::read(&path).unwrap();
        let second = b.generated("二回目");
        b.f.archive.interrupt = Some(step);
        assert!(b.save_generated(&second).is_err());
        let committed = step == Step::RecordPublished;
        assert_eq!(fs::read(&path).unwrap() == bytes, !committed, "{step:?}");

        let mut b = Broadcast {
            f: b.f.reopen(),
            ..b
        };
        assert_eq!(b.f.archive.catalog().problems, []);
        let expected = if committed { &second } else { &first };
        let read = b.f.archive.read_transcript(b.item).unwrap().generated;
        assert_eq!(read.as_ref(), Some(expected));
        indexed(b.save_generated(&second));
        b.f.archive.reindex(&mut b.f.workspace).unwrap();
        assert_cached(&b, &b.f.workspace);
        assert_eq!(
            b.f.workspace.transcript(b.item).unwrap().unwrap().generated,
            Some(second.segments)
        );
    }

    // A retry on the same Archive after the edit was published brings the index up to it.
    let mut b = Broadcast::new();
    let mut draft = b.edits();
    draft
        .segments
        .push(EditSegment::new(TranscriptSpan::new(1.0, 2.0, None), "a"));
    b.f.archive.interrupt = Some(Step::RecordPublished);
    assert!(b.save_edits(draft, 0).is_err());
    b.f.archive.interrupt = None;
    indexed(b.save_edits(b.edits(), 1));
    assert_eq!(b.edits().revision(), 1);
    assert_cached(&b, &b.f.workspace);
    let stamps = b.f.workspace.transcript_stamps().unwrap();
    b.f.archive.reindex(&mut b.f.workspace).unwrap();
    assert_eq!(b.f.workspace.transcript_stamps().unwrap(), stamps);
    assert_eq!(
        b.f.workspace.transcript(b.item).unwrap().unwrap().generated,
        None
    );
}

#[test]
fn an_unreadable_record_is_reported_and_left_alone() {
    let mut b = Broadcast::new();
    let run = b.generated("一つ目");
    indexed(b.save_generated(&run));
    let generated = b.dir().join(GeneratedTranscript::FILE);
    let edits = b.dir().join(TranscriptEdits::FILE);
    let kept = fs::read(&generated).unwrap();

    // Damaged edits keep the generated file and refuse the person's edits.
    fs::write(&edits, b"{ damaged").unwrap();
    let mut f = b.f.reopen();
    f.archive.reindex(&mut f.workspace).unwrap();
    let mut b = Broadcast { f, ..b };
    let folder = &b.f.archive.catalog().items[&b.item].folder;
    let problems = &b.f.archive.catalog().problems;
    assert_eq!(problems.len(), 1);
    assert_eq!(
        problems[0].folders,
        [format!("{folder}/{}", TranscriptEdits::FILE)]
    );
    assert!(matches!(problems[0].kind, ProblemKind::InvalidRecord(_)));
    assert_eq!(b.f.workspace.transcript(b.item).unwrap(), None);
    let draft = TranscriptEdits::new(b.item);
    assert!(matches!(
        b.save_edits(draft, 0),
        Err(Error::InvalidRecord { .. })
    ));
    assert!(b.f.archive.read_transcript(b.item).is_err());
    let rerun = b.generated("二回目");
    indexed(b.save_generated(&rerun));
    assert_eq!(fs::read(&edits).unwrap(), b"{ damaged");
    assert_eq!(b.f.workspace.transcript(b.item).unwrap(), None);

    // A damaged generated file stays as it is.
    fs::remove_file(&edits).unwrap();
    fs::write(&generated, &kept[..kept.len() / 2]).unwrap();
    let mut f = b.f.reopen();
    f.archive.reindex(&mut f.workspace).unwrap();
    let mut b = Broadcast { f, ..b };
    assert_eq!(b.f.archive.catalog().problems.len(), 1);
    assert!(matches!(
        b.save_generated(&run),
        Err(Error::InvalidRecord { .. })
    ));
    assert_eq!(fs::read(&generated).unwrap(), &kept[..kept.len() / 2]);
    assert_eq!(b.f.workspace.transcript(b.item).unwrap(), None);
    assert!(!b.f.archive.catalog().transcripts.contains_key(&b.item));
}

/// The stamp does not tell whose record it is, so another item's record shows whether a scan
/// parses it.
#[test]
fn a_scan_parses_only_transcripts_whose_stamp_it_does_not_know() {
    let mut b = Broadcast::new();
    indexed(b.save_generated(&b.generated("一つ目")));
    let other = b.f.add_item("Other", None);
    let foreign = b.f.item_dir(other).join(GeneratedTranscript::FILE);
    fs::copy(b.dir().join(GeneratedTranscript::FILE), &foreign).unwrap();
    let root = b.f.archive.root();
    let unknown = scan::scan(root, &BTreeMap::new()).unwrap();
    assert_eq!(unknown.problems.len(), 1);
    assert_eq!(unknown.transcripts.len(), 1);

    // The stamp of the bytes without the caption files, as `other` has none.
    for attachment in [CAPTIONS, AUTOMATIC] {
        fs::remove_file(b.dir().join(attachment)).unwrap();
    }
    let stamp = scan::scan(root, &BTreeMap::new()).unwrap().transcripts[&b.item].clone();
    let known = BTreeMap::from([(other, stamp.clone())]);
    let trusted = scan::scan(root, &known).unwrap();
    assert_eq!(trusted.transcripts[&other], stamp);
    assert!(
        !trusted
            .problems
            .iter()
            .any(|p| p.folders == unknown.problems[0].folders)
    );

    // Other bytes are parsed again.
    let mut bytes = fs::read(&foreign).unwrap();
    bytes.push(b'\n');
    fs::write(&foreign, bytes).unwrap();
    let changed = scan::scan(root, &known).unwrap();
    assert!(changed.problems.contains(&unknown.problems[0]));
    assert!(!changed.transcripts.contains_key(&other));
}

#[test]
fn an_archive_opened_with_its_workspace_finds_what_a_plain_opening_finds() {
    let mut b = Broadcast::new();
    indexed(b.save_generated(&b.generated("一つ目")));
    let root = b.f.archive.root().to_owned();
    let Fixture {
        dir,
        archive,
        workspace,
        ..
    } = b.f;
    let id = archive.id();
    drop((archive, workspace));
    let plain = Archive::open(&root).unwrap();
    let expected = scan::scan(&root, &BTreeMap::new()).unwrap();
    assert_eq!(*plain.catalog(), expected);
    drop(plain);
    let opened = Archive::open_indexed(&root, |asked| {
        assert_eq!(asked, id);
        Some(Workspace::open(dir.path().join("workspace.db")).unwrap())
    });
    assert_eq!(*opened.unwrap().catalog(), expected);
}

#[test]
fn a_copied_archive_reads_every_transcript_offline_without_the_model() {
    let mut b = Broadcast::new();
    let run = b.generated("一つ目");
    indexed(b.save_generated(&run));
    let mut draft = b.edits();
    let fixed = EditSegment::new(TranscriptSpan::new(10.0, 12.5, None), "直した");
    let hidden = EditSegment::new(TranscriptSpan::new(19.5, 21.5, None), "");
    let added = EditSegment::new(TranscriptSpan::new(60.0, 61.0, None), "足した");
    let past = EditSegment::new(TranscriptSpan::new(3710.0, 3711.0, Some(b.recording)), "外");
    draft.segments = vec![fixed.clone(), hidden.clone(), added.clone(), past.clone()];
    indexed(b.save_edits(draft, 100));
    let vod = b.promote();

    let copy = b.f.dir.path().join("copy");
    copy_tree(b.f.archive.root(), &copy);
    let mut archive = Archive::open(&copy).unwrap();
    assert_eq!(archive.catalog().problems, []);
    let database = b.f.dir.path().join("fresh.db");
    let mut workspace = Workspace::open(&database).unwrap();
    archive.reindex(&mut workspace).unwrap();
    assert_eq!(
        archive.catalog().transcripts,
        b.f.archive.catalog().transcripts
    );
    drop(archive);
    let offline = Archive::disconnected(&copy, &workspace).unwrap().unwrap();
    assert!(!offline.is_connected());
    assert_eq!(
        offline.catalog().transcripts,
        b.f.archive.catalog().transcripts
    );
    let item = offline.catalog().items[&b.item].record.clone();
    assert_eq!(
        b.shown(&workspace, &item),
        [
            (
                LineKind::Edited(fixed.id()),
                Some((10.0, 12.5)),
                "直した".into()
            ),
            (LineKind::Generated, Some((50.0, 52.0)), "三つ目".into()),
            (
                LineKind::Edited(added.id()),
                Some((60.0, 61.0)),
                "足した".into()
            ),
            // The recording left the item, so its own seconds place nowhere.
            (LineKind::Generated, None, "地図の外".into()),
            (LineKind::Edited(past.id()), None, "外".into()),
        ]
    );
    let cached = workspace.transcript(b.item).unwrap().unwrap();
    assert_eq!(cached.source, None);
    assert_eq!(cached.generated.as_ref().map(Vec::len), Some(4));
    let lines = transcripts::shown(
        &item,
        cached.generated.as_deref().unwrap_or_default(),
        &cached.edits,
    );
    assert_eq!(
        lines[3].start.clock,
        crate::archive::music::Timebase::Version(b.recording)
    );
    assert_eq!(lines[3].start.seconds, 3700.0);

    // Captions count the VOD's own seconds, which its map moves past the cut.
    let cues = [
        transcripts::tests::cue(100.0, 102.0, "字幕"),
        transcripts::tests::cue(1500.0, 1501.0, "後半"),
    ];
    let captions = transcripts::captions::rows(&item, cues);
    let placed: Vec<_> = (captions.iter())
        .map(|line| line.placed(&item, On::Item))
        .collect();
    assert_eq!(placed, [Some((130.0, 132.0)), Some((1830.0, 1831.0))]);
    assert_eq!(captions[0].placed(&item, On::Remote), Some((100.0, 102.0)));
    assert!(item.versions().iter().any(|version| version.id == vod));
    drop((offline, workspace));
}

#[test]
fn caption_files_join_the_cache_when_listed_and_when_they_change() {
    let b = Broadcast::new();
    let mut f = b.f;
    // An empty caption file holds no rows.
    let cached = f.workspace.transcript(b.item).unwrap().unwrap();
    assert_eq!((cached.generated, cached.captions), (None, Vec::new()));

    let automatic = Attachment {
        file: "automatic_captions.ja.vtt".into(),
        kind: AttachmentKind::AutomaticCaptions("ja".into()),
        chat: None,
    };
    let staged = f.archive.stage_attachment(automatic).unwrap();
    fs::write(
        staged.path(),
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n自動\n",
    )
    .unwrap();
    indexed(
        f.archive
            .update_item(b.item, None, &[staged], &mut f.workspace, |_| {}),
    );
    let captions = |workspace: &Workspace| workspace.transcript(b.item).unwrap().unwrap().captions;
    let automatic = (
        "automatic_captions.ja.vtt".to_owned(),
        vec![transcripts::tests::cue(1.0, 2.0, "自動")],
    );
    assert_eq!(captions(&f.workspace), std::slice::from_ref(&automatic));

    // A file changed outside the app is read again by the next scan, in the item's order.
    let dir = f.item_dir(b.item);
    fs::write(
        dir.join(CAPTIONS),
        r#"<timedtext><body><p t="3000" d="1500">字幕</p></body></timedtext>"#,
    )
    .unwrap();
    let mut f = f.reopen();
    f.archive.reindex(&mut f.workspace).unwrap();
    let publisher = (
        CAPTIONS.to_owned(),
        vec![transcripts::tests::cue(3.0, 4.5, "字幕")],
    );
    assert_eq!(
        captions(&f.workspace),
        [publisher.clone(), automatic.clone()]
    );
    let stamps = f.workspace.transcript_stamps().unwrap();
    f.archive.reindex(&mut f.workspace).unwrap();
    assert_eq!(f.workspace.transcript_stamps().unwrap(), stamps);

    // A fresh Workspace on a copy reads every caption file.
    let copy = f.dir.path().join("copy");
    copy_tree(f.archive.root(), &copy);
    let mut archive = Archive::open(&copy).unwrap();
    let mut workspace = Workspace::open(f.dir.path().join("fresh.db")).unwrap();
    archive.reindex(&mut workspace).unwrap();
    assert_eq!(captions(&workspace), [publisher, automatic]);
    drop((archive, workspace));
}
