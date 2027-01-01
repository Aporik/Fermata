//! llama.cpp servers, or a service behind an API. [`Runtime::load`] gives the translator and the
//! embedder a server that outlives its requests.

pub(crate) mod api;
pub(crate) mod catalog;
mod child;
pub(crate) mod choice;
pub(crate) mod embedder;
pub(crate) mod model_commands;
pub(crate) mod models;
pub(crate) mod pc;
mod protocol;
#[cfg(test)]
mod tests;
pub(crate) mod translator;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use fermata_core::import::Cancel;
use fermata_core::language::{Device, Error};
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

/// A server with its model loaded.
pub struct Session<'a> {
    server: Server<'a>,
    context: u32,
}

/// The `llama-server` that runs a model or lists the devices.
#[derive(Clone)]
pub struct Program {
    path: PathBuf,
    /// How long a list of the devices may take.
    detect: Duration,
    #[cfg(test)]
    fake: Option<PathBuf>,
}

impl Program {
    pub fn bundled() -> Result<Self> {
        let path = process::bundled(&crate::tools::bundled_folder(), "llama-server")
            .ok_or(Error::Unavailable)?;
        Ok(Self {
            path,
            detect: Duration::from_secs(30),
            #[cfg(test)]
            fake: None,
        })
    }
}

#[derive(Clone)]
struct Limits {
    start: Duration,
    request: Duration,
}

/// Cold Vulkan shader compilation alone can take over 100 seconds.
const START: Duration = Duration::from_secs(300);

/// How the servers of one kind of model run.
#[derive(Clone)]
pub struct Runtime {
    program: Program,
    limits: Limits,
    flags: &'static [&'static str],
}

impl Runtime {
    /// For many short requests to one server.
    fn translator(program: Program) -> Self {
        Self {
            program,
            limits: Limits {
                start: START,
                request: Duration::from_secs(30),
            },
            // The server's copy of past prompts grew to gigabytes and helps no other line.
            flags: &["--cache-ram", "0"],
        }
    }

    /// For the vectors of texts, each of which has to fit one batch.
    fn embedder(program: Program) -> Self {
        Self {
            program,
            limits: Limits {
                start: START,
                request: Duration::from_secs(60),
            },
            flags: &[
                "--embedding",
                "--pooling",
                "mean",
                "--batch-size",
                "2048",
                "--ubatch-size",
                "2048",
            ],
        }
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
}

fn check(cancel: &Cancel) -> Result<()> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
