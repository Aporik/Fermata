//! The yt-dlp that saves run: a verified download from yt-dlp's releases, or the bundled copy.
//!
//! Downloads live in `tools/yt-dlp/<tag>/yt-dlp.exe` beside the Workspaces, and `active.json`
//! there records the channel, the active tag, and the previous one. Each save resolves its yt-dlp
//! when it starts and holds it until it ends, so an update never touches a running save, and a
//! tag's folder is deleted only once no save holds it. While a recording runs, no check runs at
//! all: one that comes due waits until the last recording ends.

mod release;
mod signature;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use fermata_core::import::Cancel;
use fermata_core::youtube::download::{bundled_yt_dlp, yt_dlp_version};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel as Events;

use crate::diagnostics;
use crate::media::{lock, shell};
use fermata_core::diagnostics::{Event, Tool, ToolOutcome};
use release::{EXE, Error, Releases, storage};
pub use release::{Repo, Tag, UpdateFailure};

/// Development builds run the bundled programs from this folder when it is set.
const TOOLS_VARIABLE: &str = "FERMATA_TOOLS";
const RECORD: &str = "active.json";
/// Locked by the one process that writes the folder, so a second Fermata only resolves.
const LOCK: &str = "fermata.lock";
/// Holds `--version` runs, each in its own folder.
const TEMP: &str = "temp";
/// How often a running app checks for a newer release.
#[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// How often a save that waits for a check looks for cancellation.
const POLL: Duration = Duration::from_millis(100);

/// The name a unit enum variant serializes as.
fn name(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The folder of the bundled yt-dlp, Deno, `ffmpeg`, and `ffprobe`: beside the executable, or
/// in `FERMATA_TOOLS` in a development build.
pub fn bundled_folder() -> PathBuf {
    if cfg!(debug_assertions)
        && let Some(folder) = std::env::var_os(TOOLS_VARIABLE)
    {
        return folder.into();
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned))
        .unwrap_or_default()
}

/// Where yt-dlp comes from. `bundled` never updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum YtDlpChannel {
    #[default]
    Nightly,
    Stable,
    Bundled,
}

impl YtDlpChannel {
    fn repo(self) -> Option<Repo> {
        match self {
            Self::Nightly => Some(Repo::Nightly),
            Self::Stable => Some(Repo::Stable),
            Self::Bundled => None,
        }
    }
}

/// A downloaded release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Install {
    pub repo: Repo,
    pub tag: Tag,
}

/// `active.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    channel: YtDlpChannel,
    active: Option<Install>,
    previous: Option<Install>,
    /// The tag that the person rolled back from. Only a check that they start installs it again.
    skipped: Option<Tag>,
}

/// The yt-dlp that one save runs. The save holds it until it ends.
#[derive(Debug)]
pub struct Resolved {
    pub path: PathBuf,
    /// `None` for the bundled copy.
    pub install: Option<Install>,
}

/// Runs `yt-dlp --version` with a temporary folder.
type Probe = fn(&Path, &Path) -> io::Result<String>;

/// The yt-dlp of this install, and its updates. Lives for the whole run.
pub struct YtDlp {
    /// `tools/yt-dlp`, which holds only what this type writes.
    root: PathBuf,
    /// The lock on `fermata.lock`. Without it, this process neither checks nor changes the
    /// folder, because another process owns it or the record could not be read.
    writer: Option<File>,
    bundled: Option<PathBuf>,
    releases: Releases,
    probe: Probe,
    /// Held through each check, rollback, channel change, and `--version` probe, so they run
    /// one at a time and cleanup never removes a folder one of them is using.
    serial: Mutex<()>,
    state: Mutex<ToolState>,
    holds: Mutex<Holds>,
    listeners: Mutex<Vec<Events<YtDlpStatus>>>,
}

/// Recordings that hold updates back, and the check they deferred.
#[derive(Default)]
struct Holds {
    count: usize,
    /// A check came due while held. `true` when the person started one.
    deferred: Option<bool>,
}

/// Holds updates back until dropped, while a recording runs.
pub struct Hold(Arc<YtDlp>);

impl Drop for Hold {
    fn drop(&mut self) {
        let deferred = {
            let mut holds = lock(&self.0.holds);
            holds.count -= 1;
            if holds.count == 0 {
                holds.deferred.take()
            } else {
                None
            }
        };
        if let Some(manual) = deferred {
            let tool = self.0.clone();
            thread::spawn(move || tool.check(manual, Instant::now()));
        }
    }
}

