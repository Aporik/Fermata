use super::*;
use crate::archive::summary::{
    Audio, Content, Decoding, Device, Model, Reading, RowId, Runtime, Save, Seek, Segment as Talk,
    Sentence, Snapshot, Source, Summary, Topic,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::num::NonZeroUsize;

const CAPTION: &str = "subtitles.ja.srt";
const SUBS: &str = "1\n00:00:02,000 --> 00:00:03,000\n字幕\n";
const NOW: Timestamp = Timestamp::UNIX_EPOCH;

fn map(at: f64, broadcast: f64, length: f64) -> Span {
    Span {
        at,
        broadcast,
        length,
        estimated: false,
    }
}

fn segment(start: f64, end: f64) -> TranscriptSpan {
    TranscriptSpan::new(start, end, None)
}

struct Show {
    f: Fixture,
    id: ItemId,
    audio: Vec<Audio>,
}

fn position(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

impl Show {
    fn new(live: bool) -> Self {
        Self::with(live.then(|| vec![map(0.0, 1.0, 60.0)]))
    }

    /// A live recording with `live` as its map, else a download.
    fn with(live: Option<Vec<Span>>) -> Self {
        Self::with_caption(live, AttachmentKind::AutomaticCaptions("ja".into()))
    }

    fn with_caption(live: Option<Vec<Span>>, kind: AttachmentKind) -> Self {
        let mut f = Fixture::new();
        let mut item = Item::new("Show", Some(SourceId::youtube("show")));
        let media = if let Some(live) = live {
            item.live = Some(Live::Provisional);
            let mut media = f.staged_from(Origin::Recording, "live");
            media.set_map(live);
            media
        } else {
            f.staged("original")
        };
        let caption = f
            .archive
            .stage_attachment(Attachment {
                file: CAPTION.to_owned(),
                kind,
                chat: None,
            })
            .unwrap();
        fs::write(caption.path(), SUBS).unwrap();
        indexed(f.archive.create_item(
            f.channel,
            &item,
            Some(&media),
            &[caption],
            &mut f.workspace,
        ));
        let audio = vec![Audio {
            version: media.version().id,
            length: 60.0,
        }];
        Self {
            f,
            id: item.id(),
            audio,
        }
    }

    fn run(&self, first: &str) -> GeneratedTranscript {
        let mut run = GeneratedTranscript::new(
            self.id,
            SpeechModel {
                name: "speech".into(),
                version: 1,
            },
            self.audio[0].version,
            NOW,
            NOW,
        );
        run.segments = vec![
            Segment::new(segment(2.0, 3.0), first),
            Segment::new(segment(5.0, 6.0), "同じ"),
            Segment::new(segment(8.0, 9.0), "同じ"),
            Segment::new(segment(12.0, 14.0), "最後"),
        ];
        run
    }

    fn generate(&mut self, run: &GeneratedTranscript) {
        indexed(
            self.f
                .archive
                .save_generated_transcript(run, &mut self.f.workspace),
        );
    }

    fn edit(&mut self, change: impl FnOnce(&mut TranscriptEdits)) {
        let mut draft = self
            .f
            .archive
            .read_transcript(self.id)
            .unwrap()
            .edits
            .unwrap_or_else(|| TranscriptEdits::new(self.id));
        change(&mut draft);
        indexed(
            self.f
                .archive
                .save_transcript_edits(&mut draft, NOW, &mut self.f.workspace),
        );
    }

    fn snapshot(&self) -> Snapshot {
        self.f
            .archive
            .summary_snapshot(self.id, &self.audio, &[])
            .unwrap()
            .unwrap()
    }

    fn save(&mut self, record: &Summary, mode: Save) -> Result<()> {
        let snapshot = self.snapshot();
        self.f
            .archive
            .save_summary(record, &snapshot, mode, &self.audio, &[])
    }

    fn read(&self) -> Reading {
        self.f
            .archive
            .read_summary(self.id, &self.audio)
            .unwrap()
            .unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.f.item_dir(self.id).join(name)
    }

    fn add(&mut self, media: &StagedMedia) {
        indexed(self.f.archive.update_item(
            self.id,
            Some(media),
            &[],
            &mut self.f.workspace,
            |_| {},
        ));
        self.audio.push(Audio {
            version: media.version().id,
            length: 60.0,
        });
    }

    /// Makes `id` the representative of a settled item.
    fn settle_on(&mut self, id: VersionId) {
        indexed(
            self.f
                .archive
                .update_item(self.id, None, &[], &mut self.f.workspace, |item| {
                    assert!(item.set_representative(id));
                    item.live = Some(Live::Settled);
                }),
        );
    }

    fn generate_segments(&mut self, segments: Vec<Segment>, skipped: Vec<TranscriptSpan>) {
        self.generate_from(self.audio[0].version, segments, skipped);
    }

    fn generate_from(
        &mut self,
        input: VersionId,
        segments: Vec<Segment>,
        skipped: Vec<TranscriptSpan>,
    ) {
        let mut run = self.run("開始");
        run.input = input;
        run.segments = segments;
        run.skipped = skipped;
        self.generate(&run);
    }
}

fn summary(snapshot: &Snapshot) -> Summary {
    let segments = snapshot
        .passages
        .iter()
        .enumerate()
        .map(|(i, passage)| {
            let (start, end) = passage.bounds().unwrap();
            Talk {
                id: i + 1,
                start,
                end,
                heading: "인사".into(),
                sentences: (0..passage.rows.len())
                    .map(|i| Sentence {
                        text: "방송을 소개한다.".into(),
                        evidence: passage.evidence(i..i + 1).unwrap(),
                    })
                    .collect(),
            }
        })
        .collect();
    Summary::new(
        snapshot,
        Model::Local {
            id: "synthetic".into(),
            version: 1,
            sha256: "a".repeat(64),
        },
        3,
        Decoding::default(),
        Runtime::Local {
            tag: "test".into(),
            device: Device::Cpu,
        },
        NOW,
        Content {
            overview: vec!["인사한다.".into(), "방송을 소개한다.".into()],
            topics: vec![Topic {
                label: "소개".into(),
                segments: vec![1],
            }],
            segments,
        },
    )
}

#[test]
fn copies_reopen_offline_and_source_choice_is_not_a_correction() {
    let mut show = Show::new(false);
    show.generate(&show.run("開始"));
    let record = summary(&show.snapshot());
    show.save(&record, Save::First).unwrap();
    let value: Value =
        serde_json::from_slice(&fs::read(show.path(Summary::FILE)).unwrap()).unwrap();
    assert_eq!(value["format"], 2);
    assert_eq!(
        value["source"],
        json!({
            "name":"generated", "revision":0, "edits":format!("{:x}",Sha256::digest(b"[]")),
            "sha256":format!("{:x}",Sha256::digest(fs::read(show.path(GeneratedTranscript::FILE)).unwrap()))
        })
    );
    assert_eq!(
        value["segments"][0]["sentences"][2]["evidence"]["rows"][0],
        json!({"kind":"segment","id":3,"start":8.0,"end":9.0,"text":"同じ"})
    );
    show.edit(|draft| draft.source = Some(TranscriptSource::Caption(CAPTION.into())));
    assert!(!show.read().stale);
    assert_eq!(show.snapshot().source.name(), TranscriptSource::Generated);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("copy");
    copy_tree(show.f.archive.root(), &root);
    let mut archive = Archive::open(&root).unwrap();
    let mut workspace = Workspace::open(dir.path().join("fresh.db")).unwrap();
    archive.reindex(&mut workspace).unwrap();
    assert!(archive.catalog().problems.is_empty());
    let reading = archive.read_summary(show.id, &show.audio).unwrap().unwrap();
    assert!(!reading.stale);
    assert_eq!(reading.record, record);
    assert_eq!(reading.seeks[2].unwrap().start, 8.0);
}

#[test]
fn showing_another_source_during_a_run_keeps_the_run() {
    let mut show = Show::new(false);
    show.generate(&show.run("開始"));
    let frozen = show.snapshot();
    let record = summary(&frozen);
    show.edit(|draft| draft.source = Some(TranscriptSource::Caption(CAPTION.into())));
    show.f
        .archive
        .save_summary(&record, &frozen, Save::First, &show.audio, &[])
        .unwrap();
    show.edit(|draft| draft.source = Some(TranscriptSource::Generated));
    let mut rerun = record.clone();
    rerun.prompt += 1;
    show.f
        .archive
        .save_summary(&rerun, &frozen, Save::Regenerate, &show.audio, &[])
        .unwrap();
    let read = show.read();
    assert!(!read.stale);
    assert_eq!(read.record.source, record.source);
}

#[test]
fn corrections_hiding_and_same_length_reruns_invalidate_the_named_source() {
    let mut show = Show::new(false);
    show.generate(&show.run("開始"));
    let original = summary(&show.snapshot());
    show.save(&original, Save::First).unwrap();
    show.edit(|e| e.segments.push(EditSegment::new(segment(2.0, 3.0), "訂正")));
    assert!(show.read().stale);
    assert!(show.save(&original, Save::Regenerate).is_err());
    let corrected = summary(&show.snapshot());
    assert!(matches!(
        corrected.segments[0].sentences[0].evidence.rows[0].id,
        RowId::Edit(_)
    ));
    assert!(show.save(&corrected, Save::First).is_err());
    show.save(&corrected, Save::Regenerate).unwrap();
    assert!(!show.read().stale);
    show.edit(|e| e.segments.push(EditSegment::new(segment(5.0, 6.0), "")));
    assert!(show.read().stale);
    let hidden = summary(&show.snapshot());
    assert_eq!(
        hidden.segments[0].sentences[1].evidence.rows[0].id,
        RowId::Segment(position(3))
    );
    show.save(&hidden, Save::Regenerate).unwrap();
    show.generate(&show.run("変更"));
    assert!(show.read().stale);
    assert_eq!(show.read().record, hidden);
    assert!(!show.path("history/summary").exists());
    let fresh = summary(&show.snapshot());
    show.save(&fresh, Save::Regenerate).unwrap();
    fs::write(show.path(GeneratedTranscript::FILE), "{").unwrap();
    assert!(show.read().stale);
    fs::remove_file(show.path(GeneratedTranscript::FILE)).unwrap();
    assert!(show.read().stale);
}

#[test]
fn edits_alone_hash_compact_tuples_in_file_order() {
    let mut show = Show::new(false);
    let v = show.audio[0].version;
    let first = EditSegment::new(TranscriptSpan::new(5.001, 6.0, Some(v)), "追加");
    let second = EditSegment::new(segment(1.0, 2.0), "訂正");
    let tuples = format!(
        r#"[["{}",5001,6000,"{}","追加"],["{}",1000,2000,null,"訂正"]]"#,
        first.id(),
        v,
        second.id()
    );
    show.edit(|e| e.segments = vec![first, second]);
    let record = summary(&show.snapshot());
    show.save(&record, Save::First).unwrap();
    assert_eq!(
        serde_json::to_value(&show.read().record.source).unwrap(),
        json!({"name":"generated","revision":1,"sha256":null,"edits":format!("{:x}",Sha256::digest(tuples.as_bytes()))})
    );
    assert!(!show.read().stale);
}

#[test]
fn caption_bytes_matter_even_after_choosing_generated() {
    let mut show = Show::new(false);
    let record = summary(&show.snapshot());
    assert_eq!(
        serde_json::to_value(&record.source).unwrap(),
        json!({
            "name":CAPTION,"sha256":format!("{:x}",Sha256::digest(SUBS.as_bytes()))
        })
    );
    assert_eq!(
        record.segments[0].sentences[0].evidence.rows[0].id,
        RowId::Cue(position(1))
    );
    show.save(&record, Save::First).unwrap();
    show.generate(&show.run("開始"));
    assert!(!show.read().stale);
    fs::write(show.path(CAPTION), SUBS.replace("字幕", "変更")).unwrap();
    assert!(show.read().stale);
    fs::remove_file(show.path(CAPTION)).unwrap();
    assert!(show.read().stale);
    assert_eq!(show.read().record, record);
}

/// The same summary written through an API.
fn through_api(mut record: Summary) -> Summary {
    record.model = Model::Api {
        id: "maker/model-1".into(),
    };
    record.runtime = Runtime::Api {
        service: "api.example.com".into(),
    };
    record.decoding = Decoding {
        temperature: Some(0.0),
        top_k: None,
        top_p: None,
        seed: None,
        context_tokens: 16384,
        segment_tokens: 8192,
        overview_tokens: 8192,
    };
    record
}

#[test]
fn local_and_api_runs_have_fixed_bytes() {
    let mut show = Show::new(false);
    show.generate(&show.run("開始"));
    let local = summary(&show.snapshot());
    let hash = "a".repeat(64);
    let local_run = format!(
        r#"  "model": {{
    "id": "synthetic",
    "version": 1,
    "sha256": "{hash}"
  }},
  "prompt": 3,
  "decoding": {{
    "temperature": 0.0,
    "top_k": 1,
    "top_p": 1.0,
    "seed": 42,
    "context_tokens": 8192,
    "segment_tokens": 1000,
    "overview_tokens": 1000
  }},
  "runtime": {{
    "tag": "test",
    "device": "cpu"
  }},
"#
    );
    let api_run = r#"  "model": {
    "id": "maker/model-1"
  },
  "prompt": 3,
  "decoding": {
    "temperature": 0.0,
    "context_tokens": 16384,
    "segment_tokens": 8192,
    "overview_tokens": 8192
  },
  "runtime": {
    "service": "api.example.com"
  },
