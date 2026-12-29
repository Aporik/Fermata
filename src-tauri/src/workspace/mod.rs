//! Which Archive this install opens, and where its Workspaces live.

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use fermata_core::archive::{self, Archive, ArchiveId, ProblemKind, RecordError};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::autostart::Autostart;
use crate::background::Background;
use crate::media::{
    ARCHIVE_VARIABLE, Library, Opened, check_root, lock, open_archive, run_blocking,
};

/// Replaces the app's local data folder as the home of Workspaces, such as in development.
const WORKSPACE_VARIABLE: &str = "FERMATA_WORKSPACE";
/// Names the Archive that later launches reopen. Lives beside the Workspaces.
const CHOSEN: &str = "chosen-archive.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Chosen {
    root: PathBuf,
    /// Names the Workspace to browse while the root is disconnected.
    archive: ArchiveId,
}

/// The Workspaces of this install and the Archive it opens at launch.
pub struct Home {
    /// Holds one Workspace per Archive ID and the chosen Archive.
    workspaces: PathBuf,
    mode: Mode,
}

enum Mode {
    /// Opens only the root in `FERMATA_ARCHIVE`, so development never touches a real Archive.
    Development(Option<OsString>),
    /// Reopens the root recorded in `chosen-archive.json`.
    Release,
}

#[derive(Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ArchiveIntent {
    /// Make a new Archive in an empty folder.
    Create,
    /// Open a folder that holds `archive.json`.
    Open,
}

/// Why an attempt left nothing open.
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Refusal {
    /// The folder the attempt named, if any.
    folder: Option<String>,
    cause: Cause,
    detail: String,
}

impl Refusal {
    fn at(folder: &Path, cause: Cause, detail: String) -> Self {
        Self {
            folder: Some(folder.display().to_string()),
            cause,
            detail,
        }
    }

    /// The Archive's folder is fine, but something else failed.
    fn other(folder: &Path, detail: String) -> Self {
        Self::at(folder, Cause::Other, detail)
    }

    fn of(folder: &Path, error: &archive::Error) -> Self {
        Self::at(folder, Cause::of(folder, error), error.to_string())
    }
}

/// What keeps a folder from opening as the Archive, in the terms that tell the person what to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Cause {
    /// The drive or network share is absent.
    NoDrive,
    NoFolder,
    /// The folder holds no `archive.json`.
    NotAnArchive,
    /// The folder holds an Archive other than the chosen one.
    AnotherArchive,
    /// A newer Fermata wrote `archive.json`.
    Newer,
    /// `archive.json` is damaged.
    Damaged,
    /// Another Fermata has the Archive open.
    InUse,
    /// A new Archive needs an empty folder.
    NotEmpty,
    Unreadable,
    Other,
}

impl Cause {
    fn of(folder: &Path, error: &archive::Error) -> Self {
        let absent = |path: &Path| path.try_exists().is_ok_and(|exists| !exists);
        if absent(folder) {
            return match folder.ancestors().last() {
                Some(drive) if absent(drive) => Self::NoDrive,
                _ => Self::NoFolder,
            };
        }
        match error {
            archive::Error::NotAnArchive(_) => Self::NotAnArchive,
            archive::Error::NotEmpty(_) => Self::NotEmpty,
            archive::Error::InUse(_) => Self::InUse,
            archive::Error::InvalidRecord {
                source: RecordError::Newer(_),
                ..
            } => Self::Newer,
            archive::Error::InvalidRecord { .. } => Self::Damaged,
            archive::Error::Io { .. } => Self::Unreadable,
            _ => Self::Other,
        }
    }

    /// Why the Archive `id` is not at `root`. `None` when it is.
    fn away(root: &Path, id: ArchiveId) -> Option<Self> {
        match Archive::id_at(root) {
            Ok(found) => (found != id).then_some(Self::AnotherArchive),
            Err(error) => Some(Self::of(root, &error)),
        }
    }
}

