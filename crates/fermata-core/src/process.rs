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
        // Outermost, directly around `JobObject`, which `stop` looks for there.
        wrapped.wrap(KillOnDrop);
        wrapped.spawn().map(Self)
    }

    pub fn stdout(&mut self) -> Option<ChildStdout> {
        self.0.stdout().take()
    }

    pub(crate) fn stderr(&mut self) -> Option<ChildStderr> {
        self.0.stderr().take()
    }

    /// Stops the program and everything it started, and waits until those processes no longer hold
    /// their files and folders. On Windows, a process that starts during the call is stopped too,
    /// but the call may return before it is gone.
    pub fn stop(&mut self) {
        #[cfg(windows)]
        let tree = job::Tree::of(self.0.inner());
        if self.0.start_kill().is_ok() {
            let _ = self.0.wait();
            #[cfg(windows)]
            tree.wait();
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

/// The processes of a Job Object. The job counts a process out before Windows has unmapped its
/// files and closed its folder, so only the process itself tells when it is gone.
#[cfg(windows)]
#[expect(unsafe_code, reason = "calls the Windows API")]
mod job {
    use std::any::Any;
    use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};

    use process_wrap::std::{ChildWrapper, JobObjectChild};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::{
        IsProcessInJob, JobObjectBasicProcessIdList, QueryInformationJobObject,
    };
    use windows::Win32::System::Threading::{
        INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        WaitForSingleObject,
    };

    /// `JOBOBJECT_BASIC_PROCESS_ID_LIST` with room for more processes than a bundled program
    /// starts.
    #[repr(C)]
    struct Ids {
        assigned: u32,
        listed: u32,
        ids: [usize; 64],
    }

    /// The processes that ran in a job when it was read.
    pub(super) struct Tree(Vec<OwnedHandle>);

    impl Tree {
        pub(super) fn of(child: &dyn ChildWrapper) -> Self {
            let child: &dyn Any = child;
            let child = child
                .downcast_ref::<JobObjectChild>()
                .expect("`spawn` puts `KillOnDrop` directly around `JobObject`");
            let job = HANDLE(child.job_handle().as_handle().as_raw_handle());
            let mut list = Ids {
                assigned: 0,
                listed: 0,
                ids: [0; 64],
            };
            // SAFETY: `child` keeps the job open, and `list` has the size given.
            let read = unsafe {
                QueryInformationJobObject(
                    Some(job),
                    JobObjectBasicProcessIdList,
                    (&raw mut list).cast(),
                    size_of::<Ids>() as u32,
                    None,
                )
            };
            debug_assert!(
                read.is_ok() && list.assigned == list.listed,
                "listed {} of {} processes: {read:?}",
                list.listed,
                list.assigned
            );
            let ids = &list.ids[..list.listed as usize];
            Self(ids.iter().filter_map(|id| open(job, *id as u32)).collect())
        }

        /// Waits until every process is gone.
        pub(super) fn wait(&self) {
            for process in &self.0 {
                // SAFETY: `process` is open.
                unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), INFINITE) };
            }
        }

        #[cfg(test)]
        pub(super) fn running(&self) -> Vec<bool> {
            use windows::Win32::Foundation::WAIT_TIMEOUT;
            (self.0.iter())
                // SAFETY: `process` is open.
                .map(|process| unsafe {
                    WaitForSingleObject(HANDLE(process.as_raw_handle()), 0) == WAIT_TIMEOUT
                })
                .collect()
        }
    }

    /// Opens process `id`, unless it ended and another process has its ID.
    fn open(job: HANDLE, id: u32) -> Option<OwnedHandle> {
        let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: the new handle has no other owner.
        let process =
            unsafe { OwnedHandle::from_raw_handle(OpenProcess(access, false, id).ok()?.0) };
        let mut inside = false.into();
        // SAFETY: both handles are open.
        unsafe { IsProcessInJob(HANDLE(process.as_raw_handle()), Some(job), &raw mut inside) }
            .ok()?;
        inside.as_bool().then_some(process)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::net::TcpListener;
    use std::process::Stdio;

    use super::*;

    /// yt-dlp unpacks itself into its temporary folder and runs from there as a second process,
    /// so a caller can delete the folder only once both are gone.
    #[test]
    fn a_stop_returns_once_every_process_is_gone() {
        let temp = tempfile::tempdir().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut command = command(&bundled(&crate::test_tools(), "yt-dlp").unwrap());
        command
            .args(["--ignore-config", "--no-cache-dir"])
            .arg(format!("http://{}", server.local_addr().unwrap()))
            .env("TEMP", temp.path())
            .env("TMP", temp.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut process = Process::spawn(command).unwrap();
        let _unanswered = server.accept().unwrap();
        let tree = job::Tree::of(process.0.inner());
        assert!(tree.running().len() >= 2 && !tree.running().contains(&false));
        process.stop();
        assert!(!tree.running().contains(&true), "{:?}", tree.running());
        temp.close().unwrap();
    }
}