struct ToolState {
    record: Record,
    /// Every yt-dlp handed to a save.
    handed: Vec<Weak<Resolved>>,
    checking: bool,
    /// When the last check started.
    started: Option<Instant>,
    last: Option<YtDlpCheck>,
    bundled_version: Option<String>,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct YtDlpStatus {
    channel: YtDlpChannel,
    /// What the next save runs. `None` when even the bundled copy is missing.
    current: Option<YtDlpCurrent>,
    /// The tag that a rollback returns to.
    previous: Option<String>,
    checking: bool,
    last_check: Option<YtDlpCheck>,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct YtDlpCurrent {
    /// The release tag, which is also what `--version` prints. `None` while the bundled
    /// copy's version is unknown.
    version: Option<String>,
    downloaded: bool,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct YtDlpCheck {
    /// RFC 3339 UTC.
    at: String,
    outcome: YtDlpOutcome,
}

#[derive(Clone, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum YtDlpOutcome {
    UpToDate,
    Updated {
        tag: String,
    },
    Failed {
        failure: UpdateFailure,
        detail: String,
    },
}

impl YtDlp {
    /// Reads `active.json` in `root` and starts checking for updates in the background, at
    /// once and then every 6 hours.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn start(root: PathBuf, bundled: &Path) -> Arc<Self> {
        let tool = Arc::new(Self::new(
            root,
            bundled_yt_dlp(bundled),
            Releases::github(),
            yt_dlp_version,
        ));
        let background = tool.clone();
        thread::spawn(move || background.run());
        tool
    }

    fn new(root: PathBuf, bundled: Option<PathBuf>, releases: Releases, probe: Probe) -> Self {
        let mut writer = fs::create_dir_all(&root)
            .and_then(|()| {
                File::options()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(root.join(LOCK))
            })
            .ok()
            .filter(|file| file.try_lock().is_ok());
        // A missing or damaged record starts over on the default channel with the bundled copy,
        // and the next check downloads the newest release again. A record that exists but
        // cannot be read now is left alone.
        let record = match fs::read(root.join(RECORD)) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Record::default(),
            Err(_) => {
                writer = None;
                Record::default()
            }
        };
        Self {
            root,
            writer,
            bundled,
            releases,
            probe,
            serial: Mutex::default(),
            state: Mutex::new(ToolState {
                record,
                handed: Vec::new(),
                checking: false,
                started: None,
                last: None,
                bundled_version: None,
            }),
            holds: Mutex::default(),
            listeners: Mutex::default(),
        }
    }

    fn run(&self) {
        {
            let _serial = lock(&self.serial);
            if self.writer.is_some() {
                // What an earlier run left, since no other process runs `--version` here.
                let _ = fs::remove_dir_all(self.root.join(TEMP));
            }
            let version = self
                .bundled
                .as_deref()
                .and_then(|bundled| self.version(bundled, "bundled").ok());
            let mut state = lock(&self.state);
            state.bundled_version = version;
            self.collect(&mut state);
        }
        self.emit();
        loop {
            self.check(false, Instant::now());
            let next = Instant::now() + EVERY;
            while let Some(wait) = next
                .checked_duration_since(Instant::now())
                .filter(|wait| !wait.is_zero())
            {
                thread::park_timeout(wait);
            }
        }
    }

    /// The yt-dlp for a save that starts now: the active download, else the previous one, else
    /// the bundled copy. `None` when none of them is there.
    pub fn resolve(&self) -> Option<Arc<Resolved>> {
        let mut state = lock(&self.state);
        let resolved = Arc::new(self.pick(&state.record)?);
        state.handed.retain(|handed| handed.strong_count() > 0);
        state.handed.push(Arc::downgrade(&resolved));
        Some(resolved)
    }

    /// Holds every check back until the returned guard drops, as while a recording runs. A check
    /// that comes due meanwhile runs once the last guard drops.
    pub fn hold(self: &Arc<Self>) -> Hold {
        lock(&self.holds).count += 1;
        Hold(self.clone())
    }

    /// The tag of `used`: its release, or the bundled copy's version once known.
    pub fn tag(&self, used: &Resolved) -> Option<String> {
        match &used.install {
            Some(install) => Some(install.tag.to_string()),
            None => lock(&self.state).bundled_version.clone(),
        }
    }