impl Home {
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn new(app_data: &Path) -> Self {
        Self {
            workspaces: std::env::var_os(WORKSPACE_VARIABLE)
                .map_or_else(|| app_data.join("workspaces"), PathBuf::from),
            mode: if cfg!(debug_assertions) {
                Mode::Development(std::env::var_os(ARCHIVE_VARIABLE))
            } else {
                Mode::Release
            },
        }
    }

    #[cfg(not(test))]
    pub fn music_folder(&self) -> PathBuf {
        self.workspaces
            .parent()
            .unwrap_or(&self.workspaces)
            .join("music")
    }

    /// The folder of the yt-dlp that Fermata downloads, beside the Workspaces, so that a
    /// development checkout keeps its own.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn yt_dlp_folder(&self) -> PathBuf {
        self.workspaces
            .parent()
            .unwrap_or(&self.workspaces)
            .join("tools")
            .join("yt-dlp")
    }

    /// Holds the alpha log, one folder per Archive, beside the Workspaces and never in an
    /// Archive.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn logs(&self) -> PathBuf {
        self.workspaces
            .parent()
            .unwrap_or(&self.workspaces)
            .join("logs")
    }

    /// The file that says that Fermata does not start with Windows.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn autostart_off(&self) -> PathBuf {
        self.workspaces
            .parent()
            .unwrap_or(&self.workspaces)
            .join("autostart-off")
    }

    /// Holds the YouTube account of this install, beside the Workspaces and never in an Archive.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn account(&self) -> PathBuf {
        self.workspaces.join("account")
    }

    /// Holds the connection to a model API, beside the Workspaces and never in an Archive.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn api(&self) -> PathBuf {
        self.workspaces
            .parent()
            .unwrap_or(&self.workspaces)
            .join("api")
    }

    /// The Archive to open at launch. Development opens `FERMATA_ARCHIVE`, creating it when
    /// missing. Release opens the Archive chosen last, and `None` before the first choice.
    pub fn reopen(&self) -> Result<Option<Library>, Refusal> {
        let root = match &self.mode {
            Mode::Development(Some(root)) => {
                let root = Path::new(root);
                return Library::open_at(root, Some(root.as_os_str()), &self.workspaces)
                    .map(Some)
                    .map_err(|detail| Refusal::other(root, detail));
            }
            Mode::Development(None) => {
                return Err(Refusal {
                    folder: None,
                    cause: Cause::Other,
                    detail: format!("{ARCHIVE_VARIABLE} is not set"),
                });
            }
            Mode::Release => self.chosen().map_err(|detail| Refusal {
                folder: None,
                cause: Cause::Other,
                detail,
            })?,
        };
        let Some(Chosen { root, archive }) = root else {
            return Ok(None);
        };
        let Some(cause) = Cause::away(&root, archive) else {
            return self.open(&root, ArchiveIntent::Open).map(Some);
        };
        Library::disconnected(&root, archive, &self.workspaces)
            .map_err(|detail| Refusal::other(&root, detail))?
            .map(Some)
            .ok_or_else(|| {
                let detail = format!("{} is disconnected", root.display());
                Refusal::at(&root, cause, detail)
            })
    }

    /// Makes later launches open the Archive at `root` in place of a disconnected one.
    fn relocate(&self, root: &Path) -> Result<(), String> {
        if !matches!(self.mode, Mode::Release) {
            return Err(format!("development builds open {ARCHIVE_VARIABLE}"));
        }
        let id = Archive::id_at(root).map_err(|error| error.to_string())?;
        let root = std::path::absolute(root).map_err(|error| error.to_string())?;
        self.remember(&root, id)
    }

    /// Opens or creates the Archive at `root` and makes later launches reopen it.
    pub fn choose(&self, root: &Path, intent: ArchiveIntent) -> Result<Library, Refusal> {
        let library = self.open(root, intent)?;
        let archive = lock(&library.archive);
        self.remember(archive.root(), archive.id())
            .map_err(|detail| Refusal::other(root, detail))?;
        drop(archive);
        Ok(library)
    }

    fn open(&self, root: &Path, intent: ArchiveIntent) -> Result<Library, Refusal> {
        if let Mode::Development(permitted) = &self.mode {
            check_root(root, permitted.as_deref())
                .map_err(|detail| Refusal::other(root, detail))?;
        }
        let archive = match intent {
            ArchiveIntent::Create => Archive::create(root),
            ArchiveIntent::Open => open_archive(root, &self.workspaces),
        }
        .map_err(|error| Refusal::of(root, &error))?;
        Library::new(archive, &self.workspaces).map_err(|detail| Refusal::other(root, detail))
    }

    /// Replaces the record whole, so a crash leaves the previous choice or the new one.
    fn remember(&self, root: &Path, archive: ArchiveId) -> Result<(), String> {
        let chosen = Chosen {
            root: root.to_owned(),
            archive,
        };
        let json = serde_json::to_vec(&chosen).map_err(|error| error.to_string())?;
        let path = self.workspaces.join(CHOSEN);
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, json)
            .and_then(|()| fs::rename(&temporary, &path))
            .map_err(|error| error.to_string())
    }

    /// The Archive that later launches reopen. `None` before the first choice.
    fn chosen(&self) -> Result<Option<Chosen>, String> {
        let path = self.workspaces.join(CHOSEN);
        let bytes = match fs::read(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            result => result.map_err(|error| format!("{}: {error}", path.display()))?,
        };
        serde_json::from_slice::<Chosen>(&bytes)
            .map(Some)
            .map_err(|error| format!("{}: {error}", path.display()))
    }
}

