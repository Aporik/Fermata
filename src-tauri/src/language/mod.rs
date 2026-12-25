//! llama.cpp servers, or a service behind an API. [`Runtime::run`] holds one server per job
//! attempt, whose caller publishes only the value it returns, so every partial result belongs
//! inside the job. [`Runtime::load`] gives the translator and the embedder one
//! that outlives its requests.

pub(crate) mod api;
pub(crate) mod catalog;
mod child;
pub(crate) mod choice;
pub(crate) mod commands;
pub(crate) mod embedder;
#[cfg(test)]
mod harness;
pub(crate) mod jobs;
pub(crate) mod model_commands;
pub(crate) mod models;
pub(crate) mod pc;
mod protocol;
#[cfg(test)]
mod tests;
pub(crate) mod translator;

use fermata_core::archive::summary::Device;
use fermata_core::diagnostics::{Event, LanguageRuntime, RuntimeOutcome};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use fermata_core::import::Cancel;
use fermata_core::language::Error;
use fermata_core::process;

use child::Server;

/// What `/props` reports for the pinned `tools/dev/llama.mjs` release.
const BUILD: &str = "b13368-7b923e60a";

type Result<T> = std::result::Result<T, Error>;

/// With less free video memory than this, a model starts on the CPU.
const LEAST_FREE: u64 = 2 << 30;

/// Held from reading the free video memory until the model that counts on it is loaded.
static STARTING: Mutex<()> = Mutex::new(());

/// Waits for another model to finish its start.
fn turn(cancel: &Cancel) -> Result<MutexGuard<'static, ()>> {
    loop {
        check(cancel)?;
        match STARTING.try_lock() {
            Ok(turn) => return Ok(turn),
            Err(TryLockError::Poisoned(turn)) => return Ok(turn.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::park_timeout(child::POLL),
        }
    }
}

fn tag() -> String {
    BUILD.split_once('-').unwrap().0.into()
}

#[derive(Debug, PartialEq)]
pub struct Done<T> {
    pub value: T,
    pub device: Device,
    /// Why detection or the Vulkan attempt failed before the CPU run, if it did.
    pub fallback: Option<Error>,
}

/// The model a job sees. It implements [`fermata_core::language::Model`].
pub struct Session<'a> {
    server: Server<'a>,
    context: u32,
}

#[derive(Clone)]
struct Limits {
    detect: Duration,
    /// Cold Vulkan shader compilation alone can take over 100 seconds.
    start: Duration,
    request: Duration,
}

#[derive(Clone)]
pub struct Runtime {
    program: PathBuf,
    limits: Limits,
    flags: &'static [&'static str],
    /// The free video memory that a run needs. Such a run never falls back to the CPU.
    gpu_only: Option<u64>,
    #[cfg(test)]
    fake: Option<PathBuf>,
}

impl Runtime {
    pub fn bundled() -> Result<Self> {
        let program = process::bundled(&crate::tools::bundled_folder(), "llama-server")
            .ok_or(Error::Unavailable)?;
        Ok(Self {
            program,
            limits: Limits {
                detect: Duration::from_secs(30),
                start: Duration::from_secs(300),
                request: Duration::from_secs(300),
            },
            flags: &[],
            gpu_only: None,
            #[cfg(test)]
            fake: None,
        })
    }

    /// For work that is not worth the CPU's time. [`Self::run`] fails as `Unavailable` with less
    /// than `free` bytes of free video memory.
    pub(crate) fn on_gpu(mut self, free: u64) -> Self {
        self.gpu_only = Some(free);
        self
    }

    /// For many short requests to one server, as translation sends.
    fn brief(mut self) -> Self {
        self.limits.request = Duration::from_secs(30);
        // The server's copy of past prompts grew to gigabytes and helps no other line.
        self.flags = &["--cache-ram", "0"];
        self
    }

    /// For the vectors of texts, each of which has to fit one batch.
    fn embedding(mut self) -> Self {
        self.limits.request = Duration::from_secs(60);
        self.flags = &[
            "--embedding",
            "--pooling",
            "mean",
            "--batch-size",
            "2048",
            "--ubatch-size",
            "2048",
        ];
        self
    }

    /// Starts a server and waits until the model is loaded. The caller reads the free video
    /// memory first and holds its [`turn`] meanwhile.
    fn load<'a>(
        &self,
        model: &Path,
        context: u32,
        cancel: &'a Cancel,
        device: Device,
    ) -> Result<Session<'a>> {
        let server = self.start(model, context, cancel, device)?;
        let mut session = Session { server, context };
        session.verify()?;
        Ok(session)
    }

    /// Pass a child of the app's quit token and hold the verified model until
    /// this returns. The job starts from scratch on CPU when the Vulkan attempt fails
    /// with `Backend` or `Timeout`, including when the job itself returns one.
    pub fn run<T>(
        &self,
        model: &Path,
        context: u32,
        cancel: &Cancel,
        mut job: impl FnMut(&mut Session<'_>, &mut Duration) -> Result<T>,
    ) -> Result<Done<T>> {
        check(cancel)?;
        // llama.cpp rounds the context up to a multiple of 256.
        if !model.is_absolute()
            || !model.is_file()
            || context == 0
            || !context.is_multiple_of(256)
            || context > i32::MAX as u32
        {
            return Err(Error::InvalidInput);
        }
        let mut attempt = |device, fallback, turn: Option<MutexGuard<'_, ()>>| {
            check(cancel)?;
            let start = Instant::now();
            let mut loaded = None;
            let mut paused = Duration::ZERO;
            let mut generation = Duration::ZERO;
            let result = (|| {
                let mut session = self.load(model, context, cancel, device)?;
                drop(turn);
                let generating = Instant::now();
                loaded = Some(generating);
                let result = job(&mut session, &mut paused);
                generation = generating.elapsed().saturating_sub(paused);
                check(cancel)?;
                result
            })();
            let outcome = RuntimeOutcome::of(&result);
            crate::diagnostics::emit(Event::LanguageRuntime(LanguageRuntime {
                tag: tag(),
                device,
                fallback,
                load_ms: (loaded.unwrap_or_else(Instant::now) - start).as_millis() as u64,
                generation_ms: generation.as_millis() as u64,
                outcome,
            }));
            result
        };
        let mut turn = Some(turn(cancel)?);
        let least = self.gpu_only.unwrap_or(LEAST_FREE);
        let fallback = match self.vulkan(cancel) {
            Ok(Some(card)) if card.free >= least => {
                match attempt(Device::Vulkan, None, turn.take()) {
                    Err(error @ (Error::Backend | Error::Timeout)) => Some(error),
                    result => {
                        return result.map(|value| Done {
                            value,
                            device: Device::Vulkan,
                            fallback: None,
                        });
                    }
                }
            }
            Ok(_) => None,
            // A driver can crash or hang even during enumeration.
            Err(error @ (Error::Backend | Error::Timeout)) => Some(error),
            Err(error) => return Err(error),
        };
        drop(turn);
        if self.gpu_only.is_some() {
            return Err(fallback.unwrap_or(Error::Unavailable));
        }
        attempt(Device::Cpu, fallback, None).map(|value| Done {
            value,
            device: Device::Cpu,
            fallback,
        })
    }
}

fn check(cancel: &Cancel) -> Result<()> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
