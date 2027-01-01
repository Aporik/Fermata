//! Makes the captions of the item that Watch shows, if the person asked for it. One thread follows
//! the playhead and holds the model.
//!
//! The page says what it plays at any time with [`Recognizer::want`]. The thread picks the next
//! chunk from the newest playhead, so a seek needs no message.

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fermata_core::archive::{Item, ItemId, VersionId};
use fermata_core::captions::file::Cue;
use fermata_core::captions::recognized::{Done, Missing, order, percent};
use fermata_core::diagnostics::{
    Event, Recognition, RecognitionFailure as Failure, RecognitionOutcome,
};
use fermata_core::import::Cancel;
use fermata_core::index;
use fermata_core::music::On;
use fermata_core::speech::{self, Block, Error, Model, RATE, decode_block};
use jiff::Timestamp;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};

use super::commands::{
    RecognitionEvent, RecognitionFailure, RecognitionState as State, WantedRecognition,
};
use super::package::Speech;
use super::playing::Playing;
use crate::asset::{self, runtime};
use crate::language::translator::Translator;
use crate::live::Recorder;
use crate::media::{Library, lock};
use crate::tools::bundled_folder;
use crate::youtube::download::Downloads;

/// How long a wait lasts before it looks at the quit token again.
const TICK: Duration = Duration::from_millis(200);
/// How often a held item is asked for again, and an idle thread looks for new work.
const LOOK: Duration = Duration::from_secs(1);
/// How long an unused model stays loaded.
const IDLE: Duration = Duration::from_secs(60);
/// Seconds ahead of the playhead whose captions come before other work.
const NEAR: f64 = 60.0;
/// Seconds ahead of the playhead whose captions the page reads at once.
const SOON: f64 = 120.0;
/// How often the page reads the others.
const ROWS: Duration = Duration::from_secs(10);
/// How long a block may decode. The item's promotion waits for it.
const DECODE: Duration = Duration::from_secs(60);
/// How many chunks in a row fail before a round does.
const FAILURES: u32 = 3;

/// A loaded model.
pub(super) trait Engine {
    fn recognize(&mut self, audio: &[f32], cancel: &Cancel) -> Result<Vec<Cue>, Error>;
}

impl<M: Model> Engine for speech::Recognizer<M> {
    fn recognize(&mut self, audio: &[f32], cancel: &Cancel) -> Result<Vec<Cue>, Error> {
        speech::Recognizer::recognize(self, audio, cancel)
    }
}

type Load = dyn Fn(&Speech) -> asset::Result<Box<dyn Engine>> + Send + Sync;
type Decode = dyn Fn(&Path, f64, u32, &dyn Fn() -> bool) -> Result<Block, Error> + Send + Sync;

/// What the thread works with. Tests stand in for it.
pub(super) struct Parts {
    pub load: Box<Load>,
    /// As [`decode_block`].
    pub decode: Box<Decode>,
}

impl Parts {
    pub fn real() -> Self {
        Self {
            load: Box::new(|speech| Ok(Box::new(speech.open()?.recognizer()?))),
            decode: Box::new(|file, length, index, cancelled| {
                decode_block(&bundled_folder(), file, length, index, cancelled)
            }),
        }
    }
}

/// The other work on this PC that recognition gives way to.
pub(super) struct Others {
    /// A recording or a download writes media.
    pub writing: Box<dyn Fn() -> bool + Send + Sync>,
    /// The model on this PC translates a line on the screen.
    pub translating: Box<dyn Fn() -> bool + Send + Sync>,
    /// The item is being recorded.
    pub recording: Box<dyn Fn(ItemId) -> bool + Send + Sync>,
}

/// What the page and the thread tell each other. Never held during a read or a model run.
struct Desk {
    wanted: Option<WantedRecognition>,
    /// Changes with what is wanted, apart from the playhead, and with each ask and stop. A round
    /// lasts for one visit at most.
    visit: u64,
    listener: Option<Channel<RecognitionEvent>>,
    /// The item is `None` while idle.
    state: (Option<ItemId>, State),
}

