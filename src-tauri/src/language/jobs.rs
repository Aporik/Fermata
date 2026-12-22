//! Only requests survive a restart. Snapshot and publish under the Archive lock,
//! with media probes, model verification and both passes outside it.
#[cfg(test)]
#[path = "jobs_tests.rs"]
pub(super) mod tests;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::music::setlists;
use fermata_core::archive::{
    Archive, ItemId,
    summary::{self, Audio, Save, Summary},
};
use fermata_core::diagnostics::{
    self, DetectionFailure as Failure, DetectionOutcome as Outcome, Event, LanguageApi,
    RuntimeOutcome,
};
use fermata_core::import::{Cancel, StreamKind};
use fermata_core::index::{SummaryRequest, Workspace};
use fermata_core::language::{Error, Gemma, Model};
use fermata_core::music::On;
use fermata_core::music::detection::rest;
use fermata_core::summaries::{self, Broadcast, Progress, Rejections};
use serde::Serialize;
use specta::Type;

use super::Runtime;
use super::api::{ApiProblem, Session};
use super::choice::{Engine, Stopped};
use crate::media::{Library, lock};

/// Flip only after the R8 heat, playback and capture checks.
pub(crate) const ACCEPTED: bool = false;

type Generated = (Summary, summary::Snapshot);

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum SummaryStage {
    Queued,
    Model {
        retrying: bool,
        percent: Option<u8>,
    },
    Preparing,
    // Pass 1 finished `done` of `total` segments.
    Segments {
        done: u32,
        total: u32,
    },
    Overview,
    Done {
        sentences: u32,
    },
    Failed {
        failure: Failure,
        /// What the person can fix when a service was the cause.
        problem: Option<ApiProblem>,
    },
    Cancelled,
}

#[derive(Default)]
pub struct Jobs {
    active: Option<(SummaryRequest, Cancel, SummaryStage)>,
    pub(super) ended: VecDeque<(SummaryRequest, SummaryStage)>,
}

impl Jobs {
    pub(super) fn stage(&self, request: &SummaryRequest) -> Option<SummaryStage> {
        self.active
            .as_ref()
            .filter(|(r, ..)| r == request)
            .map(|(.., stage)| stage.clone())
    }

    /// Forgets how the runs of `items` ended.
    pub(super) fn dismiss(&mut self, items: &[ItemId]) {
        self.ended.retain(|(r, _)| !items.contains(&r.item));
    }

    fn remember(&mut self, request: SummaryRequest, stage: SummaryStage) {
        self.ended.retain(|(r, _)| r.item != request.item);
        self.ended.push_front((request, stage));
        self.ended.truncate(20);
    }

    pub(super) fn cancel(
        &mut self,
        workspace: &mut Workspace,
        item: ItemId,
    ) -> fermata_core::index::Result<()> {
        if let Some(request) = workspace.end_summary(item)? {
            if let Some((active, cancel, _)) = &self.active
                && *active == request
            {
                cancel.cancel();
            } else {
                self.remember(request, SummaryStage::Cancelled);
            }
        }
        Ok(())
    }
}

/// `crowded` keeps automatic requests waiting while the translator needs what they would take.
pub(crate) fn next(
    library: &Library,
    crowded: bool,
    ready: impl FnOnce() -> bool,
) -> Option<SummaryRequest> {
    if !library.connected() {
        return None;
    }
    let mut pending = lock(&library.workspace).queued_summaries().ok()?;
    pending.retain(|request| request.manual || !crowded);
    if pending.is_empty() {
        return None;
    }
    // Manual requests also wait until the item is ready. A request whose item left the Archive
    // stays until the item returns, as its claim would not spend it.
    let request = pending.into_iter().find(|r| {
        let archive = lock(&library.archive);
        let entry = archive.catalog().items.get(&r.item);
        entry.is_some_and(|entry| {
            (lock(&library.workspace).analysis_ready(&entry.record)).unwrap_or(false)
        })
    })?;
    ready().then_some(request)
}