    fn pick(&self, record: &Record) -> Option<Resolved> {
        if record.channel != YtDlpChannel::Bundled {
            for install in [&record.active, &record.previous].into_iter().flatten() {
                let path = self.exe(&install.tag);
                if path.is_file() {
                    return Some(Resolved {
                        path,
                        install: Some(install.clone()),
                    });
                }
            }
        }
        self.bundled.clone().map(|path| Resolved {
            path,
            install: None,
        })
    }

    /// After a save with `used` failed as outdated, checks for a newer release unless a check
    /// started since `since`, when the save started. Returns the yt-dlp to try once more with,
    /// if it differs from `used`. Stops waiting for the check when `cancel` is set, so a
    /// cancelled save or a closing app does not wait for a download.
    pub fn after_outdated(
        self: &Arc<Self>,
        used: &Resolved,
        since: Instant,
        cancel: &Cancel,
    ) -> Option<Arc<Resolved>> {
        let (send, checked) = mpsc::channel();
        let tool = self.clone();
        thread::spawn(move || {
            tool.check(false, since);
            let _ = send.send(());
        });
        while let Err(RecvTimeoutError::Timeout) = checked.recv_timeout(POLL) {
            if cancel.is_cancelled() {
                return None;
            }
        }
        self.resolve().filter(|next| next.path != used.path)
    }

    /// Installs the newest release of the channel when it differs from the active one. An
    /// automatic check skips the tag that the person rolled back from. Does nothing when a
    /// check started at or after `requested`, and waits for the last [`Hold`] to drop.
    pub fn check(&self, manual: bool, requested: Instant) {
        let _serial = lock(&self.serial);
        if self.writer.is_none() {
            return;
        }
        {
            let mut holds = lock(&self.holds);
            if holds.count > 0 {
                holds.deferred = Some(holds.deferred.unwrap_or(false) || manual);
                return;
            }
        }
        let repo = {
            let mut state = lock(&self.state);
            let Some(repo) = state.record.channel.repo() else {
                return;
            };
            if !manual && state.started.is_some_and(|started| started >= requested) {
                return;
            }
            state.started = Some(Instant::now());
            state.checking = true;
            repo
        };
        self.emit();
        let outcome = match self.update(repo, manual) {
            Ok(None) => YtDlpOutcome::UpToDate,
            Ok(Some(tag)) => YtDlpOutcome::Updated {
                tag: tag.to_string(),
            },
            Err(error) => YtDlpOutcome::Failed {
                failure: error.failure,
                detail: error.detail,
            },
        };
        let active = || {
            let state = lock(&self.state);
            match self.pick(&state.record)?.install {
                Some(install) => Some(install.tag.to_string()),
                None => state.bundled_version.clone(),
            }
        };
        diagnostics::emit(Event::Tool(match &outcome {
            YtDlpOutcome::UpToDate => Tool::Check {
                manual,
                channel: name(repo),
                outcome: ToolOutcome::UpToDate,
                tag: active(),
                failure: None,
            },
            YtDlpOutcome::Updated { tag } => Tool::Check {
                manual,
                channel: name(repo),
                outcome: ToolOutcome::Updated,
                tag: Some(tag.clone()),
                failure: None,
            },
            YtDlpOutcome::Failed { failure, .. } => Tool::Check {
                manual,
                channel: name(repo),
                outcome: ToolOutcome::Failed,
                tag: active(),
                failure: Some(name(failure)),
            },
        }));
        {
            let mut state = lock(&self.state);
            state.checking = false;
            state.last = Some(YtDlpCheck {
                at: Timestamp::now().to_string(),
                outcome,
            });
            // Removes what a failed install left.
            self.collect(&mut state);
        }
        self.emit();
    }

