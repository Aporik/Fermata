//! Translates the lines that Watch wants while it plays. One thread follows the wanted lists and
//! holds the model, or a connection to a service. It works beside the analysis lane, which gives
//! way to it instead of the other way round.
//!
//! The page replaces its lists at any time with [`Translator::want_captions`] and
//! [`Translator::want_chat`]. Between two requests the thread plans again from the newest lists,
//! so stale work needs no cancel message.

pub mod commands;
#[cfg(test)]
mod harness;
mod lexicon;
mod local;
mod plan;
mod service;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fermata_core::diagnostics::{Event, Translation, TranslationCounts};
use fermata_core::import::Cancel;
use fermata_core::language::Error;
use fermata_core::translation::{self, Answer, Model, Request, Writer};
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};

use super::api::ApiProblem;
use super::catalog::Entry;
use super::choice::ModelChoice;
use super::{Result, Runtime};
use crate::media::{Library, lock};
use commands::{TranslationEvent, WantedCaptions, WantedChat};
use lexicon::Lexicon;
use plan::{CaptionTrack, Job, Plan, Work};

/// How long a loop sleeps before it looks at the quit token again.
const TICK: Duration = Duration::from_millis(200);
/// The most caption lists kept for a page that names one.
const TRACKS: usize = 4;
const HOUR: Duration = Duration::from_secs(3600);

/// What the page tells a person whose Korean does not arrive.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum TranslationState {
    /// The model is on its way.
    Model {
        /// Null before the transfer and while the file is checked.
        percent: Option<u8>,
        /// The size of the download in bytes.
        // Export a JS number, as every model is far below 2^53 bytes.
        #[specta(type = u32)]
        size: u64,
    },
    /// The model loads.
    Preparing,
    /// Nothing is translated until `retry_translation` or another choice, except that a service
    /// which fails for a while is asked again by itself.
    Stopped {
        reason: TranslationStop,
    },
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TranslationStop {
    /// The download failed. It goes on by itself later.
    Download,
    /// The runtime failed.
    Start,
    /// The model runs only on a GPU, which has too little free memory.
    Memory,
    /// The model runs only on a GPU, and there is none.
    Gpu,
    Api {
        problem: ApiProblem,
    },
}

/// The model that answers now, by which its answers are saved.
#[derive(Clone)]
struct Engine {
    translator: translation::Translator,
    model: Model,
    /// The local model. A service has none.
    entry: Option<&'static Entry>,
    /// Of the connection, whose key can change alone.
    revision: u64,
}

impl PartialEq for Engine {
    fn eq(&self, other: &Self) -> bool {
        self.model == other.model && self.revision == other.revision
    }
}

/// What the page and the thread tell each other. Never held during a read or a request.
struct Desk {
    captions: Option<WantedCaptions>,
    chat: Option<WantedChat>,
    /// The captions that the page read last. Two reads can end in either order.
    tracks: VecDeque<Arc<CaptionTrack>>,
    /// Counts the changes of the lists.
    version: u64,
    /// Counts what makes the page forget what it was told.
    epoch: u64,
    /// The page asked for the model in this launch.
    asked: bool,
    listener: Option<Channel<TranslationEvent>>,
    state: TranslationState,
    /// What answers in this round, and the token that ends it early.
    engine: Option<Engine>,
    round: Cancel,
}

pub(crate) struct Translator {
    choice: ModelChoice,
    runtime: Result<Runtime>,
    /// How long an unused model stays loaded.
    idle: Duration,
    /// The first wait after a service failed.
    pause: Duration,
    desk: Mutex<Desk>,
    wake: Condvar,
    plan: Mutex<Plan>,
    /// The one asked for last comes first. All are of the model asked for last.
    lexicons: Mutex<Vec<Lexicon>>,
    on_screen: AtomicBool,
    crowds: AtomicBool,
    counts: Mutex<(Instant, TranslationCounts)>,
}

impl Translator {
    pub(crate) fn new(choice: ModelChoice) -> Self {
        Self {
            choice,
            runtime: Runtime::bundled().map(Runtime::brief),
            idle: Duration::from_secs(60),
            pause: Duration::from_secs(2),
            desk: Mutex::new(Desk {
                captions: None,
                chat: None,
                tracks: VecDeque::new(),
                version: 0,
                epoch: 0,
                asked: false,
                listener: None,
                state: TranslationState::Ready,
                engine: None,
                round: Cancel::default(),
            }),
            wake: Condvar::new(),
            plan: Mutex::default(),
            lexicons: Mutex::default(),
            on_screen: AtomicBool::new(false),
            crowds: AtomicBool::new(false),
            counts: Mutex::new((Instant::now(), TranslationCounts::default())),
        }
    }