pub(crate) struct Recognizer {
    speech: Arc<Speech>,
    parts: Parts,
    others: Others,
    idle: Duration,
    decode: Duration,
    desk: Mutex<Desk>,
    wake: Condvar,
    near: AtomicBool,
}

/// What a round depends on besides the visit. An idle thread looks again once it changes.
#[derive(PartialEq)]
struct Seen {
    model: Option<PathBuf>,
    record: Option<Item>,
    recording: bool,
    connected: bool,
}

/// What the last round left behind.
struct Settled {
    visit: u64,
    seen: Seen,
    failed: bool,
}

struct Loaded {
    path: PathBuf,
    /// When it ended its last chunk.
    used: Instant,
    engine: Box<dyn Engine>,
}

/// Why a round ended.
enum End {
    /// Nothing is left that can be made.
    Done,
    /// Nobody wants the rest now, or the model went away.
    Stopped,
    Failed(Failure),
}

/// The item of a round, with what was saved of it.
struct Plan {
    playing: Playing,
    done: Done,
}

impl Plan {
    fn next(&self, at: f64, passed: &HashSet<(VersionId, u32)>) -> Option<Missing> {
        (order(&self.playing.bar, &self.playing.lengths, &self.done, at).into_iter())
            .find(|missing| !passed.contains(&(missing.version, missing.chunk)))
    }

    fn percent(&self) -> u8 {
        percent(&self.playing.bar, &self.playing.lengths, &self.done)
    }
}

/// One round's counts, and the rows that the page has not heard of.
struct Tally {
    start: Timestamp,
    load: Option<Duration>,
    audio: f64,
    busy: Duration,
    rested: Duration,
    chunks: u32,
    untold: bool,
    told: Instant,
}

impl Recognizer {
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub(crate) fn new(app: &AppHandle) -> Self {
        let downloads = app.state::<Arc<Downloads>>().inner().clone();
        let translator = app.state::<Arc<Translator>>().inner().clone();
        let recorder = app.state::<Arc<Recorder>>().inner().clone();
        let others = Others {
            writing: Box::new(move || downloads.writing()),
            translating: Box::new(move || translator.on_screen()),
            recording: Box::new(move |item| recorder.recording().contains(&item)),
        };
        let speech = app.state::<Arc<Speech>>().inner().clone();
        Self::with(speech, Parts::real(), others)
    }

    pub(super) fn with(speech: Arc<Speech>, parts: Parts, others: Others) -> Self {
        Self {
            speech,
            parts,
            others,
            idle: IDLE,
            decode: DECODE,
            desk: Mutex::new(Desk {
                wanted: None,
                visit: 0,
                listener: None,
                state: (None, State::Idle),
            }),
            wake: Condvar::new(),
            near: AtomicBool::new(false),
        }
    }

    /// Whether captions near the playhead are missing and the thread works on them.
    pub(crate) fn near(&self) -> bool {
        self.near.load(Ordering::Relaxed)
    }

    pub(super) fn listen(&self, listener: Channel<RecognitionEvent>) {
        let mut desk = lock(&self.desk);
        let (item, state) = desk.state.clone();
        let _ = listener.send(RecognitionEvent::State { item, state });
        desk.listener = Some(listener);
    }

    pub(super) fn want(&self, wanted: Option<WantedRecognition>) {
        let of = |wanted: &Option<WantedRecognition>| {
            (wanted.as_ref()).map(|wanted| (wanted.item, wanted.alone))
        };
        let mut desk = lock(&self.desk);
        let same = of(&desk.wanted) == of(&wanted);
        desk.wanted = wanted;
        if !same {
            self.turn(&mut desk);
        }
    }

    pub(super) fn ask(&self, library: &Library, item: ItemId) -> index::Result<()> {
        lock(&library.workspace).ask_recognition(item)?;
        self.again(item);
        Ok(())
    }