    /// Returns the tag it installed, or `None` when nothing changed.
    fn update(&self, repo: Repo, manual: bool) -> Result<Option<Tag>, Error> {
        let tag = self.releases.latest(repo)?;
        let install = Install {
            repo,
            tag: tag.clone(),
        };
        let record = lock(&self.state).record.clone();
        let current = record.active.as_ref() == Some(&install);
        // A check the person starts hashes and runs the active copy again, which replaces a
        // damaged one.
        if !manual
            && ((current && self.exe(&tag).is_file()) || record.skipped.as_ref() == Some(&tag))
        {
            return Ok(None);
        }
        let expected = self.releases.checksum(repo, &tag)?;
        self.place(repo, &tag, &expected)?;
        let printed = self
            .version(&self.exe(&tag), tag.as_str())
            .map_err(|error| Error::new(UpdateFailure::Version, error))?;
        if printed != tag.as_str() {
            return Err(Error::new(
                UpdateFailure::Version,
                format!("{tag} prints {printed:?} as its version"),
            ));
        }
        if current {
            return Ok(None);
        }
        let mut state = lock(&self.state);
        let mut record = state.record.clone();
        let replaced = record.active.replace(install);
        // A vanished active copy keeps the previous one, which saves run meanwhile.
        if replaced
            .as_ref()
            .is_some_and(|old| self.exe(&old.tag).is_file())
        {
            record.previous = replaced;
        }
        record.skipped = None;
        self.commit(&mut state, record)?;
        Ok(Some(tag))
    }

    /// Puts a `yt-dlp.exe` that matches `expected` in the tag's folder, under a temporary name
    /// until it matches.
    fn place(&self, repo: Repo, tag: &Tag, expected: &[u8; 32]) -> Result<(), Error> {
        let exe = self.exe(tag);
        if release::sha256(&exe).is_ok_and(|hash| hash == *expected) {
            return Ok(());
        }
        let folder = self.root.join(tag.as_str());
        fs::create_dir_all(&folder).map_err(storage(&folder))?;
        let part = folder.join(format!("{EXE}.part"));
        let placed = self
            .releases
            .download(repo, tag, expected, &part)
            .and_then(|()| fs::rename(&part, &exe).map_err(storage(&exe)));
        if placed.is_err() {
            let _ = fs::remove_file(&part);
        }
        placed
    }

    /// What `--version` prints, with a temporary folder named after `name` and this process
    /// that is removed after.
    fn version(&self, exe: &Path, name: &str) -> io::Result<String> {
        let temp = self
            .root
            .join(TEMP)
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp)?;
        let version = (self.probe)(exe, &temp);
        let _ = fs::remove_dir_all(&temp);
        version
    }

    /// Makes the tag that the previous update replaced active again. Automatic checks then
    /// skip the tag it replaces.
    pub fn roll_back(&self) -> Result<(), String> {
        let _serial = lock(&self.serial);
        self.writable()?;
        let mut state = lock(&self.state);
        let record = &state.record;
        let (Some(active), Some(previous)) = (record.active.clone(), record.previous.clone())
        else {
            return Err("there is no earlier yt-dlp to roll back to".into());
        };
        if !self.exe(&previous.tag).is_file() {
            return Err(format!("yt-dlp {} is no longer there", previous.tag));
        }
        let rollback = Tool::Rollback {
            from: active.tag.to_string(),
            to: previous.tag.to_string(),
        };
        let record = Record {
            channel: record.channel,
            skipped: Some(active.tag.clone()),
            active: Some(previous),
            previous: Some(active),
        };
        self.commit(&mut state, record)
            .map_err(|error| error.detail)?;
        drop(state);
        diagnostics::emit(Event::Tool(rollback));
        self.emit();
        Ok(())
    }

    /// Switches the channel. The next check installs that channel's newest release.
    pub fn set_channel(&self, channel: YtDlpChannel) -> Result<(), String> {
        let _serial = lock(&self.serial);
        self.writable()?;
        let mut state = lock(&self.state);
        let record = Record {
            channel,
            ..state.record.clone()
        };
        self.commit(&mut state, record)
            .map_err(|error| error.detail)?;
        drop(state);
        diagnostics::emit(Event::Tool(Tool::Channel {
            channel: name(channel),
        }));
        self.emit();
        Ok(())
    }

    fn writable(&self) -> Result<(), String> {
        match self.writer {
            Some(_) => Ok(()),
            None => {
                Err("another Fermata window manages yt-dlp, or its record could not be read".into())
            }
        }
    }

    /// Replaces `active.json` whole, so a crash leaves the previous record or the new one, then
    /// removes the folders that nothing needs anymore.
    fn commit(&self, state: &mut ToolState, record: Record) -> Result<(), Error> {
        let path = self.root.join(RECORD);
        let temporary = self.root.join(format!("{RECORD}.tmp"));
        let json = serde_json::to_vec_pretty(&record).expect("the record serializes");
        fs::create_dir_all(&self.root)
            .and_then(|()| File::create(&temporary))
            .and_then(|mut file| {
                file.write_all(&json)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temporary, &path))
            .map_err(storage(&path))?;
        state.record = record;
        self.collect(state);
        Ok(())
    }

    /// Removes every folder except the active and previous tags and those a save holds. Runs
    /// only while `serial` is held, so no install is under way.
    fn collect(&self, state: &mut ToolState) {
        if self.writer.is_none() {
            return;
        }
        state.handed.retain(|handed| handed.strong_count() > 0);
        let held = state.handed.iter().filter_map(Weak::upgrade);
        let kept: HashSet<String> = [state.record.active.clone(), state.record.previous.clone()]
            .into_iter()
            .flatten()
            .chain(held.filter_map(|resolved| resolved.install.clone()))
            .map(|install| install.tag.to_string())
            .chain([TEMP.to_owned()])
            .collect();
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) && !kept.contains(&name) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    fn exe(&self, tag: &Tag) -> PathBuf {
        self.root.join(tag.as_str()).join(EXE)
    }

    pub fn status(&self) -> YtDlpStatus {
        let state = lock(&self.state);
        let current = self
            .pick(&state.record)
            .map(|resolved| match resolved.install {
                Some(install) => YtDlpCurrent {
                    version: Some(install.tag.to_string()),
                    downloaded: true,
                },
                None => YtDlpCurrent {
                    version: state.bundled_version.clone(),
                    downloaded: false,
                },
            });
        YtDlpStatus {
            channel: state.record.channel,
            current,
            previous: state
                .record
                .previous
                .as_ref()
                .filter(|previous| self.exe(&previous.tag).is_file())
                .map(|previous| previous.tag.to_string()),
            checking: state.checking,
            last_check: state.last.clone(),
        }
    }

    /// The release page of the downloaded yt-dlp that saves run, with its source and notices.
    fn release_page(&self) -> Option<String> {
        let state = lock(&self.state);
        let install = self.pick(&state.record)?.install?;
        Some(self.releases.page(install.repo, &install.tag))
    }

    fn emit(&self) {
        let status = self.status();
        lock(&self.listeners).retain(|listener| listener.send(status.clone()).is_ok());
    }
}