"#;
    for (record, run) in [(local.clone(), &*local_run), (through_api(local), api_run)] {
        let bytes = String::from_utf8(serialize(&record)).unwrap();
        assert!(bytes.contains(run), "{bytes}");
        assert_eq!(parse::<Summary>(bytes.as_bytes()).unwrap(), record);
        show.save(&record, Save::Regenerate).unwrap();
        assert_eq!(fs::read_to_string(show.path(Summary::FILE)).unwrap(), bytes);
        // A copy reads the same without the model or the connection.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("copy");
        copy_tree(show.f.archive.root(), &root);
        let mut archive = Archive::open(&root).unwrap();
        let mut workspace = Workspace::open(dir.path().join("fresh.db")).unwrap();
        archive.reindex(&mut workspace).unwrap();
        assert!(archive.catalog().problems.is_empty());
        let reading = archive.read_summary(show.id, &show.audio).unwrap().unwrap();
        assert_eq!(reading.record, record);
    }
}

#[test]
fn a_record_never_mixes_a_local_run_with_one_through_an_api() {
    let mut show = Show::new(false);
    show.generate(&show.run("開始"));
    let local = serde_json::to_value(summary(&show.snapshot())).unwrap();
    let api = serde_json::to_value(through_api(summary(&show.snapshot()))).unwrap();
    let refuse = |value: &Value, pointer: &str| {
        let bytes = serde_json::to_vec(value).unwrap();
        assert!(parse::<Summary>(&bytes).is_err(), "{pointer}");
    };
    for (record, other) in [(&local, &api), (&api, &local)] {
        for field in ["model", "runtime"] {
            let mut mixed = record.clone();
            mixed[field] = other[field].clone();
            refuse(&mixed, field);
        }
    }
    let mut partial = local.clone();
    partial["decoding"] = api["decoding"].clone();
    refuse(&partial, "decoding");
    for (pointer, extra) in [
        ("/model", json!({"id":"maker/model-1","version":1})),
        ("/model/id", json!(" ")),
        ("/runtime", json!({"service":"api.example.com","tag":"b1"})),
        ("/runtime/service", json!("https://api.example.com/v1")),
        ("/runtime/service", json!("api.example.com:8080")),
        ("/runtime/service", json!("user@api.example.com")),
        ("/runtime/service", json!("")),
        ("/decoding/temperature", json!(null)),
        ("/decoding/temperature", json!(-1.0)),
    ] {
        let mut value = api.clone();
        *value.pointer_mut(pointer).unwrap() = extra;
        refuse(&value, pointer);
    }
    let mut address = api;
    address["runtime"]["service"] = json!("::1");
    assert!(parse::<Summary>(&serde_json::to_vec(&address).unwrap()).is_ok());
}

