//! Transcription runs on the analysis lane that song detection shares. The Workspace holds
//! what waits; this holds what Downloads shows. Only a completed run reaches the Archive.
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fermata_core::archive::{
    GeneratedTranscript, Item, ItemId, Segment, SpeechModel, TranscriptSpan, Version, VersionId,
};
use fermata_core::diagnostics::{
    DetectionFailure as Failure, DetectionOutcome as Outcome, Event, Transcript,
};
use fermata_core::import::Cancel;
use fermata_core::index::{AudioInput, TranscriptRequest, Workspace};
use fermata_core::music::detection::{Range, rest};
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;

use super::Speech;
use crate::media::{Library, lock};
use crate::tools::bundled_folder;

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum TranscriptStage {
    Queued,
    /// Waits for the speech model, which downloads unless it waits to retry.
    Model {
        retrying: bool,
        percent: Option<u8>,
    },
    Preparing,
    /// `total` counts the seconds to transcribe, without skipped singing.
    Running {
        seconds: f64,
        total: Option<f64>,
    },
    Done {
        segments: u32,
    },
    Failed {
        failure: Failure,
    },
    Cancelled,
}

/// The running run and the last ended ones, for Downloads.
#[derive(Default)]
pub struct Jobs {
    active: Option<(ItemId, Cancel, TranscriptStage)>,
    ended: VecDeque<(ItemId, TranscriptStage)>,
}

impl Jobs {
    pub fn stage(&self, item: ItemId) -> Option<&TranscriptStage> {
        let active = self.active.as_ref().filter(|(id, ..)| *id == item);
        active.map(|(.., stage)| stage)
    }

    pub fn ended(&self) -> impl Iterator<Item = &(ItemId, TranscriptStage)> {
        self.ended.iter()
    }

    /// Spends the item's request, so neither quitting nor relaunching runs it again.
    pub fn cancel(
        &mut self,
        workspace: &mut Workspace,
        item: ItemId,
    ) -> fermata_core::index::Result<()> {
        if workspace.end_transcript(item)? {
            match &self.active {
                Some((id, cancel, _)) if *id == item => cancel.cancel(),
                _ => self.remember(item, TranscriptStage::Cancelled),
            }
        }
        Ok(())
    }

    /// Forgets how the runs of `items` ended.
    pub fn dismiss(&mut self, items: &[ItemId]) {
        self.ended.retain(|(id, _)| !items.contains(id));
    }

    fn remember(&mut self, item: ItemId, stage: TranscriptStage) {
        self.ended.retain(|(id, _)| *id != item);
        self.ended.push_front((item, stage));
        self.ended.truncate(20);
    }
}

/// What a request waits for, for Downloads.
pub(crate) fn waiting(speech: &Speech) -> TranscriptStage {
    if speech.ready() {
        TranscriptStage::Queued
    } else {
        TranscriptStage::Model {
            retrying: speech.retrying(),
            percent: speech.transfer.percent(),
        }
    }
}

/// The first request that can run, manual first, then oldest first, once `ready` says the
/// model is. `singing` picks the items whose song detection is due or running.
pub(crate) fn next(
    library: &Library,
    ready: impl FnOnce() -> bool,
    singing: impl FnOnce(&[ItemId]) -> HashSet<ItemId>,
) -> Option<TranscriptRequest> {
    if !library.connected() {
        return None;
    }
    let pending = {
        let mut workspace = lock(&library.workspace);
        // No run is active here, so an interrupted automatic run drops with the waiting ones.
        workspace.prune_transcripts().ok()?;
        workspace.pending_transcripts().ok()?
    };
    if pending.is_empty() || !ready() {
        return None;
    }
    let items: Vec<_> = pending.iter().map(|request| request.item).collect();
    let singing = singing(&items);
    pending
        .into_iter()
        .find(|r| !singing.contains(&r.item) && library.may_analyze(r.item, r.manual))
}

/// The recognizer behind a run, which tests replace.
pub(crate) trait Engine {
    /// Sets `model` once the installed model opens. Reports seconds transcribed and how long
    /// the last chunk took.
    fn transcribe(
        &self,
        input: &Input,
        cancel: &Cancel,
        model: &mut Option<SpeechModel>,
        progress: &mut dyn FnMut(f64, Duration),
    ) -> Result<Vec<Segment>, Failure>;
}

