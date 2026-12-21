//! The model on this PC. Its server stays loaded between requests and leaves after a minute
//! without one.

use std::sync::atomic::Ordering;
use std::time::Instant;

use fermata_core::archive::summary::Device;
use fermata_core::diagnostics::{Event, RuntimeOutcome, Translation};
use fermata_core::import::Cancel;
use fermata_core::language::Error;

use super::{Engine, TranslationState, TranslationStop as Stop, Translator};
use crate::language::catalog::Entry;
use crate::language::models::Opened;
use crate::language::{LEAST_FREE, Session, turn};
use crate::media::Library;

/// Holds one line, its prompt and its answer.
const CONTEXT_TOKENS: u32 = 2048;

/// Why no model is loaded.
enum Refused {
    Failed(Error),
    Stop(Stop),
}

impl From<Error> for Refused {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

impl Translator {
    /// Returns why it stopped, or `None` when the round is over.
    ///
    /// A first failure continues on the CPU and a second one stops, both counted until the model
    /// unloads. A model that runs only on a GPU stops at the first.
    pub(super) fn on_this_pc(
        &self,
        library: &Library,
        engine: &Engine,
        entry: &'static Entry,
        round: &Cancel,
    ) -> Option<Stop> {
        // The file is checked once. Its hold also keeps another choice from deleting it.
        let mut opened = None;
        let mut loaded: Option<Session<'_>> = None;
        let mut failed: Option<Error> = None;
        let mut last = Instant::now();
        while self.goes_on(Some(engine), round) {
            self.report(false);
            let seen = self.refresh(library, engine);
            if !self.waits() {
                if last.elapsed() >= self.idle {
                    failed = None;
                    if loaded.take().is_some() {
                        self.unloaded();
                    }
                }
                self.rest(Some(seen));
                continue;
            }
            let result = match &mut loaded {
                None => {
                    self.show(TranslationState::Preparing);
                    // Until it is known what is left beside it.
                    self.crowds.store(true, Ordering::Relaxed);
                    let result = self.load(entry, failed, &mut opened, round);
                    result.map(|session| {
                        loaded = Some(session);
                        self.show(TranslationState::Ready);
                    })
                }
                Some(session) => match self.take(engine, 1) {
                    Some(work) => self
                        .perform(library, engine, session, work)
                        .map_err(Refused::from),
                    None => Ok(()),
                },
            };
            last = Instant::now();
            let error = match result {
                Ok(()) => continue,
                Err(Refused::Failed(Error::Cancelled)) => break,
                Err(Refused::Stop(reason)) => return Some(reason),
                Err(Refused::Failed(error)) => error,
            };
            self.crowds.store(false, Ordering::Relaxed);
            if loaded.take().is_some() {
                self.unloaded();
            }
            let passes = matches!(error, Error::Backend | Error::Timeout);
            if !passes || failed.is_some() || entry.gpu_only.is_some() {
                return Some(Stop::Start);
            }
            failed = Some(error);
        }
        if loaded.take().is_some() {
            self.unloaded();
        }
        None
    }

    fn unloaded(&self) {
        self.crowds.store(false, Ordering::Relaxed);
        crate::diagnostics::emit(Event::Translation(Translation::Unload));
    }

    /// `failed` is what ended the last server, which keeps this one off the GPU.
    fn load<'a>(
        &self,
        entry: &'static Entry,
        failed: Option<Error>,
        opened: &mut Option<Opened>,
        round: &'a Cancel,
    ) -> std::result::Result<Session<'a>, Refused> {
        let start = Instant::now();
        // The one it tries last.
        let mut device = match failed {
            None => Device::Vulkan,
            Some(_) => Device::Cpu,
        };
        let result = self.try_load(entry, &mut device, opened, round);
        let outcome = match &result {
            Err(Refused::Failed(error)) => RuntimeOutcome::of::<()>(&Err(*error)),
            Err(Refused::Stop(_)) => RuntimeOutcome::of::<()>(&Err(Error::Unavailable)),
            Ok(_) => RuntimeOutcome::Done,
        };
        crate::diagnostics::emit(Event::Translation(Translation::Load {
            model: entry.id.into(),
            device,
            fallback: failed,
            load_ms: start.elapsed().as_millis() as u64,
            outcome,
        }));
        result
    }

    fn try_load<'a>(
        &self,
        entry: &'static Entry,
        device: &mut Device,
        opened: &mut Option<Opened>,
        round: &'a Cancel,
    ) -> std::result::Result<Session<'a>, Refused> {
        let runtime = self.runtime.as_ref().map_err(|error| *error)?;
        if opened.is_none() {
            // A damaged file is on its way again, so the next round shows its download.
            *opened = (self.choice.local.open(round)).map_err(|_| Error::Backend)?;
        }
        // Another model can arrive between the plan and the open. The next round is for it.
        let model = &(opened.as_ref())
            .filter(|opened| opened.id == entry.id)
            .ok_or(Error::Cancelled)?
            .gguf;
        let start = |device| runtime.load(model, CONTEXT_TOKENS, round, device);
        if *device == Device::Vulkan {
            let _turn = turn(round)?;
            let least = (entry.gpu_only.as_ref()).map_or(LEAST_FREE, |needs| needs.free);
            match runtime.vulkan(round) {
                Ok(Some(card)) if card.free >= least => {
                    let session = start(Device::Vulkan)?;
                    let left = card.free.saturating_sub(entry.memory);
                    self.crowds.store(left < LEAST_FREE, Ordering::Relaxed);
                    return Ok(session);
                }
                Ok(card) if entry.gpu_only.is_some() => {
                    return Err(Refused::Stop(match card {
                        Some(_) => Stop::Memory,
                        None => Stop::Gpu,
                    }));
                }
                Ok(_) => {}
                // A driver can crash or hang even during enumeration.
                Err(error) => return Err(error.into()),
            }
        }
        *device = Device::Cpu;
        start(Device::Cpu).map_err(Refused::from)
    }
}