pub(super) fn audio(library: &Library, item: ItemId, cancel: &Cancel) -> Vec<Audio> {
    let Ok(importer) = &library.importer else {
        return vec![];
    };
    let files: Vec<_> = {
        let archive = lock(&library.archive);
        let Some(entry) = archive.catalog().items.get(&item) else {
            return vec![];
        };
        let folder = archive.root().join(&entry.folder);
        entry
            .record
            .versions()
            .iter()
            .filter(|v| !entry.missing.contains(&v.id))
            .map(|v| (v.id, folder.join(v.file_name())))
            .collect()
    };
    files
        .into_iter()
        .take_while(|_| !cancel.is_cancelled())
        .filter_map(|(version, path)| {
            let probe = importer.tool().probe(&path).ok()?;
            let length = probe.duration?.as_secs_f64();
            probe
                .streams
                .iter()
                .any(|s| s.kind == StreamKind::Audio)
                .then_some(Audio { version, length })
        })
        .collect()
}

/// The item's title and its channel's name as they stand now.
pub(super) fn names(archive: &Archive, item: ItemId) -> Option<(String, String)> {
    let catalog = archive.catalog();
    let entry = catalog.items.get(&item)?;
    let channel = catalog.channels.get(&entry.owner);
    Some((
        entry.record.title.clone(),
        channel.map_or_else(String::new, |channel| channel.record.name.clone()),
    ))
}

/// A model's name as records keep it. A local server without an alias reports the path of its
/// file, whose folders can hold the person's name.
fn recorded(model: &str) -> &str {
    let drive = matches!(model.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic());
    let path = drive
        || model.starts_with(['/', '.', '~'])
        || model.contains('\\')
        || model.to_ascii_lowercase().ends_with(".gguf");
    if !path {
        return model;
    }
    let mut segments = model.rsplit(['/', '\\']);
    (segments.find(|segment| !segment.trim().is_empty())).unwrap_or("model")
}

pub(crate) struct Run {
    request: SummaryRequest,
    cancel: Cancel,
    event: diagnostics::Summary,
    start: Instant,
}

impl Run {
    pub fn claim(library: &Library, request: SummaryRequest, stop: &Cancel) -> Option<Self> {
        let item = request.item;
        let archive = lock(&library.archive);
        let entry = archive.catalog().items.get(&item)?;
        let mut jobs = lock(&library.summaries);
        let mut workspace = lock(&library.workspace);
        if !workspace.analysis_ready(&entry.record).ok()?
            || !workspace.claim_summary(request).ok()?
        {
            return None;
        }
        drop(workspace);
        let cancel = stop.child();
        jobs.active = Some((request, cancel.clone(), SummaryStage::Preparing));
        Some(Self {
            request,
            cancel,
            start: Instant::now(),
            event: diagnostics::Summary {
                item,
                manual: request.manual,
                input: entry.record.representative().map(|v| v.id),
                model_version: None,
                prompt_version: summaries::PROMPT_VERSION,
                duration_ms: 0,
                paused_ms: 0,
                segments: 0,
                accepted: 0,
                rejected: 0,
                rejections: Rejections::default(),
                duplicates: 0,
                near_duplicates: 0,
                filler: 0,
                omitted: 0,
                outcome: Outcome::Cancelled,
            },
        })
    }

    pub fn execute(
        mut self,
        library: &Library,
        open: impl FnOnce(&Cancel) -> Result<Engine, Stopped>,
        writing: impl Fn() -> bool,
    ) {
        let result = self.generate(library, open, writing);
        let sound = if result.is_ok() {
            audio(library, self.request.item, &self.cancel)
        } else {
            vec![]
        };
        self.finish(library, result, &sound);
    }