    pub(super) fn stop(&self, library: &Library, item: ItemId) -> index::Result<()> {
        lock(&library.workspace).stop_recognition(item)?;
        self.again(item);
        Ok(())
    }

    fn again(&self, item: ItemId) {
        let mut desk = lock(&self.desk);
        if (desk.wanted.as_ref()).is_some_and(|wanted| wanted.item == item) {
            self.turn(&mut desk);
        }
    }

    fn turn(&self, desk: &mut Desk) {
        desk.visit += 1;
        self.wake.notify_all();
    }

    fn show(&self, item: Option<ItemId>, state: State) {
        if lock(&self.desk).state != (item, state.clone()) {
            self.tell(item, state);
        }
    }

    fn tell(&self, item: Option<ItemId>, state: State) {
        let mut desk = lock(&self.desk);
        desk.state = (item, state.clone());
        if let Some(listener) = &desk.listener {
            let _ = listener.send(RecognitionEvent::State { item, state });
        }
    }

    /// Runs until `stop`.
    pub(super) fn run(&self, library: &Library, stop: &Cancel) {
        let mut loaded: Option<Loaded> = None;
        let mut settled: Option<Settled> = None;
        while !stop.is_cancelled() {
            let (visit, wanted) = {
                let desk = lock(&self.desk);
                (desk.visit, desk.wanted.clone())
            };
            let seen = self.seen(library, wanted.as_ref().map(|wanted| wanted.item));
            let deleted =
                (loaded.as_ref()).is_some_and(|kept| seen.model.as_ref() != Some(&kept.path));
            loaded = loaded.filter(|kept| !deleted && kept.used.elapsed() < self.idle);
            if deleted {
                self.speech.tidy();
            }
            // Whether the page waits for an answer, and whether anything changed.
            let (fresh, changed) = settled.as_ref().map_or((true, true), |last| {
                let arrived = seen.model.is_some() && seen.model != last.seen.model;
                let fresh = visit != last.visit || arrived;
                (fresh, fresh || !last.failed && seen != last.seen)
            });
            if !changed {
                self.wait(LOOK, visit, stop);
                continue;
            }
            let round = Round {
                recognizer: self,
                library,
                stop,
                visit,
                fresh,
            };
            let failed = round.run(wanted, &seen, &mut loaded);
            // A model that is gone by now counts as new when it comes back.
            let model = (seen.model).filter(|_| self.speech.installed().is_some());
            settled = Some(Settled {
                visit,
                seen: Seen { model, ..seen },
                failed,
            });
        }
    }

    fn seen(&self, library: &Library, item: Option<ItemId>) -> Seen {
        let record = item.and_then(|item| {
            let archive = lock(&library.archive);
            let entry = archive.catalog().items.get(&item)?;
            Some(entry.record.clone())
        });
        Seen {
            model: self.speech.installed(),
            record,
            recording: item.is_some_and(|item| (self.others.recording)(item)),
            connected: library.connected(),
        }
    }

