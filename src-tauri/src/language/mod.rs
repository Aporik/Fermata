//! One llama.cpp server per job attempt, or a service behind an API. The caller publishes only the value that
//! `run` returns, so every partial result belongs inside the job.

pub(crate) mod api;
mod catalog;
mod child;
pub(crate) mod commands;
#[cfg(test)]
mod harness;
pub(crate) mod jobs;
pub(crate) mod models;
mod pc;
mod protocol;
pub(crate) mod summary_model;
#[cfg(test)]
mod tests;

use fermata_core::archive::summary::Device;
use fermata_core::diagnostics::{Event, LanguageRuntime, RuntimeOutcome};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fermata_core::import::Cancel;
use fermata_core::language::Error;
use fermata_core::process;

use child::Server;

/// What `/props` reports for the pinned `tools/dev/llama.mjs` release.
const BUILD: &str = "b13368-7b923e60a";

type Result<T> = std::result::Result<T, Error>;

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
            #[cfg(test)]
            fake: None,
        })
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
        let mut attempt = |device, fallback| {
            check(cancel)?;
            let start = Instant::now();
            let mut loaded = None;
            let mut paused = Duration::ZERO;
            let mut generation = Duration::ZERO;
            let result = (|| {
                let server = self.start(model, context, cancel, device)?;
                let mut session = Session { server, context };
                session.verify()?;
                let generating = Instant::now();
                loaded = Some(generating);
                let result = job(&mut session, &mut paused);
                generation = generating.elapsed().saturating_sub(paused);
                check(cancel)?;
                result
            })();
            let outcome = match &result {
                Ok(_) => RuntimeOutcome::Done,
                Err(Error::Cancelled) => RuntimeOutcome::Cancelled,
                Err(failure) => RuntimeOutcome::Failed { failure: *failure },
            };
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
        let fallback = match self.device(cancel) {
            Ok(Device::Cpu) => None,
            Ok(Device::Vulkan) => match attempt(Device::Vulkan, None) {
                Err(error @ (Error::Backend | Error::Timeout)) => Some(error),
                result => {
                    return result.map(|value| Done {
                        value,
                        device: Device::Vulkan,
                        fallback: None,
                    });
                }
            },
            // A driver can crash or hang even during enumeration.
            Err(error @ (Error::Backend | Error::Timeout)) => Some(error),
            Err(error) => return Err(error),
        };
        attempt(Device::Cpu, fallback).map(|value| Done {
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