/// Why no Archive is open. A refused choice leaves the reason for the chosen Archive in place.
#[derive(Clone, Default)]
struct Failures {
    /// Why the Archive of the last run did not open again.
    reopening: Option<Refusal>,
    /// Why the last choice did not open.
    choosing: Option<Refusal>,
}

/// How long a launch waits for an Archive that another Fermata has open, and how often it tries.
const IN_USE_WAIT: Duration = Duration::from_secs(15);
const IN_USE_RETRY: Duration = Duration::from_millis(250);

/// Opens the Archive at launch or as the person chooses. Lives for the whole run.
pub struct Launcher {
    home: Home,
    failures: Mutex<Failures>,
    /// Held while a choice opens an Archive, so two choices cannot both claim the run.
    choosing: Mutex<()>,
    /// Set once the launch opened the Archive of the last run or found that it cannot. Until
    /// then, that no Archive is open means nothing.
    launched: OnceLock<()>,
    /// Whether quitting began.
    quitting: Mutex<bool>,
    /// Told once quitting began.
    quits: Condvar,
}

impl Launcher {
    pub fn new(home: Home) -> Self {
        Self {
            home,
            failures: Mutex::default(),
            choosing: Mutex::default(),
            launched: OnceLock::new(),
            quitting: Mutex::default(),
            quits: Condvar::new(),
        }
    }