    /// Waits for `time`, or until the visit or the app ends.
    fn wait(&self, time: Duration, visit: u64, stop: &Cancel) {
        let end = Instant::now() + time;
        let mut desk = lock(&self.desk);
        while desk.visit == visit && !stop.is_cancelled() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            desk = (self.wake.wait_timeout(desk, left.min(TICK)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// The work for one visit, until nothing is left of it.
struct Round<'a> {
    recognizer: &'a Recognizer,
    library: &'a Library,
    stop: &'a Cancel,
    visit: u64,
    /// The page waits for a state other than idle.
    fresh: bool,
}

impl Round<'_> {
    /// Returns whether it failed.
    fn run(
        &self,
        wanted: Option<WantedRecognition>,
        seen: &Seen,
        loaded: &mut Option<Loaded>,
    ) -> bool {
        let recognizer = self.recognizer;
        let asked = |item| {
            let asked = lock(&self.library.workspace).recognition_asked(item);
            asked.unwrap_or(false)
        };
        let (Some(wanted), Some(model)) = (wanted.filter(|wanted| asked(wanted.item)), &seen.model)
        else {
            recognizer.show(None, State::Idle);
            return false;
        };
        let item = wanted.item;
        if self.fresh {
            // Told again where it was told before, since the page waits for it after each press.
            recognizer.tell(Some(item), State::Preparing);
        }
        let mut tally = Tally {
            start: Timestamp::now(),
            load: None,
            audio: 0.0,
            busy: Duration::ZERO,
            rested: Duration::ZERO,
            chunks: 0,
            untold: false,
            told: Instant::now(),
        };
        let Err(end) = self.work(&wanted, model, loaded, &mut tally);
        recognizer.near.store(false, Ordering::Relaxed);
        self.tell_rows(item, &mut tally);
        let (outcome, failed) = match end {
            End::Done => {
                recognizer.show(None, State::Idle);
                (RecognitionOutcome::Done, false)
            }
            End::Stopped => {
                // The next visit tells its own state.
                if !self.is_over() {
                    recognizer.show(None, State::Idle);
                }
                (RecognitionOutcome::Stopped, false)
            }
            End::Failed(failure) => {
                let reason = match failure {
                    Failure::Start => RecognitionFailure::Start,
                    Failure::Sound => RecognitionFailure::Sound,
                    Failure::Save => RecognitionFailure::Save,
                };
                recognizer.show(Some(item), State::Failed { reason });
                (RecognitionOutcome::Failed { failure }, true)
            }
        };
        if failed || tally.load.is_some() || tally.chunks > 0 {
            crate::diagnostics::emit(Event::Recognition(Recognition {
                item,
                start: tally.start,
                load_ms: tally.load.map(|load| load.as_millis() as u64),
                audio_seconds: tally.audio,
                busy_ms: tally.busy.as_millis() as u64,
                rested_ms: tally.rested.as_millis() as u64,
                chunks: tally.chunks,
                outcome,
            }));
        }
        failed
    }

    fn is_over(&self) -> bool {
        self.stop.is_cancelled() || lock(&self.recognizer.desk).visit != self.visit
    }

    fn playhead(&self) -> Result<f64, End> {
        let desk = lock(&self.recognizer.desk);
        let wanted = desk.wanted.as_ref().filter(|_| desk.visit == self.visit);
        wanted.map(|wanted| wanted.at).ok_or(End::Stopped)
    }

    /// Reads the item anew. An ask whose item now shows a published track is answered.
    fn plan(&self, wanted: &WantedRecognition, tally: &mut Tally) -> Result<Plan, End> {
        let library = self.library;
        let recording = (self.recognizer.others.recording)(wanted.item);
        let playing = (library.connected())
            .then(|| Playing::read(library, wanted.item, On::Item, None, wanted.alone).ok())
            .flatten()
            .ok_or(End::Done)?;
        let unread = |error: index::Error| {
            eprintln!("recognition: {error}");
            End::Failed(Failure::Save)
        };
        let done = (lock(&library.workspace).recognized_chunks(&playing.bar.versions()))
            .map_err(unread)?;
        if playing.recognizable(recording) {
            return Ok(Plan { playing, done });
        }
        if playing.published.is_some() {
            (lock(&library.workspace).stop_recognition(wanted.item)).map_err(unread)?;
            tally.untold = true;
        }
        Err(End::Done)
    }

    fn work(
        &self,
        wanted: &WantedRecognition,
        model: &Path,
        loaded: &mut Option<Loaded>,
        tally: &mut Tally,
    ) -> Result<Infallible, End> {
        let plan = self.plan(wanted, tally)?;
        let work = Work {
            round: self,
            wanted,
            model,
            tally,
            plan,
            held: None,
            passed: HashSet::new(),
            failures: 0,
            owed: Duration::ZERO,
        };
        work.run(loaded)
    }

    /// Has the page read the rows that it has not heard of.
    fn tell_rows(&self, item: ItemId, tally: &mut Tally) {
        if std::mem::take(&mut tally.untold) {
            tally.told = Instant::now();
            if let Some(listener) = &lock(&self.recognizer.desk).listener {
                let _ = listener.send(RecognitionEvent::Rows { item });
            }
        }
    }
}

/// A round that makes chunks, one after the other.
struct Work<'a> {
    round: &'a Round<'a>,
    wanted: &'a WantedRecognition,
    model: &'a Path,
    tally: &'a mut Tally,
    plan: Plan,
    /// The block decoded last, with its version and index.
    held: Option<((VersionId, u32), Block)>,
    /// Chunks that failed, which wait for the next visit.
    passed: HashSet<(VersionId, u32)>,
    /// How many failed in a row.
    failures: u32,
    /// What the last chunk took, until it is rested for.
    owed: Duration,
}

/// What came of asking for a chunk's block.
enum Held {
    Ready,
    Failed(Error),
    /// A promotion comes first or the item changed, so the next chunk is picked anew.
    Later,
}

impl Work<'_> {
    fn run(mut self, loaded: &mut Option<Loaded>) -> Result<Infallible, End> {
        loop {
            let next = self.next()?;
            if self.rest(&next) {
                continue;
            }
            let loaded = self.load(loaded)?;
            let start = Instant::now();
            let made = match self.hold(&next)? {
                Held::Ready => self.recognize(&next, loaded.engine.as_mut()),
                Held::Failed(error) => Err(error),
                Held::Later => continue,
            };
            let took = start.elapsed();
            self.tally.busy += took;
            loaded.used = Instant::now();
            match made {
                Ok((cues, seconds)) => {
                    self.save(&next, &cues, seconds)?;
                    self.owed = took;
                }
                Err(error) => self.pass_over(&next, error)?,
            }
        }
    }

