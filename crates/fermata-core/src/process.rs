//! Starts the programs that Fermata bundles, such as `ffmpeg` and `yt-dlp`.
//!
//! Each runs from an absolute path with an environment cleared to what the system needs, and
//! without a console window. On Windows it runs in a Job Object with every process it starts, so
//! stopping it, dropping it, or closing Fermata stops them all.

use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, ChildStdout, Command, ExitStatus, Output};

use process_wrap::std::{ChildWrapper, CommandWrap, KillOnDrop};

/// Variables that programs read to find the system, temporary files, and the user's folders.
#[cfg(windows)]
const TRASH_KEPT: [&str; 8] = [
    "SystemRoot",
    "windir",
    "SystemDrive",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "LOCALAPPDATA",
    "APPDATA",
];
#[cfg(not(windows))]
const TRASH_KEPT: [&str; 4] = ["HOME", "TMPDIR", "LANG", "LC_ALL"];

/// A program that Fermata bundles, such as `ffmpeg`, under its plain name in `folder`.
pub fn bundled(folder: &Path, name: &str) -> Option<PathBuf> {
    let path = std::path::absolute(folder)
        .ok()?
        .join(format!("{name}{}", env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

/// A command for `program` that sees only the kept variables and a `PATH` of system folders.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for name in TRASH_KEPT {
        if let Some(value) = env::var_os(name) {
            command.env(name, value);
        }
    }
    command.env("PATH", system_path());
    command
}

#[cfg(windows)]
fn system_path() -> OsString {
    let root =
        env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    env::join_paths([root.join("System32"), root]).unwrap_or_default()
}

#[cfg(not(windows))]
fn system_path() -> OsString {
    OsString::from("/usr/bin:/bin")
}

/// A running program and the processes it started. Dropping it stops all of them.
pub struct Process(Box<dyn ChildWrapper>);

impl Process {
    pub fn spawn(command: Command) -> io::Result<Self> {
        let mut wrapped = CommandWrap::from(command);
        #[cfg(windows)]
        {
            use process_wrap::std::{CreationFlags, JobObject};
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            wrapped
                .wrap(CreationFlags(
                    CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS,
                ))
                .wrap(JobObject);
        }
        #[cfg(not(windows))]
        wrapped.wrap(process_wrap::std::ProcessGroup::leader());
        wrapped.wrap(KillOnDrop);
        wrapped.spawn().map(Self)
    }

    pub fn stdout(&mut self) -> Option<ChildStdout> {
        self.0.stdout().take()
    }

    pub(crate) fn stderr(&mut self) -> Option<ChildStderr> {
        self.0.stderr().take()
    }

    /// Stops the program and everything it started, and waits for them.
    pub fn stop(&mut self) {
        if self.0.start_kill().is_ok() {
            let _ = self.0.wait();
        }
    }

    /// Checks for exit without blocking cancellation.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.0.try_wait()
    }

    /// Waits for the program and everything it started.
    pub(crate) fn wait(&mut self) -> io::Result<ExitStatus> {
        self.0.wait()
    }

    /// Waits for the program and returns what it wrote.
    pub(crate) fn output(command: Command) -> io::Result<Output> {
        Self::spawn(command)?.0.wait_with_output()
    }
}