    /// Opens the Archive of the last run, if any, on its own thread, since reading a large one
    /// takes seconds to minutes and the window has to respond meanwhile. Everything that
    /// [`Background::start`] looks up has to be managed before, as does the launcher.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn start(app: &AppHandle) -> io::Result<()> {
        let app = app.clone();
        thread::Builder::new()
            .name("open-archive".to_owned())
            .spawn(move || {
                let launcher = app.state::<Self>();
                let launch = || launcher.launch(|library| manage(&app, library));
                // Nothing would ever answer the window after a panic, so it ends the app.
                if panic::catch_unwind(AssertUnwindSafe(launch)).is_err() {
                    app.exit(101);
                }
            })?;
        Ok(())
    }

    /// Hands `open` the Archive of the last run, if any, and ends the launch.
    fn launch(&self, open: impl FnOnce(Library)) {
        match self.reopen() {
            Ok(Some(library)) => self.unless_quitting(|| open(library)),
            Ok(None) => {}
            Err(refusal) => lock(&self.failures).reopening = Some(refusal),
        }
        let _ = self.launched.set(());
    }

    /// Opens the Archive of the last run, waiting for a run that is still quitting to let go of it.
    fn reopen(&self) -> Result<Option<Library>, Refusal> {
        let deadline = Instant::now() + IN_USE_WAIT;
        loop {
            let opened = self.home.reopen();
            let in_use = matches!(&opened, Err(refusal) if refusal.cause == Cause::InUse);
            if !in_use || Instant::now() >= deadline {
                return opened;
            }
            let quitting = lock(&self.quitting);
            let (quitting, _) = (self.quits)
                .wait_timeout_while(quitting, IN_USE_RETRY, |quitting| !*quitting)
                .expect("mutex poisoned");
            if *quitting {
                return opened;
            }
        }
    }

    /// Runs `open`, and makes [`Self::quit`] wait for its end, unless quitting began.
    fn unless_quitting(&self, open: impl FnOnce()) {
        let quitting = lock(&self.quitting);
        if !*quitting {
            open();
        }
    }

    /// Lets no Archive open for this run from now on. One that is being read is left to the
    /// exit, which the next launch recovers from as from a crash.
    pub fn quit(&self) {
        // The exit still has to stop the background work after a panic while the Archive opened.
        *self.quitting.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.quits.notify_all();
    }

    fn closed(&self) -> ArchiveStatus {
        let chosen = self.home.chosen().ok().flatten();
        let failures = lock(&self.failures).clone();
        ArchiveStatus::Closed {
            chosen: chosen.map(|chosen| chosen.root.display().to_string()),
            problem: failures.reopening,
            refused: failures.choosing,
        }
    }
}

/// Opens `library` for the rest of this run and starts its background work.
fn manage(app: &AppHandle, library: Library) {
    let library = Arc::new(library);
    app.manage::<Opened>(Ok(library.clone()));
    // Not before the person has an Archive, since there is nothing to do in the tray without one.
    if let Err(error) = app.state::<Autostart>().refresh() {
        eprintln!("autostart: {error}");
    }
    Background::start(app, library);
}

#[derive(Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ArchiveStatus {
    /// Nothing is open yet.
    Closed {
        /// The root of the Archive that later launches reopen.
        chosen: Option<String>,
        /// Why the chosen Archive did not open again.
        problem: Option<Refusal>,
        /// Why the folder chosen since then did not open.
        refused: Option<Refusal>,
    },
    Open {
        root: String,
        /// The root is reachable. While it is not, the index stays browsable, and collection
        /// and writes wait.
        connected: bool,
        /// Why the Archive is not at its root, while disconnected.
        away: Option<Cause>,
        conflicts: Vec<IdentityConflict>,
    },
}

/// Records that claim one identity. Records that share a permanent ID stay out of the index
/// until one is removed. Records that share a YouTube source stay indexed under their own IDs.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IdentityConflict {
    kind: ConflictKind,
    id: String,
    /// Relative to the Archive root.
    folders: Vec<String>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ConflictKind {
    Channel,
    Item,
    /// Two channels claim one YouTube channel.
    ChannelSource,
    /// Two items claim one YouTube video.
    ItemSource,
}

fn open_status(library: &Library) -> ArchiveStatus {
    let Connection { connected, away } = connection(library);
    let archive = lock(&library.archive);
    let conflicts = archive
        .catalog()
        .problems
        .iter()
        .filter_map(|problem| {
            let (kind, id) = match &problem.kind {
                ProblemKind::DuplicateChannel(id) => (ConflictKind::Channel, id.to_string()),
                ProblemKind::DuplicateItem(id) => (ConflictKind::Item, id.to_string()),
                ProblemKind::DuplicateChannelSource(source) => {
                    (ConflictKind::ChannelSource, source.id.clone())
                }
                ProblemKind::DuplicateItemSource(source) => {
                    (ConflictKind::ItemSource, source.id.clone())
                }
                _ => return None,
            };
            Some(IdentityConflict {
                kind,
                id,
                folders: problem.folders.clone(),
            })
        })
        .collect();
    ArchiveStatus::Open {
        root: archive.root().display().to_string(),
        connected,
        away,
        conflicts,
    }
}