    fn generate(
        &mut self,
        library: &Library,
        open: impl FnOnce(&Cancel) -> Result<Engine, Stopped>,
        writing: impl Fn() -> bool,
    ) -> Result<Generated, Stopped> {
        let item = self.request.item;
        let sound = audio(library, item, &self.cancel);
        let played =
            setlists::played(library, item, On::Item, None).map_err(|_| Failure::Storage)?;
        let (snapshot, title, channel) = {
            let archive = lock(&library.archive);
            let (title, channel) = names(&archive, item).ok_or(Failure::MissingMedia)?;
            let tracks = played
                .talk_tracks(&archive, &lock(&library.workspace), &library.songs)
                .map_err(|_| Failure::Storage)?;
            let snapshot = archive
                .summary_snapshot(item, &sound, &tracks)
                .map_err(|_| Failure::Storage)?
                .ok_or(Failure::MissingMedia)?;
            (snapshot, title, channel)
        };
        let broadcast = Broadcast {
            title: &title,
            channel: &channel,
        };
        self.event.input = Some(snapshot.input);
        let (complete, model, runtime, decoding) = match open(&self.cancel)? {
            Engine::Local { opened, runtime } => {
                let model = summary::Model::Local {
                    id: opened.id.into(),
                    version: opened.version,
                    sha256: opened.sha256.into(),
                };
                self.event.model_version = Some(opened.version);
                let done = self.on_this_pc(
                    library,
                    &runtime,
                    &opened.gguf,
                    &snapshot,
                    broadcast,
                    writing,
                )?;
                let runtime = summary::Runtime::Local {
                    tag: super::tag(),
                    device: done.device,
                };
                (done.value, model, runtime, summaries::DECODING)
            }
            Engine::Api(mut session) => {
                let complete =
                    self.through_api(library, &mut session, &snapshot, broadcast, writing)?;
                let model = summary::Model::Api {
                    id: recorded(session.model()).into(),
                };
                let runtime = summary::Runtime::Api {
                    service: session.host().into(),
                };
                (complete, model, runtime, session.decoding())
            }
        };
        let record = Summary::new(
            &complete.snapshot,
            model,
            summaries::PROMPT_VERSION,
            decoding,
            runtime,
            jiff::Timestamp::now(),
            complete.content,
        );
        Ok((record, complete.snapshot))
    }