    /// The chunk to make now, from the newest playhead.
    fn next(&self) -> Result<Missing, End> {
        let recognizer = self.round.recognizer;
        let installed = recognizer.speech.installed();
        if self.round.stop.is_cancelled() || installed.as_deref() != Some(self.model) {
            return Err(End::Stopped);
        }
        let next = (self.plan.next(self.round.playhead()?, &self.passed)).ok_or(End::Done)?;
        (recognizer.near).store(next.ahead <= NEAR, Ordering::Relaxed);
        Ok(next)
    }

    /// Rests for the last chunk if other work on this PC needs it. Returns whether it did, as the
    /// playhead has moved by then.
    fn rest(&mut self, next: &Missing) -> bool {
        let recognizer = self.round.recognizer;
        let others = &recognizer.others;
        let yields = (others.writing)() || next.ahead > NEAR && (others.translating)();
        let rest = std::mem::take(&mut self.owed);
        if !yields || rest.is_zero() {
            return false;
        }
        let start = Instant::now();
        recognizer.wait(rest, self.round.visit, self.round.stop);
        self.tally.rested += start.elapsed();
        true
    }

    fn load<'a>(&mut self, loaded: &'a mut Option<Loaded>) -> Result<&'a mut Loaded, End> {
        if let Some(loaded) = loaded {
            return Ok(loaded);
        }
        let recognizer = self.round.recognizer;
        let start = Instant::now();
        let engine = (recognizer.parts.load)(&recognizer.speech).map_err(|error| {
            eprintln!("recognition: {error}");
            End::Failed(Failure::Start)
        })?;
        self.tally.load = Some(start.elapsed());
        Ok(loaded.insert(Loaded {
            path: self.model.to_owned(),
            used: Instant::now(),
            engine,
        }))
    }

    /// Decodes the block of `next`, unless it is held.
    fn hold(&mut self, next: &Missing) -> Result<Held, End> {
        let round = self.round;
        let recognizer = round.recognizer;
        let item = self.wanted.item;
        let place = (next.version, speech::block(next.chunk));
        if (self.held.as_ref()).is_some_and(|(kept, _)| *kept == place) {
            return Ok(Held::Ready);
        }
        self.held = None;
        // A promotion can move the file, or put another version in its place. It comes first once
        // it waits, and for one decode at most it waits itself.
        let Some(_gate) = round.library.analyzing.analyze(item, || true) else {
            recognizer.near.store(false, Ordering::Relaxed);
            round.tell_rows(item, self.tally);
            recognizer.show(Some(item), State::Preparing);
            recognizer.wait(LOOK, round.visit, round.stop);
            return Ok(Held::Later);
        };
        self.plan = round.plan(self.wanted, self.tally)?;
        let playing = &self.plan.playing;
        let (Some(file), Some(&length)) = (
            playing.file(next.version),
            playing.lengths.get(&next.version),
        ) else {
            return Ok(Held::Later);
        };
        let start = Instant::now();
        let ends = || round.is_over() || start.elapsed() > recognizer.decode;
        Ok(
            match (recognizer.parts.decode)(&file, length, place.1, &ends) {
                Ok(block) => {
                    self.held = Some((place, block));
                    Held::Ready
                }
                // It took too long.
                Err(Error::Cancelled) if !round.is_over() => Held::Failed(Error::Decode),
                Err(error) => Held::Failed(error),
            },
        )
    }

    /// The cues of `next` from the held block, on the file's seconds, and how long it is.
    fn recognize(&self, next: &Missing, engine: &mut dyn Engine) -> Result<(Vec<Cue>, f64), Error> {
        let block = (self.held.as_ref()).and_then(|(_, block)| block.chunk(next.chunk));
        // A version whose length changed can have lost the chunk.
        let (start, audio) = block.ok_or(Error::Decode)?;
        let cues = engine.recognize(audio, self.round.stop)?;
        Ok((on_file(start, cues), audio.len() as f64 / RATE as f64))
    }

    /// Leaves a chunk that failed for the next visit. Too many in a row end the round.
    fn pass_over(&mut self, next: &Missing, error: Error) -> Result<(), End> {
        if error == Error::Cancelled {
            return Err(End::Stopped);
        }
        eprintln!("recognition: {error}");
        self.passed.insert((next.version, next.chunk));
        self.failures += 1;
        if self.failures == FAILURES {
            return Err(End::Failed(Failure::Sound));
        }
        Ok(())
    }

    /// Saves the cues of `next`, which is `seconds` long, and tells the page.
    fn save(&mut self, next: &Missing, cues: &[Cue], seconds: f64) -> Result<(), End> {
        let round = self.round;
        let item = self.wanted.item;
        self.failures = 0;
        (lock(&round.library.workspace).save_recognized(next.version, next.chunk, cues)).map_err(
            |error| {
                eprintln!("recognition: {error}");
                End::Failed(Failure::Save)
            },
        )?;
        (self.plan.done.entry(next.version).or_default()).insert(next.chunk);
        self.tally.chunks += 1;
        self.tally.audio += seconds;
        self.tally.untold = true;
        if next.ahead <= SOON || self.tally.told.elapsed() >= ROWS {
            round.tell_rows(item, self.tally);
        }
        let percent = self.plan.percent();
        (round.recognizer).show(Some(item), State::Working { percent });
        Ok(())
    }
}

/// `cues` of a chunk that starts at second `start` of its file, on the file's seconds.
pub(super) fn on_file(start: f64, mut cues: Vec<Cue>) -> Vec<Cue> {
    for cue in &mut cues {
        cue.start += start;
        cue.end += start;
    }
    cues
}

pub(crate) fn start(app: &AppHandle, library: &Arc<Library>) {
    let recognizer = app.state::<Arc<Recognizer>>().inner().clone();
    let stop = Cancel::default();
    let shared = library.clone();
    library.jobs.spawn(stop.clone(), move || {
        runtime::lower_priority();
        recognizer.run(&shared, &stop);
    });
}