/// Whether the open Archive's folder was reachable when the background threads last looked.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    connected: bool,
    /// Why the Archive is not at its root, while disconnected. `None` once it is back, until the
    /// background threads look again.
    away: Option<Cause>,
}

fn connection(library: &Library) -> Connection {
    let connected = library.connected();
    let away = if connected {
        None
    } else {
        let (root, id) = {
            let archive = lock(&library.archive);
            (archive.root().to_owned(), archive.id())
        };
        Cause::away(&root, id)
    };
    Connection { connected, away }
}

/// Waits until the launch is over.
fn status(app: &AppHandle, launcher: &Launcher) -> ArchiveStatus {
    launcher.launched.wait();
    match app.try_state::<Opened>().as_deref() {
        Some(Ok(library)) => open_status(library),
        _ => launcher.closed(),
    }
}

/// The open Archive, or why none is open. Answers once the launch is over.
#[tauri::command]
#[specta::specta]
pub async fn archive_status(app: AppHandle) -> Result<ArchiveStatus, String> {
    run_blocking(move || status(&app, &app.state::<Launcher>())).await
}

/// Whether the open Archive is connected, and if not, why.
#[tauri::command]
#[specta::specta]
pub async fn archive_connection(opened: tauri::State<'_, Opened>) -> Result<Connection, String> {
    let library = opened.inner().clone()?;
    run_blocking(move || connection(&library)).await
}

/// Opens the Archive at `folder` in place of the disconnected one, which moved or changed its
/// drive. Fermata restarts to open it.
#[tauri::command]
#[specta::specta]
pub async fn relocate_archive(folder: String, app: AppHandle) -> Result<(), String> {
    let opened = app.try_state::<Opened>().ok_or("no Archive is open")?;
    let library = opened.inner().clone()?;
    run_blocking(move || {
        if library.refresh_connection() {
            return Err("the Archive is connected".to_owned());
        }
        app.state::<Launcher>().home.relocate(Path::new(&folder))?;
        app.request_restart();
        Ok(())
    })
    .await?
}

/// Asks for a folder. `None` when the person closes the dialog.
#[tauri::command]
#[specta::specta]
pub async fn pick_archive_folder(app: AppHandle) -> Result<Option<String>, String> {
    run_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|path| path.into_path().ok())
            .map(|path| path.display().to_string())
    })
    .await
}

/// Opens or creates the Archive at `folder` for the rest of this run and for later launches.
/// A refusal leaves nothing open and comes back as `refused` of a closed status.
#[tauri::command]
#[specta::specta]
pub async fn choose_archive(
    folder: String,
    intent: ArchiveIntent,
    app: AppHandle,
) -> Result<ArchiveStatus, String> {
    attempt(app, move |home, failures| {
        let choice = home.choose(Path::new(&folder), intent);
        choice
            .map_err(|refusal| failures.choosing = Some(refusal))
            .ok()
    })
    .await
}

/// Tries the chosen Archive again, as a launch does. Never opens another Archive found there.
#[tauri::command]
#[specta::specta]
pub async fn reopen_archive(app: AppHandle) -> Result<ArchiveStatus, String> {
    attempt(app, |home, failures| {
        let reopened = home.reopen();
        *failures = Failures {
            reopening: reopened.as_ref().err().cloned(),
            choosing: None,
        };
        reopened.ok().flatten()
    })
    .await
}

/// Opens what `run` returns for the rest of this run, unless an Archive is open.
async fn attempt(
    app: AppHandle,
    run: impl FnOnce(&Home, &mut Failures) -> Option<Library> + Send + 'static,
) -> Result<ArchiveStatus, String> {
    run_blocking(move || {
        let launcher = app.state::<Launcher>();
        launcher.launched.wait();
        let choosing = lock(&launcher.choosing);
        if app.try_state::<Opened>().is_none() {
            let mut failures = lock(&launcher.failures).clone();
            if let Some(library) = run(&launcher.home, &mut failures) {
                launcher.unless_quitting(|| manage(&app, library));
            }
            *lock(&launcher.failures) = failures;
        }
        drop(choosing);
        status(&app, &launcher)
    })
    .await
}