    pub(super) fn choice(&self) -> &ModelChoice {
        &self.choice
    }

    /// Whether the model on this PC works on a line that is on the screen. A service takes
    /// nothing that other work here needs.
    pub(crate) fn on_screen(&self) -> bool {
        self.on_screen.load(Ordering::Relaxed)
    }

    /// Whether the loaded model leaves too little for a summary beside it: it runs on the CPU,
    /// or the GPU has too little memory left.
    pub(crate) fn crowds(&self) -> bool {
        self.crowds.load(Ordering::Relaxed)
    }

    fn listen(&self, listener: Channel<TranslationEvent>) {
        let mut desk = lock(&self.desk);
        let _ = listener.send(TranslationEvent::State {
            state: desk.state.clone(),
        });
        desk.listener = Some(listener);
        desk.epoch += 1;
        self.changed(&mut desk);
    }

    /// `None` when the page shows no Korean captions.
    fn want_captions(&self, wanted: Option<WantedCaptions>) {
        self.want(wanted.is_some(), |desk| desk.captions = wanted);
    }

    /// `None` when the page shows no Korean chat.
    fn want_chat(&self, wanted: Option<WantedChat>) {
        self.want(wanted.is_some(), |desk| desk.chat = wanted);
    }

    fn want(&self, wants: bool, replace: impl FnOnce(&mut Desk)) {
        if wants {
            self.choice.request();
        }
        let mut desk = lock(&self.desk);
        replace(&mut desk);
        desk.asked |= wants;
        desk.epoch += u64::from(!wants);
        self.changed(&mut desk);
    }

    fn changed(&self, desk: &mut Desk) {
        desk.version += 1;
        self.wake.notify_all();
    }

    /// Downloads the chosen model, or goes on with it. Returns whether something can answer now.
    fn prepare(&self) -> bool {
        self.choice.request();
        lock(&self.desk).asked = true;
        self.choice.ready()
    }

    /// Tries again now after a stop.
    fn retry(&self) -> std::io::Result<()> {
        if !self.choice.ready() {
            self.choice.local.retry()?;
        }
        let mut desk = lock(&self.desk);
        desk.asked = true;
        if matches!(desk.state, TranslationState::Stopped { .. }) {
            desk.round.cancel();
            self.changed(&mut desk);
        }
        Ok(())
    }

    /// Ends a load or a request at once whose model is no longer the chosen one.
    pub(super) fn follow(&self) {
        // Downloads a model that was chosen in place of a service.
        if lock(&self.desk).asked {
            self.choice.request();
        }
        let engine = self.engine();
        let mut desk = lock(&self.desk);
        if desk.engine != engine {
            desk.round.cancel();
            self.changed(&mut desk);
        }
    }

    /// What answers now. Only the person's choice tells a service from a model on this PC.
    fn engine(&self) -> Option<Engine> {
        if let Some((address, name, revision)) = self.choice.connection() {
            return Some(Engine {
                translator: translation::Translator::Api,
                model: Model::api(&address, &name),
                entry: None,
                revision,
            });
        }
        let entry = self.choice.local.installed()?;
        Some(Engine {
            translator: entry.translator?,
            model: Model::File(entry.pin.sha256.into()),
            entry: Some(entry),
            revision: 0,
        })
    }

    /// Runs until `stop`. A round lasts while one model answers without a stop.
    fn run(&self, library: &Library, stop: &Cancel) {
        while !stop.is_cancelled() {
            let round = stop.child();
            let engine = self.engine();
            {
                let mut desk = lock(&self.desk);
                desk.round = round.clone();
                desk.engine.clone_from(&engine);
            }
            *lock(&self.plan) = Plan::default();
            let stopped = match &engine {
                None => {
                    self.fetch(&round);
                    None
                }
                Some(engine) => {
                    self.show(TranslationState::Ready);
                    match engine.entry {
                        Some(entry) => self.on_this_pc(library, engine, entry, &round),
                        None => self.through_a_service(library, engine, &round),
                    }
                }
            };
            self.on_screen.store(false, Ordering::Relaxed);
            self.crowds.store(false, Ordering::Relaxed);
            self.report(true);
            if let Some(reason) = stopped {
                self.show(TranslationState::Stopped { reason });
                while self.goes_on(engine.as_ref(), &round) {
                    self.rest(None);
                }
            }
        }
    }

    /// Whether the round still has the model it began with.
    fn goes_on(&self, engine: Option<&Engine>, round: &Cancel) -> bool {
        !round.is_cancelled() && self.engine().as_ref() == engine
    }