impl Engine for Speech {
    fn transcribe(
        &self,
        input: &Input,
        cancel: &Cancel,
        model: &mut Option<SpeechModel>,
        progress: &mut dyn FnMut(f64, Duration),
    ) -> Result<Vec<Segment>, Failure> {
        let opened = self.open().map_err(|_| Failure::Package)?;
        *model = Some(SpeechModel {
            name: opened.model.clone(),
            version: opened.version,
        });
        let mut recognizer = opened.recognizer().map_err(|_| Failure::Model)?;
        let tools = bundled_folder();
        let skipped = &input.skipped;
        (recognizer.transcribe(
            &tools,
            &input.file,
            input.version,
            skipped,
            cancel,
            progress,
        ))
        .map_err(|error| match error {
            fermata_core::speech::Error::Model => Failure::Model,
            _ => Failure::Decode,
        })
    }
}

/// The representative's file, in its own seconds, without the skipped singing.
pub(crate) struct Input {
    pub file: PathBuf,
    pub version: VersionId,
    pub skipped: Vec<Range>,
    /// The detector model version whose analysis set `skipped`.
    singing: Option<u32>,
    /// Seconds of the file, when known.
    length: Option<f64>,
}

pub(crate) struct Run {
    item: ItemId,
    input: Result<Input, Failure>,
    cancel: Cancel,
    event: Transcript,
}

impl Run {
    /// Marks the request running. `None` when it was cancelled or replaced meanwhile.
    pub fn claim(library: &Library, request: TranscriptRequest, stop: &Cancel) -> Option<Self> {
        let item = request.item;
        let (input, cancel) = {
            let archive = lock(&library.archive);
            let mut jobs = lock(&library.transcription);
            let mut workspace = lock(&library.workspace);
            if !workspace.claim_transcript(request).ok()? {
                return None;
            }
            let cancel = stop.child();
            jobs.active = Some((item, cancel.clone(), TranscriptStage::Preparing));
            let input = (|| {
                let entry = archive.catalog().items.get(&item);
                let entry = entry.ok_or(Failure::MissingMedia)?;
                let version = entry.record.representative().ok_or(Failure::MissingMedia)?;
                if entry.missing.contains(&version.id) {
                    return Err(Failure::MissingMedia);
                }
                let (singing, skipped) =
                    skips(&workspace, &entry.record, version).map_err(|_| Failure::Storage)?;
                Ok((
                    archive.root().join(&entry.folder),
                    version.clone(),
                    singing,
                    skipped,
                ))
            })();
            (input, cancel)
        };
        // Probes the file outside the locks.
        let input = input.map(|(folder, version, singing, skipped)| Input {
            file: folder.join(version.file_name()),
            length: crate::promotion::length(library, &folder, &version),
            version: version.id,
            skipped,
            singing,
        });
        let version = input.as_ref().ok().map(|input| input.version);
        Some(Self {
            item,
            input,
            cancel,
            event: Transcript {
                item,
                manual: request.manual,
                input: version,
                model_version: None,
                start: Timestamp::now(),
                duration_ms: 0,
                paused_ms: 0,
                audio_seconds: 0.0,
                skipped_seconds: 0.0,
                segments: 0,
                outcome: Outcome::Cancelled,
            },
        })
    }

    /// Yields as long as each chunk took while `writing`.
    pub fn execute(mut self, library: &Library, engine: &impl Engine, writing: impl Fn() -> bool) {
        let timer = Instant::now();
        let mut model = None;
        let result = match &self.input {
            Ok(input) => {
                let skipped: f64 = input.skipped.iter().map(|r| r.end - r.start).sum();
                self.event.skipped_seconds = skipped;
                let total = input.length.map(|length| (length - skipped).max(0.0));
                let event = &mut self.event;
                let cancel = &self.cancel;
                engine.transcribe(input, cancel, &mut model, &mut |seconds, busy| {
                    event.audio_seconds = seconds;
                    if let Some((.., stage)) = &mut lock(&library.transcription).active {
                        *stage = TranscriptStage::Running { seconds, total };
                    }
                    if writing() {
                        event.paused_ms += rest(busy, cancel).as_millis() as u64;
                    }
                })
            }
            Err(failure) => Err(*failure),
        };
        self.event.model_version = model.as_ref().map(|model| model.version);
        let result = result.and_then(|segments| {
            let model = model.ok_or(Failure::Package)?;
            let input = self.input.as_ref().map_err(|failure| *failure)?;
            let mut record = GeneratedTranscript::new(
                self.item,
                model,
                input.version,
                self.event.start,
                Timestamp::now(),
            );
            record.singing = input.singing;
            record.skipped = (input.skipped.iter())
                .map(|range| TranscriptSpan::new(range.start, range.end, Some(input.version)))
                .collect();
            record.segments = segments;
            Ok(record)
        });
        self.finish(library, result, timer, crate::language::jobs::ACCEPTED);
    }

