//! The alpha log: events in `logs/<archive-id>/events-<YYYY-MM-DD>.jsonl` beside the Workspaces,
//! one file per UTC day. The `Diagnostics` row of the roadmap holds the decisions.
//!
//! [`emit`] never blocks and never fails its caller. One thread writes every line, and a full
//! queue or a failed write drops events. Events before an Archive opens wait for it in memory.

mod events;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use fermata_core::archive::ArchiveId;
use fermata_core::diagnostics::{Event, Line};
use jiff::civil::Date;
use jiff::tz::Offset;
use jiff::{SignedDuration, Timestamp};

use crate::media::lock;

pub use events::*;
#[cfg(test)]
pub use tests::capture;

/// Day files older than this are deleted at launch.
const KEEP: SignedDuration = SignedDuration::from_hours(90 * 24);
/// Events that wait for the writer, or for an Archive, before new ones are dropped.
const QUEUE: usize = 4096;
/// How long quitting waits for the last lines.
const FLUSH: Duration = Duration::from_secs(2);
const PREFIX: &str = "events-";
const SUFFIX: &str = ".jsonl";

enum Message {
    Line(Line),
    Archive(ArchiveId),
    Flush(mpsc::Sender<()>),
}

struct Log {
    writer: SyncSender<Message>,
    /// The `logs` folder.
    root: PathBuf,
    /// The Archive whose folder the person opens.
    archive: Mutex<Option<ArchiveId>>,
}

static LOG: OnceLock<Log> = OnceLock::new();

/// Starts writing under `root`, the `logs` folder, and deletes old day files there.
#[cfg_attr(test, expect(dead_code, reason = "only the app starts the log"))]
pub fn start(root: PathBuf) {
    let (writer, receive) = mpsc::sync_channel(QUEUE);
    let log = Log {
        writer,
        root: root.clone(),
        archive: Mutex::new(None),
    };
    if LOG.set(log).is_ok() {
        thread::spawn(move || run(&root, &receive));
    }
}

/// Logs `event` now. Does nothing before [`start`].
pub fn emit(event: Event) {
    #[cfg(test)]
    let Some(event) = tests::captured(event) else {
        return;
    };
    send(Message::Line(Line {
        at: Timestamp::now(),
        event,
    }));
}

/// Writes later events, and those that waited, into the folder of `archive`.
pub fn archive(archive: ArchiveId) {
    if let Some(log) = LOG.get() {
        *lock(&log.archive) = Some(archive);
    }
    send(Message::Archive(archive));
}

/// Opens the folder of the open Archive's log, or of every log before an Archive opens.
#[tauri::command]
#[specta::specta]
pub fn open_log_folder() -> Result<(), String> {
    let log = LOG.get().ok_or("the log has not started")?;
    let archive = *lock(&log.archive);
    let folder = archive.map_or_else(
        || log.root.clone(),
        |archive| log.root.join(archive.to_string()),
    );
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    tauri_plugin_opener::open_path(folder, None::<&str>).map_err(|error| error.to_string())
}

/// Waits a moment for the lines sent so far, as before quitting.
#[cfg_attr(test, expect(dead_code, reason = "only the app quits"))]
pub fn flush() {
    let (done, wait) = mpsc::channel();
    send(Message::Flush(done));
    let _ = wait.recv_timeout(FLUSH);
}

fn send(message: Message) {
    if let Some(log) = LOG.get() {
        match log.writer.try_send(message) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => report("the log queue is full"),
        }
    }
}

fn run(root: &Path, receive: &Receiver<Message>) {
    prune(root, Timestamp::now());
    let mut writer = Writer::new(root.to_owned());
    for message in receive {
        match message {
            Message::Line(line) => writer.write(line),
            Message::Archive(archive) => writer.set_archive(archive),
            Message::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

/// Appends lines to the day file of the open Archive.
struct Writer {
    root: PathBuf,
    archive: Option<ArchiveId>,
    /// Lines before an Archive opened.
    waiting: VecDeque<Line>,
    open: Option<(Date, File)>,
}

impl Writer {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            archive: None,
            waiting: VecDeque::new(),
            open: None,
        }
    }

    fn set_archive(&mut self, archive: ArchiveId) {
        if self.archive != Some(archive) {
            self.archive = Some(archive);
            self.open = None;
        }
        for line in std::mem::take(&mut self.waiting) {
            self.write(line);
        }
    }

    fn write(&mut self, line: Line) {
        let Some(archive) = self.archive else {
            if self.waiting.len() == QUEUE {
                self.waiting.pop_front();
            }
            self.waiting.push_back(line);
            return;
        };
        let day = utc_day(line.at);
        let mut text = match serde_json::to_string(&line) {
            Ok(text) => text,
            Err(error) => return report(&error.to_string()),
        };
        text.push('\n');
        let written = match &mut self.open {
            Some((open, file)) if *open == day => file.write_all(text.as_bytes()),
            _ => self.day_file(archive, day).and_then(|mut file| {
                file.write_all(text.as_bytes())?;
                self.open = Some((day, file));
                Ok(())
            }),
        };
        if let Err(error) = written {
            // The next line opens the file again.
            self.open = None;
            report(&error.to_string());
        }
    }

    fn day_file(&self, archive: ArchiveId, day: Date) -> io::Result<File> {
        let folder = self.root.join(archive.to_string());
        fs::create_dir_all(&folder)?;
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join(file_name(day)))
    }
}

fn utc_day(at: Timestamp) -> Date {
    Offset::UTC.to_datetime(at).date()
}

fn file_name(day: Date) -> String {
    format!("{PREFIX}{day}{SUFFIX}")
}

/// Deletes the day files under `root` whose day ended more than 90 days before `now`.
fn prune(root: &Path, now: Timestamp) {
    let Ok(archives) = fs::read_dir(root) else {
        return;
    };
    let oldest = utc_day(now - KEEP);
    for folder in archives.flatten() {
        let Ok(days) = fs::read_dir(folder.path()) else {
            continue;
        };
        for file in days.flatten() {
            let name = file.file_name();
            let day = name
                .to_str()
                .and_then(|name| name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX))
                .and_then(|day| day.parse::<Date>().ok());
            if day.is_some_and(|day| day < oldest) {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

/// Says once that logging failed, so a full disk does not flood the console.
fn report(error: &str) {
    static REPORTED: AtomicBool = AtomicBool::new(false);
    if !REPORTED.swap(true, Ordering::Relaxed) {
        eprintln!("diagnostics: {error}");
    }
}