    fn on_this_pc(
        &mut self,
        library: &Library,
        runtime: &Runtime,
        gguf: &std::path::Path,
        snapshot: &summary::Snapshot,
        broadcast: Broadcast<'_>,
        writing: impl Fn() -> bool,
    ) -> Result<super::Done<summaries::Complete>, Failure> {
        let cancel = self.cancel.clone();
        let job = |session: &mut super::Session<'_>, paused: &mut Duration| {
            let decoding = summaries::DECODING;
            let mut model = Gemma(session);
            self.write(
                library, &mut model, &decoding, snapshot, broadcast, &writing, paused,
            )
        };
        runtime
            .run(gguf, summaries::CONTEXT_TOKENS, &cancel, job)
            .map_err(|_| Failure::Model)
    }

    /// Never falls back to a model on this PC, which the person did not choose.
    fn through_api(
        &mut self,
        library: &Library,
        session: &mut Session,
        snapshot: &summary::Snapshot,
        broadcast: Broadcast<'_>,
        writing: impl Fn() -> bool,
    ) -> Result<summaries::Complete, Stopped> {
        let start = Instant::now();
        let mut paused = Duration::ZERO;
        let decoding = session.decoding();
        let result = self.write(
            library,
            session,
            &decoding,
            snapshot,
            broadcast,
            &writing,
            &mut paused,
        );
        crate::diagnostics::emit(Event::LanguageApi(LanguageApi {
            check: false,
            requests: session.requests(),
            duration_ms: start.elapsed().saturating_sub(paused).as_millis() as u64,
            outcome: RuntimeOutcome::of(&result),
        }));
        result.map_err(Stopped::by_api)
    }

    /// Both passes on one model. A CPU rerun starts over.
    #[expect(clippy::too_many_arguments, reason = "one run's inputs, read once")]
    fn write(
        &mut self,
        library: &Library,
        model: &mut impl Model,
        decoding: &summary::Decoding,
        snapshot: &summary::Snapshot,
        broadcast: Broadcast<'_>,
        writing: &impl Fn() -> bool,
        paused: &mut Duration,
    ) -> Result<summaries::Complete, Error> {
        let (event, cancel) = (&mut self.event, &self.cancel);
        let stage = |next| {
            if let Some((.., stage)) = &mut lock(&library.summaries).active {
                *stage = next;
            }
        };
        // A CPU rerun discards counts and results from Vulkan, but not time spent.
        event.segments = 0;
        event.accepted = 0;
        event.rejected = 0;
        event.rejections = Rejections::default();
        event.duplicates = 0;
        event.near_duplicates = 0;
        event.filler = 0;
        event.omitted = 0;
        let mut total = 0;
        stage(SummaryStage::Preparing);
        let mut request = Instant::now();
        summaries::generate(snapshot, broadcast, decoding, model, |progress| {
            match progress {
                Progress::Planned(segments) => {
                    total = segments as u32;
                    stage(SummaryStage::Segments { done: 0, total });
                    return;
                }
                // A retry is another request.
                Progress::Rejected(rejections) => {
                    event.rejected += rejections.total();
                    event.rejections += rejections;
                }
                Progress::Segment {
                    sentences,
                    duplicates,
                    near_duplicates,
                    filler,
                } => {
                    event.segments += 1;
                    event.accepted += sentences;
                    event.duplicates += duplicates;
                    event.near_duplicates += near_duplicates;
                    event.filler += filler;
                    stage(SummaryStage::Segments {
                        done: (event.segments + event.omitted) as u32,
                        total,
                    });
                }
                // Its second reply already counted as a request.
                Progress::Omitted => {
                    event.omitted += 1;
                    stage(SummaryStage::Segments {
                        done: (event.segments + event.omitted) as u32,
                        total,
                    });
                    return;
                }
                Progress::Overview => {
                    stage(SummaryStage::Overview);
                    return;
                }
                Progress::Batch => {}
            }
            if writing() {
                let duration = rest(request.elapsed(), cancel);
                *paused += duration;
                event.paused_ms += duration.as_millis() as u64;
            }
            request = Instant::now();
        })
    }

    fn finish(mut self, library: &Library, result: Result<Generated, Stopped>, sound: &[Audio]) {
        let result = result.and_then(|generated| {
            let played = setlists::played(library, self.request.item, On::Item, None)
                .map_err(|_| Failure::Storage)?;
            Ok((generated, played))
        });
        {
            let mut archive = lock(&library.archive);
            let mut jobs = lock(&library.summaries);
            jobs.active = None;
            let mut stage = SummaryStage::Cancelled;
            // A user cancel spends the request under this same lock. Quit leaves it running.
            if !self.cancel.is_cancelled() {
                let saved = result.and_then(|((record, frozen), played)| {
                    let mode = if self.request.manual && self.request.regenerate {
                        Save::Regenerate
                    } else {
                        Save::First
                    };
                    let workspace = lock(&library.workspace);
                    let tracks = played
                        .talk_tracks(&archive, &workspace, &library.songs)
                        .map_err(|_| Failure::Storage)?;
                    archive
                        .save_summary(&record, &frozen, mode, sound, &tracks)
                        .map_err(|_| Failure::Storage)?;
                    Ok(record
                        .segments
                        .iter()
                        .map(|s| s.sentences.len() as u32)
                        .sum())
                });
                let _ = lock(&library.workspace).end_summary(self.request.item);
                (stage, self.event.outcome) = match saved {
                    Ok(sentences) => (SummaryStage::Done { sentences }, Outcome::Done),
                    Err(Stopped { failure, problem }) => (
                        SummaryStage::Failed { failure, problem },
                        Outcome::Failed { failure },
                    ),
                };
            }
            jobs.remember(self.request, stage);
        }
        self.event.duration_ms = self.start.elapsed().as_millis() as u64;
        crate::diagnostics::emit(Event::Summary(self.event));
    }
}