    /// Serializes cancellation and publication. Cancelling spent the request under the same
    /// lock. Quitting cancels without spending it, so the next launch starts over.
    fn finish(
        mut self,
        library: &Library,
        result: Result<GeneratedTranscript, Failure>,
        timer: Instant,
        summaries_accepted: bool,
    ) {
        {
            let mut archive = lock(&library.archive);
            let mut jobs = lock(&library.transcription);
            let mut workspace = lock(&library.workspace);
            jobs.active = None;
            if !self.cancel.is_cancelled() {
                let saved = result.and_then(|mut record| {
                    let entry = archive.catalog().items.get(&self.item);
                    place(&entry.ok_or(Failure::MissingMedia)?.record, &mut record);
                    self.event.segments = record.segments.len();
                    (archive.save_generated_transcript(&record, &mut workspace))
                        .map_err(|_| Failure::Storage)
                });
                let _ = workspace.end_transcript(self.item);
                self.event.outcome = match saved {
                    Ok(_) => {
                        if summaries_accepted && let Some(input) = self.event.input {
                            let _ = workspace.summary_due(&archive, self.item, input);
                        }
                        Outcome::Done
                    }
                    Err(failure) => Outcome::Failed { failure },
                };
            }
            let stage = match self.event.outcome {
                Outcome::Done => TranscriptStage::Done {
                    segments: self.event.segments as u32,
                },
                Outcome::Failed { failure } => TranscriptStage::Failed { failure },
                Outcome::Cancelled => TranscriptStage::Cancelled,
            };
            jobs.remember(self.item, stage);
        }
        self.event.duration_ms = timer.elapsed().as_millis() as u64;
        crate::diagnostics::emit(Event::Transcript(self.event));
    }
}

/// Moves times onto the item's clock where the version's map now places them.
fn place(item: &Item, record: &mut GeneratedTranscript) {
    let input = record.input;
    let placed =
        |span: TranscriptSpan| TranscriptSpan::on_version(item, input, span.start(), span.end());
    for span in &mut record.skipped {
        *span = placed(*span);
    }
    for segment in &mut record.segments {
        *segment = Segment::new(placed(segment.span()), std::mem::take(&mut segment.text));
    }
    record.segments.sort_by(|a, b| {
        let key = |s: &Segment| (s.span().version().is_some(), s.span().start());
        let (a, b) = (key(a), key(b));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
}

/// The input's saved singing analysis, else another version's placed through the clock maps.
fn skips(
    workspace: &Workspace,
    item: &Item,
    input: &Version,
) -> fermata_core::index::Result<(Option<u32>, Vec<Range>)> {
    if let Some(result) = workspace.audio_result(&AudioInput::Local(input.id), None)? {
        return Ok((Some(result.model_version), result.audio.spans));
    }
    for other in item.versions().iter().filter(|other| other.id != input.id) {
        if let Some(result) = workspace.audio_result(&AudioInput::Local(other.id), None)? {
            let ranges = mapped(&result.audio.spans, item, other, input);
            if !ranges.is_empty() {
                return Ok((Some(result.model_version), ranges));
            }
        }
    }
    Ok((None, Vec::new()))
}

/// `spans` of `source` in `target`'s own seconds, through measured map pieces only, so a cut
/// in either version splits a span.
fn mapped(spans: &[Range], item: &Item, source: &Version, target: &Version) -> Vec<Range> {
    use fermata_core::archive::Clock;
    let (Clock::Mapped(from), Clock::Mapped(to)) = (item.clock_map(source), item.clock_map(target))
    else {
        return Vec::new();
    };
    let mut ranges = Vec::new();
    for range in spans {
        for piece in from.iter().filter(|piece| !piece.estimated) {
            let start = piece.broadcast + (range.start - piece.at).max(0.0);
            let end = piece.broadcast + (range.end - piece.at).min(piece.length);
            if start >= end {
                continue;
            }
            for (index, onto) in to.iter().enumerate().filter(|(_, onto)| !onto.estimated) {
                let start = onto.at + (start - onto.broadcast).max(0.0);
                let end = onto.at + (end - onto.broadcast).min(onto.length);
                if (start * 1000.0).round() < (end * 1000.0).round() {
                    ranges.push((index, Range { start, end }));
                }
            }
        }
    }
    ranges.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
    // Overlaps merge within one piece of the target, so a span never crosses its cut.
    let mut merged: Vec<(usize, Range)> = Vec::with_capacity(ranges.len());
    for (index, range) in ranges {
        match merged.last_mut() {
            Some((last, kept)) if *last == index && range.start <= kept.end => {
                kept.end = kept.end.max(range.end);
            }
            _ => merged.push((index, range)),
        }
    }
    merged.into_iter().map(|(_, range)| range).collect()
}
