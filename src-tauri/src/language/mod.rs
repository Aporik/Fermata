//! One model server per attempt. The caller owns the immutable input and publishes
//! only the value returned by run. All partial results belong inside the callback.

mod child;
mod protocol;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::time::Duration;

use fermata_core::import::Cancel;
use fermata_core::process;

use child::Server;
pub use protocol::Request;

pub const TAG: &str = "b13368";
const BUILD: &str = "b13368-7b923e60a";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Vulkan,
    Cpu,
}

/// Never carry model paths, prompts, child logs or generated text into diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Unavailable,
    WrongVersion,
    Cancelled,
    Timeout,
    Backend,
    Protocol,
    InvalidInput,
    Rejected,
    OutputLimit,
}

pub type Result<T> = std::result::Result<T, Error>;

pub struct Session<'a> {
    server: Server<'a>,
    context: u32,
}

pub struct Runtime {
    program: std::path::PathBuf,
    timeout: Duration,
    #[cfg(test)]
    fake: Option<std::path::PathBuf>,
}

impl Runtime {
    pub fn bundled() -> Result<Self> {
        let program = process::bundled(&crate::tools::bundled_folder(), "llama-server")
            .ok_or(Error::Unavailable)?;
        Ok(Self {
            program,
            // Cold Vulkan shader compilation alone can take over 100 seconds.
            timeout: Duration::from_secs(300),
            #[cfg(test)]
            fake: None,
        })
    }

    /// Pass a child of the app's quit token. Hold the verified model lease across
    /// both attempts. A callback starts at the first chunk even after a failed merge.
    pub fn run<S: ?Sized, T>(
        &self,
        model: &Path,
        context: u32,
        cancel: &Cancel,
        snapshot: &S,
        job: impl Fn(&S, &mut Session<'_>) -> Result<T>,
    ) -> Result<(Device, T)> {
        check(cancel)?;
        if !model.is_absolute() || !model.is_file() || context == 0 || context > i32::MAX as u32 {
            return Err(Error::InvalidInput);
        }
        let attempt = |device| {
            check(cancel)?;
            let server = self.start(model, context, cancel, device)?;
            let mut session = Session { server, context };
            session.verify()?;
            let result = job(snapshot, &mut session);
            check(cancel)?;
            result.map(|value| (device, value))
        };
        match self.device(cancel) {
            Ok(Device::Cpu) => (),
            Ok(Device::Vulkan) => match attempt(Device::Vulkan) {
                Err(Error::Backend | Error::Timeout) => (),
                result => return result,
            },
            // A driver can crash or hang even during enumeration.
            Err(Error::Backend | Error::Timeout) => (),
            Err(error) => return Err(error),
        }
        attempt(Device::Cpu)
    }
}

fn check(cancel: &Cancel) -> Result<()> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
