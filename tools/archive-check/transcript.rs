use super::*;
use archive::{
    EditSegment, GeneratedTranscript, Segment, SpeechModel, TranscriptEdits, TranscriptSpan,
};

pub(super) const STEPS: &[Step] = &[
    Step::RevisionWritten,
    Step::RevisionPublished,
    Step::RecordWritten,
    Step::RecordPublished,
];

fn run(item: ItemId, input: VersionId, text: &str) -> GeneratedTranscript {
    let model = SpeechModel {
        name: "synthetic".into(),
        version: 1,
    };
    let mut run = GeneratedTranscript::new(
        item,
        model,
        input,
        Timestamp::UNIX_EPOCH,
        Timestamp::UNIX_EPOCH,
    );
    run.segments = vec![Segment::new(TranscriptSpan::new(1.0, 2.0, None), text)];
    run
}

pub(super) fn save(a: &mut Archive, w: &mut Workspace, op: &str) -> Result {
    let (&item, entry) = a.catalog().items.iter().next().ok_or("missing item")?;
    let input = entry.record.versions()[0].id;
    match op {
        "generated" => indexed(a.save_generated_transcript(&run(item, input, "second"), w)?),
        "edits" => {
            let mut draft = a.read_transcript(item)?.edits.ok_or("missing edits")?;
            draft.segments[0].text = "second".into();
            indexed(a.save_transcript_edits(draft, Timestamp::from_second(600)?, w)?)
        }
        _ => Err("unknown transcript operation".into()),
    }
}

/// Kills a writer at each step of a generated transcript's replacement and of an edit that keeps
/// the replaced record, and checks that each file holds one complete record and that a retry
/// finishes.
pub(super) fn check() -> Result {
    let mut kills = 0;
    for op in ["generated", "edits"] {
        for &step in STEPS {
            if op == "generated" && matches!(step, Step::RevisionWritten | Step::RevisionPublished)
            {
                continue;
            }
            let temp = tempfile::tempdir()?;
            let root = temp.path().join("archive");
            let path = temp.path().join("workspace.db");
            let mut a = Archive::create(&root)?;
            let mut w = Workspace::open(&path)?;
            let channel = Channel::new("Publisher", vec![]);
            indexed(a.create_channel(&channel, &mut w)?)?;
            let media = a.stage_media(MediaKind::Audio, Origin::Download)?;
            fs::write(media.path(), b"payload")?;
            let input = media.version().id;
            let item = Item::new("Broadcast", None);
            let id = item.id();
            indexed(a.create_item(channel.id(), &item, Some(&media), &[], &mut w)?)?;
            indexed(a.save_generated_transcript(&run(id, input, "first"), &mut w)?)?;
            let mut draft = TranscriptEdits::new(id);
            draft.segments = vec![EditSegment::new(
                TranscriptSpan::new(1.0, 2.0, None),
                "first",
            )];
            indexed(a.save_transcript_edits(draft, Timestamp::UNIX_EPOCH, &mut w)?)?;
            let dir = root.join(&a.catalog().items[&id].folder);
            let old = fs::read(dir.join("transcript.json"))?;
            drop((a, w));

            kill_at("transcript-write", &root, &path, op, step)?;
            kills += 1;
            let mut a = Archive::open(&root)?;
            let mut w = Workspace::open(&path)?;
            a.reindex(&mut w)?;
            for retry in [false, true] {
                if retry {
                    save(&mut a, &mut w, op)?;
                    drop(a);
                    a = Archive::open(&root)?;
                    a.reindex(&mut w)?;
                }
                let committed = retry || step == Step::RecordPublished;
                if !a.catalog().problems.is_empty() {
                    return Err(format!("{op} at {step:?}: {:?}", a.catalog().problems).into());
                }
                let transcript = a.read_transcript(id)?;
                let generated = transcript.generated.ok_or("missing generated transcript")?;
                let edits = transcript.edits.ok_or("missing edits")?;
                let text = |done: bool| if done { "second" } else { "first" };
                let cached = w.transcript(id)?.ok_or("missing cached transcript")?;
                let edited = committed && op == "edits";
                if generated.segments[0].text != text(committed && op == "generated")
                    || edits.segments[0].text != text(edited)
                    || edits.revision() != if edited { 2 } else { 1 }
                    || cached.generated.as_ref() != Some(&generated.segments)
                    || cached.edits != edits.segments
                {
                    return Err(format!("{op} at {step:?} left a mixed transcript").into());
                }
                let history = dir.join("history/transcript");
                if edited
                    && (fs::read(history.join("000001.json"))? != old
                        || history.join("000002.json").exists())
                {
                    return Err(format!("{op} at {step:?} kept the wrong history").into());
                }
            }
        }
    }
    println!("transcripts: {kills} interrupted saves retried");
    Ok(())
}