    /// Shows how the first model arrives.
    fn fetch(&self, round: &Cancel) {
        while self.goes_on(None, round) {
            if lock(&self.desk).asked {
                let download = self.choice.download();
                self.show(if download.retrying {
                    TranslationState::Stopped {
                        reason: TranslationStop::Download,
                    }
                } else {
                    TranslationState::Model {
                        percent: download.percent,
                        size: self.choice.local.wanted().pin.size,
                    }
                });
            }
            self.rest(None);
        }
    }

    fn show(&self, state: TranslationState) {
        let mut desk = lock(&self.desk);
        if desk.state != state {
            desk.state = state.clone();
            if let Some(listener) = &desk.listener {
                let _ = listener.send(TranslationEvent::State { state });
            }
        }
    }

    /// Whether the page still shows any Korean.
    fn wanted(&self) -> bool {
        let desk = lock(&self.desk);
        desk.captions.is_some() || desk.chat.is_some()
    }

    /// Waits a moment, or until the lists are newer than `seen`.
    fn rest(&self, seen: Option<u64>) {
        let desk = lock(&self.desk);
        if seen.is_none_or(|seen| desk.version == seen) {
            drop(
                self.wake
                    .wait_timeout(desk, TICK)
                    .unwrap_or_else(PoisonError::into_inner),
            );
        }
    }

    /// Sends what [`Self::take`] gave to the model. An error leaves the unanswered rest for the
    /// next plan.
    fn perform(
        &self,
        library: &Library,
        engine: &Engine,
        writer: &mut impl Writer,
        work: Work,
    ) -> Result<()> {
        let jobs = match work {
            Work::Name(search) => return self.read_name(library, engine, writer, search),
            Work::Lines(jobs) => jobs,
        };
        let sources: Vec<_> = jobs.iter().map(|job| &job.source).collect();
        let mut writer = Counted {
            writer,
            requests: 0,
        };
        let result = translation::translate(&mut writer, engine.translator, &sources, |answers| {
            self.answer(library, engine, &jobs, answers);
        });
        // The first request holds all of them, and each further one asks for a single line again.
        let again = writer.requests.saturating_sub(1);
        lock(&self.counts).1.retried += again;
        let mut plan = lock(&self.plan);
        plan.end(&jobs, result.is_err());
        self.mark(&plan, engine);
        result
    }

    /// Keeps the answers that came together, by their place in `jobs`, and shows each where the
    /// lists still want it.
    fn answer(
        &self,
        library: &Library,
        engine: &Engine,
        jobs: &[Job],
        answers: Vec<(usize, Option<String>)>,
    ) {
        let mut saved = Vec::new();
        for (at, korean) in &answers {
            let job = &jobs[*at];
            if job.saves {
                saved.push((job.key, korean.clone()));
            } else {
                library.online.keep_korean(job.key, korean.clone());
            }
        }
        // Each save waits for the disk, so there is one for all of them.
        if !saved.is_empty()
            && let Err(error) = lock(&library.workspace).save_translations(&saved)
        {
            eprintln!("translation: {error}");
        }
        for (at, korean) in answers {
            {
                let counts = &mut lock(&self.counts).1;
                match korean {
                    Some(_) => counts.translated += 1,
                    None => counts.rejected += 1,
                }
            }
            let mut plan = lock(&self.plan);
            plan.answer(jobs[at].key, korean);
            self.tell(&mut plan);
            self.mark(&plan, engine);
        }
    }

    fn mark(&self, plan: &Plan, engine: &Engine) {
        let on_screen = engine.entry.is_some() && plan.on_screen();
        self.on_screen.store(on_screen, Ordering::Relaxed);
    }

    /// Logs the counts once an hour, and what is left when a round ends.
    fn report(&self, ends: bool) {
        let mut counts = lock(&self.counts);
        let (since, _) = *counts;
        if (ends || since.elapsed() >= HOUR) && counts.1 != TranslationCounts::default() {
            let (_, counts) =
                std::mem::replace(&mut *counts, (Instant::now(), TranslationCounts::default()));
            crate::diagnostics::emit(Event::Translation(Translation::Lines(counts)));
        }
    }
}

/// Counts requests.
struct Counted<'a, W> {
    writer: &'a mut W,
    requests: u32,
}

impl<W: Writer> Writer for Counted<'_, W> {
    fn write(&mut self, request: &Request) -> std::result::Result<Answer, Error> {
        self.requests += 1;
        self.writer.write(request)
    }
}

pub(crate) fn start(app: &AppHandle, library: &Arc<Library>) {
    let translator = app.state::<Arc<Translator>>().inner().clone();
    let stop = Cancel::default();
    let shared = library.clone();
    (library.jobs).spawn(stop.clone(), move || translator.run(&shared, &stop));
}
