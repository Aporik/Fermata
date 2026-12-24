//! The program that receives one part: yt-dlp with its ffmpeg downloader, or in tests ffmpeg
//! alone, which yt-dlp runs the same way.

use std::ffi::OsString;
use std::fs;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::assume;
use crate::process::{Process, bundled, command};
use crate::youtube::account::Account;
use crate::youtube::download::Quality;

/// Starts receiving one part.
pub trait Capture: Send + Sync {
    /// Starts receiving `video` from playlist index `index` into `folder` as `<stem>.<ext>`.
    /// `dvr` is what the last probe that knew said.
    fn start(
        &self,
        video: &str,
        dvr: Option<bool>,
        index: i64,
        folder: &Path,
        stem: &str,
    ) -> io::Result<Running>;
}

/// A running capture. Dropping it stops the program and everything it started.
pub struct Running {
    process: Process,
    lines: Receiver<String>,
    /// Removed once the program has stopped, such as a cookie file.
    cleanup: Vec<PathBuf>,
}

impl Running {
    /// Starts `command` with stderr read line by line, splitting ffmpeg's progress lines too.
    pub(crate) fn spawn(
        mut command: std::process::Command,
        cleanup: Vec<PathBuf>,
    ) -> io::Result<Self> {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut process = Process::spawn(command)?;
        let stderr = process.stderr().expect("stderr is piped");
        let (send, lines) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            let mut byte = [0; 1];
            while let Ok(1) = reader.read(&mut byte) {
                if matches!(byte[0], b'\r' | b'\n') {
                    if !line.is_empty() {
                        let text = String::from_utf8_lossy(&line).into_owned();
                        if send.send(text).is_err() {
                            return;
                        }
                        line.clear();
                    }
                } else if line.len() < 64 * 1024 {
                    line.push(byte[0]);
                }
            }
        });
        Ok(Self {
            process,
            lines,
            cleanup,
        })
    }

    /// The next line, `Ok(None)` after `wait` without one, or `Err` once the program has ended.
    pub(super) fn line(&self, wait: Duration) -> Result<Option<String>, ()> {
        match self.lines.recv_timeout(wait) {
            Ok(line) => Ok(Some(line)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(()),
        }
    }

    /// Stops the program and everything it started, and waits for them.
    pub(super) fn stop(&mut self) {
        self.process.stop();
        self.clean();
    }

    /// Waits for the program, which has closed its output.
    pub(super) fn wait(&mut self) {
        let _ = self.process.wait();
        self.clean();
    }

    fn clean(&mut self) {
        for path in self.cleanup.drain(..) {
            let _ = fs::remove_file(path);
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

/// yt-dlp over HLS, as [`assume::transport`] says. It writes MPEG-TS straight to the part's
/// file, with no `.part` name and no fixup, so a kill leaves a readable file.
pub struct YtDlp {
    yt_dlp: PathBuf,
    deno: PathBuf,
    /// Holds `ffmpeg` and `ffprobe`.
    tools: PathBuf,
    quality: Quality,
    /// yt-dlp's temporary files and each part's cookie file, outside the Archive.
    temp: PathBuf,
    /// Signs every part in, for a members-only or age-restricted stream.
    account: Option<Arc<dyn Account + Send>>,
    /// The address the video ID completes. Tests point it at a local server.
    pub(super) page: String,
}

impl YtDlp {
    /// `None` when a bundled program is missing from `tools`.
    pub fn new(
        yt_dlp: PathBuf,
        tools: &Path,
        quality: Quality,
        temp: PathBuf,
        account: Option<Arc<dyn Account + Send>>,
    ) -> Option<Self> {
        let deno = bundled(tools, "deno")?;
        let ffmpeg = bundled(tools, "ffmpeg")?;
        Some(Self {
            yt_dlp,
            deno,
            tools: ffmpeg.parent()?.to_owned(),
            quality,
            temp,
            account,
            page: "https://www.youtube.com/watch?v=".to_owned(),
        })
    }
}

impl Capture for YtDlp {
    fn start(
        &self,
        video: &str,
        dvr: Option<bool>,
        index: i64,
        folder: &Path,
        stem: &str,
    ) -> io::Result<Running> {
        let temp = self.temp.join(stem);
        fs::create_dir_all(&temp)?;
        let mut command = command(&self.yt_dlp);
        let mut cleanup = Vec::new();
        match self.account.as_ref().and_then(|account| account.session()) {
            Some(session) => {
                let cookies = temp.join("cookies.txt");
                fs::write(&cookies, session.jar.to_netscape())?;
                command.arg("--cookies").arg(&cookies);
                if let Some(id) = &session.data_sync_id {
                    command
                        .arg("--extractor-args")
                        .arg(format!("youtube:data_sync_id={id}"));
                }
                cleanup.push(cookies);
            }
            None => {
                command.arg("--no-cookies");
            }
        }
        let mut deno = OsString::from("deno:");
        deno.push(&self.deno);
        command
            .args([
                "--ignore-config",
                "--no-plugin-dirs",
                "--no-remote-components",
            ])
            .args(["--no-update", "--no-cache-dir", "--no-cookies-from-browser"])
            .args(["--no-js-runtimes", "--js-runtimes"])
            .arg(deno)
            .arg("--ffmpeg-location")
            .arg(&self.tools)
            .args([
                "--no-playlist",
                "--newline",
                "--no-part",
                "--fixup",
                "never",
            ])
            .args(["--format", &assume::format(self.quality, dvr)])
            .args(assume::transport(index))
            // No `temp:` path: yt-dlp would write there and move the file only on a clean exit.
            .arg("--paths")
            .arg(folder)
            .args(["--output", &format!("{stem}.%(ext)s")])
            .arg("--")
            .arg(format!("{}{video}", self.page))
            .current_dir(&temp)
            .env("TEMP", &temp)
            .env("TMP", &temp)
            .env("TMPDIR", &temp)
            .env("PYTHONIOENCODING", "utf-8")
            .env("DENO_DIR", temp.join(".deno"))
            .env("DENO_NO_UPDATE_CHECK", "1");
        Running::spawn(command, cleanup)
    }
}

/// ffmpeg reading an HLS playlist directly, as yt-dlp's ffmpeg downloader does.
#[cfg(test)]
pub(crate) struct Ffmpeg {
    pub ffmpeg: PathBuf,
    pub playlist: String,
}

#[cfg(test)]
impl Capture for Ffmpeg {
    fn start(
        &self,
        _: &str,
        _: Option<bool>,
        index: i64,
        folder: &Path,
        stem: &str,
    ) -> io::Result<Running> {
        let mut command = command(&self.ffmpeg);
        command
            .args(["-hide_banner", "-nostdin", "-y"])
            .args(["-live_start_index", &index.to_string()])
            .args(["-i", &self.playlist])
            .args(["-map", "0", "-c", "copy", "-f", "mpegts"])
            .arg(folder.join(format!("{stem}.ts")));
        Running::spawn(command, Vec::new())
    }
}