#[test]
fn scans_report_bad_files_and_even_manual_runs_leave_them_alone() {
    let mut show = Show::new(false);
    assert!(!Attachment::is_valid_name("SUMMARY-GENERATED.JSON"));
    let record = summary(&show.snapshot());
    let path = show.path(Summary::FILE);
    let mut other = record.clone();
    other.item = Item::new("other", None).id();
    let old = br#"{"format":1,"claims":[]}"#.to_vec();
    assert!(matches!(
        parse::<Summary>(&old),
        Err(RecordError::UnknownFormat(1))
    ));
    for bytes in [
        b"{".to_vec(),
        serialize(&other),
        old,
        br#"{"format":9}"#.to_vec(),
    ] {
        fs::write(&path, &bytes).unwrap();
        show.f.archive.rescan().unwrap();
        assert!(show.f.archive.catalog().problems.iter().any(|p| matches!(
            p.kind,
            ProblemKind::InvalidRecord(_)
        )
            && p.folders[0].ends_with(Summary::FILE)));
        assert!(show.save(&record, Save::Regenerate).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn rejects_impossible_records_and_invented_evidence() {
    let mut show = Show::new(false);
    show.generate(&show.run("開始"));
    let record = summary(&show.snapshot());
    for (pointer, bad, problem) in [
        ("/source/sha256", json!("A".repeat(64)), "lowercase SHA-256"),
        ("/source/name", json!("subtitles.ja.vtt"), "caption source"),
        ("/source/revision", json!(null), "invalid type"),
        ("/model/version", json!(0), "model"),
        ("/runtime/device", json!("gpu"), "enum Runtime"),
        ("/segments", json!([]), "time order"),
        ("/segments/0/id", json!(2), "segment ID"),
        ("/segments/0/heading", json!(" "), "heading"),
        ("/segments/0/start", json!(2.1), "outside"),
        ("/segments/0/sentences", json!([]), "sentences"),
        ("/overview", json!(["하나"]), "overview"),
        ("/topics/0/segments", json!([2]), "topic segment"),
        ("/topics/0/segments", json!([1, 1]), "topic segment"),
        (
            "/topics",
            json!([{"label":"소개","segments":[1]},{"label":"소개","segments":[1]}]),
            "duplicate topic",
        ),
        (
            "/segments/0/sentences/0/text",
            json!(" "),
            "sentence has no text",
        ),
        (
            "/segments/0/sentences/0/evidence/start",
            json!(1.0),
            "does not bound",
        ),
        (
            "/segments/0/sentences/0/evidence/rows/0/id",
            json!(0),
            "one-based",
        ),
        (
            "/segments/0/sentences/0/evidence/rows/0/kind",
            json!("edit"),
            "segment ID",
        ),
        (
            "/segments/0/sentences/0/evidence/rows/0/kind",
            json!("cue"),
            "cannot hold",
        ),
        (
            "/segments/0/sentences/0/evidence/rows/0/end",
            json!(2.0001),
            "milliseconds",
        ),
        (
            "/segments/0/sentences/0/evidence/rows/0/text",
            json!(""),
            "no text",
        ),
    ] {
        let mut value = serde_json::to_value(&record).unwrap();
        *value.pointer_mut(pointer).unwrap() = bad;
        let error = parse::<Summary>(&serde_json::to_vec(&value).unwrap()).unwrap_err();
        assert!(error.to_string().contains(problem), "{pointer}: {error}");
    }
    // Saving checks what reading checks, so a saved record always reads back.
    let mut unreadable = record.clone();
    unreadable.source = Source::Generated {
        sha256: None,
        revision: 0,
        edits: "b".repeat(64),
    };
    assert!(show.save(&unreadable, Save::First).is_err());
    assert!(!show.path(Summary::FILE).exists());
    let mut fake = record.clone();
    fake.segments[0].sentences[0].evidence.rows[0].text = "別の文".into();
    assert!(show.save(&fake, Save::First).is_err());
    let mut gap = record.clone();
    gap.segments[0].sentences[0]
        .evidence
        .rows
        .push(record.segments[0].sentences[2].evidence.rows[0].clone());
    gap.segments[0].sentences[0].evidence.end = 9.0;
    assert!(show.save(&gap, Save::First).is_err());
    show.edit(|e| {
        e.segments
            .push(EditSegment::new(segment(30.0, 31.0), "追加"))
    });
    assert!(show.save(&record, Save::First).is_err());
    assert!(!show.path(Summary::FILE).exists());
}

#[test]
fn live_promotion_uses_kept_sound_and_never_guesses_missing_ranges() {
    let mut show = Show::new(true);
    show.generate(&show.run("開始"));
    let record = summary(&show.snapshot());
    show.save(&record, Save::First).unwrap();
    assert_eq!(show.read().seeks[0].unwrap().start, 1.0);
    let mut vod = show.f.staged_from(Origin::Vod, "vod");
    vod.set_map(vec![map(0.0, 4.0, 3.0), map(3.0, 10.0, 20.0)]);
    show.add(&vod);
    let mut excerpt = show.f.staged_from(Origin::Excerpt, "excerpt");
    excerpt.set_map(vec![map(0.0, 1.5, 2.0)]);
    excerpt.set_defect(DefectKind::MissingStart);
    show.add(&excerpt);
    let replacement = vod.version().id;
    indexed(show.f.archive.discard(
        show.id,
        &[record.input],
        Reason::Covered,
        &mut show.f.workspace,
        |item| {
            assert!(item.set_representative(replacement));
            item.live = Some(Live::Settled);
        },
    ));
    let read = show.read();
    assert!(!read.stale);
    assert_eq!(
        read.seeks,
        vec![
            Some(Seek {
                version: excerpt.version().id,
                start: 0.5,
                end: 1.5
            }),
            Some(Seek {
                version: replacement,
                start: 1.0,
                end: 2.0
            }),
            None,
            Some(Seek {
                version: replacement,
                start: 5.0,
                end: 7.0
            }),
        ]
    );
    let mut old = record.clone();
    old.prompt += 1;
    assert!(show.save(&old, Save::Regenerate).is_err());
    assert_eq!(show.read().record, record);
    fs::remove_file(show.path(excerpt.version().file_name())).unwrap();
    assert!(show.read().seeks[0].is_none());
}

#[test]
fn a_non_live_cut_cannot_bridge_a_citation_even_when_both_ends_map() {
    let mut show = Show::new(false);
    show.generate(&show.run("開始"));
    let snapshot = show.snapshot();
    let mut record = summary(&snapshot);
    record.segments[0].sentences[1].evidence = snapshot.passages[0].evidence(1..3).unwrap();
    show.save(&record, Save::First).unwrap();
    let cut = show.f.staged("cut");
    let version = cut.version().id;
    let download = Download {
        version,
        formats: "18".into(),
        size: 3,
        sha256: "f".repeat(64),
        at: NOW,
    };
    let placement = Placement {
        against: record.input,
        length: 60.0,
        equivalent: false,
        map: vec![map(0.0, 0.0, 6.0), map(6.0, 8.0, 52.0)],
    };
    indexed(show.f.archive.add_download(
        show.id,
        &cut,
        &download,
        Some(&placement),
        &[],
        &mut show.f.workspace,
        |_| {},
    ));
    show.audio.push(Audio {
        version,
        length: 58.0,
    });
    indexed(
        show.f
            .archive
            .update_item(show.id, None, &[], &mut show.f.workspace, |item| {
                assert!(item.set_representative(version))
            }),
    );
    assert_eq!(show.read().seeks[1].unwrap().version, record.input);
    indexed(show.f.archive.discard(
        show.id,
        &[record.input],
        Reason::Requested,
        &mut show.f.workspace,
        |_| {},
    ));
    let read = show.read();
    assert!(!read.stale);
    assert_eq!(
        read.seeks,
        vec![
            Some(Seek {
                version,
                start: 2.0,
                end: 3.0
            }),
            None,
            Some(Seek {
                version,
                start: 6.0,
                end: 7.0
            }),
            Some(Seek {
                version,
                start: 10.0,
                end: 12.0
            }),
        ]
    );
    assert_eq!(show.snapshot().passages.len(), 2);
}

#[test]
fn skips_split_ranges_and_unavailable_sound_cannot_be_cited() {
    let mut show = Show::new(false);
    let mut run = show.run("開始");
    run.skipped = vec![segment(6.0, 8.0)];
    show.generate(&run);
    let snapshot = show.snapshot();
    assert_eq!(snapshot.passages.len(), 2);
    let mut record = summary(&snapshot);
    let mut evidence = record.segments[0].sentences[1].evidence.clone();
    evidence
        .rows
        .push(record.segments[1].sentences[0].evidence.rows[0].clone());
    evidence.end = 9.0;
    record.segments[0].sentences[1].evidence = evidence;
    assert!(show.save(&record, Save::First).is_err());
    show.audio[0].length = 13.0;
    assert!(show.save(&summary(&snapshot), Save::First).is_err());
    assert_eq!(show.snapshot().passages[1].rows.len(), 1);
    assert!(
        show.f
            .archive
            .summary_snapshot(show.id, &[], &[])
            .unwrap()
            .is_none()
    );
}

/// A recording whose map only estimates broadcast 11 to 21, settled on a VOD that plays it all.
/// Returns the recording and the VOD.
fn estimated() -> (Show, VersionId, VersionId) {
    let guess = Span {
        estimated: true,
        ..map(10.0, 11.0, 10.0)
    };
    let mut show = Show::with(Some(vec![
        map(0.0, 1.0, 10.0),
        guess,
        map(20.0, 21.0, 40.0),
    ]));
    let recording = show.audio[0].version;
    let mut vod = show.f.staged_from(Origin::Vod, "vod");
    vod.set_map(vec![map(0.0, 0.0, 60.0)]);
    show.add(&vod);
    let vod = vod.version().id;
    show.settle_on(vod);
    (show, recording, vod)
}

fn placed_rows() -> Vec<Segment> {
    [(2.0, 3.0), (8.0, 9.0), (25.0, 26.0), (30.0, 31.0)]
        .into_iter()
        .map(|(start, end)| Segment::new(segment(start, end), "行"))
        .collect()
}

fn starts(show: &Show) -> Vec<Vec<f64>> {
    (passages(&show.snapshot()).into_iter())
        .map(|(_, starts)| starts)
        .collect()
}

fn discard(show: &mut Show, version: VersionId) {
    indexed(show.f.archive.discard(
        show.id,
        &[version],
        Reason::Covered,
        &mut show.f.workspace,
        |_| {},
    ));
}

/// Adds the person's rows on the item's clock.
fn person(show: &mut Show, spans: &[(f64, f64)]) {
    show.edit(|e| {
        (e.segments).extend(
            (spans.iter()).map(|&(start, end)| EditSegment::new(segment(start, end), "行")),
        );
    });
}

const AROUND: [(f64, f64); 4] = [(2.0, 3.0), (8.0, 9.0), (25.0, 26.0), (30.0, 31.0)];

/// The run heard nothing where its input's map only estimates, and a correction only repeats
/// what it heard, while rows the person wrote without a run were heard by the person.
#[test]
fn segments_never_join_where_the_run_did_not_hear() {
    let (mut show, _, _) = estimated();
    show.generate_segments(placed_rows(), Vec::new());
    let split = vec![vec![2.0, 8.0], vec![25.0, 30.0]];
    assert_eq!(starts(&show), split);
    show.edit(|e| (e.segments).push(EditSegment::new(segment(8.0, 9.0), "訂正")));
    assert_eq!(starts(&show), split);
    let (mut show, _, _) = estimated();
    person(&mut show, &AROUND);
    assert_eq!(starts(&show), vec![vec![2.0, 8.0, 25.0, 30.0]]);
}

/// R7 lists unplaced rows last, so only the recording's own clock says where one falls.
#[test]
fn an_unplaced_row_splits_the_rows_around_it_wherever_it_shows() {
    let (mut show, recording, vod) = estimated();
    let guessed = |start, end| TranscriptSpan::new(start, end, Some(recording));
    // The run heard the VOD, so only the unplaced row splits.
    let rows = vec![Segment::new(guessed(14.0, 15.0), "推定")];
    show.generate_from(vod, rows, Vec::new());
    person(&mut show, &AROUND);
    person(&mut show, &[(40.0, 41.0)]);
    let split = vec![vec![2.0, 8.0], vec![25.0, 30.0, 40.0]];
    assert_eq!(starts(&show), split);
    // The person's correction hides the segment and stays unplaced in its place.
    show.edit(|e| (e.segments).push(EditSegment::new(guessed(14.2, 14.8), "推定の訂正")));
    assert_eq!(starts(&show), split);
    // A discarded recording's map still says where its seconds fell.
    discard(&mut show, recording);
    assert_eq!(starts(&show), split);
}

#[test]
fn retrying_an_interrupted_first_save_finishes() {
    for step in [Step::RecordWritten, Step::RecordPublished] {
        let mut show = Show::new(false);
        let record = summary(&show.snapshot());
        show.f.archive.interrupt = Some(step);
        assert!(show.save(&record, Save::First).is_err());
        assert_eq!(
            show.path(Summary::FILE).exists(),
            step == Step::RecordPublished
        );
        show.f.archive.interrupt = None;
        show.save(&record, Save::First).unwrap();
        assert_eq!(show.read().record, record);
    }
}

fn passages(snapshot: &Snapshot) -> Vec<(VersionId, Vec<f64>)> {
    (snapshot.passages.iter())
        .map(|passage| {
            let starts = passage.rows.iter().map(|row| row.start).collect();
            (passage.version, starts)
        })
        .collect()
}

/// A version change starts a passage, and an excerpt inside one breaks it, so no claim plays a
/// version where an excerpt supplies the sound. The representative never plays where an excerpt
/// was kept for its silence, even once that excerpt's file is gone.
#[test]
fn rows_off_cuts_and_excerpt_edges_play_on_a_version_that_holds_them() {
    let mut show = Show::new(true);
    let recording = show.audio[0].version;
    show.generate_segments(
        vec![
            Segment::new(segment(2.0, 3.0), "抜粋"),
            Segment::new(segment(3.0, 4.0), "境目"),
            Segment::new(segment(5.5, 6.5), "切れ目"),
            Segment::new(segment(9.5, 10.0), "後半"),
            Segment::new(segment(12.0, 13.0), "無音の前"),
            Segment::new(segment(13.0, 14.0), "無音"),
            Segment::new(segment(15.0, 16.0), "無音の後"),
            Segment::new(segment(16.0, 17.0), "続き"),
        ],
        Vec::new(),
    );
    let mut vod = show.f.staged_from(Origin::Vod, "vod");
    vod.set_map(vec![map(0.0, 1.0, 5.0), map(5.0, 9.0, 50.0)]);
    show.add(&vod);
    let mut excerpt = show.f.staged_from(Origin::Excerpt, "excerpt");
    excerpt.set_map(vec![map(0.0, 1.5, 2.0)]);
    excerpt.set_defect(DefectKind::MissingStart);
    show.add(&excerpt);
    let mut muted = show.f.staged_from(Origin::Excerpt, "muted");
    muted.set_map(vec![map(0.0, 13.5, 1.0)]);
    muted.set_defect(DefectKind::Silence);
    show.add(&muted);
    let muted = muted.version().file_name().to_owned();
    let (vod, excerpt) = (vod.version().id, excerpt.version().id);
    show.settle_on(vod);
    let snapshot = show.snapshot();
    // Only a silent or different excerpt keeps the representative out.
    let kept = vec![
        (excerpt, vec![2.0]),
        (vod, vec![3.0]),
        (recording, vec![5.5]),
        (vod, vec![9.5, 12.0]),
        (recording, vec![13.0]),
        (vod, vec![15.0, 16.0]),
    ];
    assert_eq!(passages(&snapshot), kept);
    let record = summary(&snapshot);
    show.save(&record, Save::First).unwrap();
    let on = |version, start, end| {
        Some(Seek {
            version,
            start,
            end,
        })
    };
    let mut seeks = vec![
        on(excerpt, 0.5, 1.5),
        on(vod, 2.0, 3.0),
        on(recording, 4.5, 5.5),
        on(vod, 5.5, 6.0),
        on(vod, 8.0, 9.0),
        on(recording, 12.0, 13.0),
        on(vod, 11.0, 12.0),
        on(vod, 12.0, 13.0),
    ];
    assert_eq!(show.read().seeks, seeks);
    indexed(show.f.archive.discard(
        show.id,
        &[recording],
        Reason::Covered,
        &mut show.f.workspace,
        |_| {},
    ));
    seeks[2] = None;
    seeks[5] = None;
    assert_eq!(show.read().seeks, seeks);
    fs::remove_file(show.path(&muted)).unwrap();
    assert_eq!(show.read().seeks, seeks);
    let kept: Vec<_> = (kept.into_iter())
        .filter(|(version, _)| *version != recording)
        .collect();
    assert_eq!(passages(&show.snapshot()), kept);
}

/// Maps keep unrounded seconds while rows keep whole milliseconds, and a map's neighbouring
/// spans that continue each other hold a row across their boundary.
#[test]
fn rows_at_unrounded_and_joined_map_edges_still_play() {
    let mut show = Show::with(Some(vec![
        map(0.0, 1.0004, 30.0),
        map(30.0, 31.0004, 30.0),
        // After a cut, a stretch whose edges fall between milliseconds on both clocks.
        map(60.0004, 71.0006, 10.0),
    ]));
    show.audio[0].length = 80.0;
    let recording = show.audio[0].version;
    let own = |start, end| TranscriptSpan::new(start, end, Some(recording));
    show.generate_segments(
        vec![
            Segment::new(own(0.0, 1.0), "冒頭"),
            Segment::new(own(29.0, 31.0), "境目"),
            Segment::new(own(60.0, 61.0), "切れ目の後"),
        ],
        Vec::new(),
    );
    let snapshot = show.snapshot();
    assert_eq!(
        passages(&snapshot),
        vec![(recording, vec![1.0, 30.0]), (recording, vec![71.0])]
    );
    show.save(&summary(&snapshot), Save::First).unwrap();
    let seeks = show.read().seeks;
    assert!(seeks.iter().all(|seek| seek.unwrap().version == recording));
    let seek = seeks[0].unwrap();
    assert_eq!((seek.start, seek.end), (0.0, 0.9996));
    // 71.000 was rounded from 71.0002, which fell inside the stretch starting at 71.0006.
    let seek = seeks[2].unwrap();
    assert!((seek.start - 60.0004).abs() < 1e-9 && (seek.end - 60.9998).abs() < 1e-9);
}

#[test]
fn rows_never_join_across_a_cut_in_their_own_clock() {
    let mut show = Show::with(Some(vec![map(0.0, 1.0, 10.0), map(10.0, 21.0, 50.0)]));
    let recording = show.audio[0].version;
    let own = |start, end| TranscriptSpan::new(start, end, Some(recording));
    show.generate_segments(
        vec![
            Segment::new(own(8.0, 9.0), "前"),
            // One millisecond at the cut falls after it, never across it.
            Segment::new(own(10.0, 10.001), "あ"),
            Segment::new(own(11.0, 12.0), "後"),
            Segment::new(own(12.0, 13.0), "続き"),
        ],
        Vec::new(),
    );
    let mut vod = show.f.staged_from(Origin::Vod, "vod");
    vod.set_map(vec![map(0.0, 0.0, 60.0)]);
    show.add(&vod);
    let vod = vod.version().id;
    show.settle_on(vod);
    assert_eq!(
        passages(&show.snapshot()),
        vec![(vod, vec![9.0]), (vod, vec![21.0, 22.0, 23.0])]
    );
}

#[test]
fn a_skip_the_map_only_estimates_splits_rows_and_one_nothing_places_keeps_all_apart() {
    let (mut show, recording, vod) = estimated();
    person(&mut show, &AROUND);
    // The run heard the VOD, so only the skip splits.
    show.generate_from(
        vod,
        Vec::new(),
        vec![TranscriptSpan::new(14.0, 15.0, Some(recording))],
    );
    assert_eq!(starts(&show), vec![vec![2.0, 8.0], vec![25.0, 30.0]]);
    // Nothing measures where a version without a map falls.
    let stranger = show.f.staged_from(Origin::Vod, "stranger");
    show.add(&stranger);
    let stranger = stranger.version().id;
    show.generate_from(
        vod,
        Vec::new(),
        vec![TranscriptSpan::new(14.0, 15.0, Some(stranger))],
    );
    assert_eq!(
        starts(&show),
        vec![vec![2.0], vec![8.0], vec![25.0], vec![30.0]]
    );
}

#[path = "summary_replaced.rs"]
mod replaced;

#[path = "summary_timeline.rs"]
mod timeline;