#[tauri::command]
#[specta::specta]
pub async fn yt_dlp_status(tool: State<'_, Arc<YtDlp>>) -> Result<YtDlpStatus, String> {
    let tool = tool.inner().clone();
    tauri::async_runtime::spawn_blocking(move || tool.status())
        .await
        .map_err(|error| error.to_string())
}

/// Checks for a newer release now and installs it, even one that the person rolled back from.
#[tauri::command]
#[specta::specta]
pub async fn check_yt_dlp(tool: State<'_, Arc<YtDlp>>) -> Result<YtDlpStatus, String> {
    let tool = tool.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        tool.check(true, Instant::now());
        tool.status()
    })
    .await
    .map_err(|error| error.to_string())
}

/// Switches the channel and installs its newest release.
#[tauri::command]
#[specta::specta]
pub async fn set_yt_dlp_channel(
    channel: YtDlpChannel,
    tool: State<'_, Arc<YtDlp>>,
) -> Result<YtDlpStatus, String> {
    let tool = tool.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        tool.set_channel(channel)?;
        tool.check(true, Instant::now());
        Ok(tool.status())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn roll_back_yt_dlp(tool: State<'_, Arc<YtDlp>>) -> Result<YtDlpStatus, String> {
    let tool = tool.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        tool.roll_back()?;
        Ok(tool.status())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Opens the release page of the downloaded yt-dlp in the browser.
#[tauri::command]
#[specta::specta]
pub async fn open_yt_dlp_release(tool: State<'_, Arc<YtDlp>>) -> Result<(), String> {
    let tool = tool.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let page = tool.release_page().ok_or("saves run the bundled yt-dlp")?;
        shell::open_address(&page)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub fn subscribe_yt_dlp_events(
    on_event: Events<YtDlpStatus>,
    tool: State<'_, Arc<YtDlp>>,
) -> Result<(), String> {
    lock(&tool.listeners).push(on_event);
    Ok(())
}
