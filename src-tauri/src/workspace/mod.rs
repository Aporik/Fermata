//! Which Archive this install opens, and where its Workspaces live.

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fermata_core::archive::{self, Archive, ArchiveId, ProblemKind};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::background::Background;
use crate::media::{ARCHIVE_VARIABLE, Library, Opened, check_root, lock};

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
    detail: String,
}

impl Refusal {
    fn at(folder: &Path, detail: String) -> Self {
        Self {
            folder: Some(folder.display().to_string()),
            detail,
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
                    .map_err(|detail| Refusal::at(root, detail));
            }
            Mode::Development(None) => {
                return Err(Refusal {
                    folder: None,
                    detail: format!("{ARCHIVE_VARIABLE} is not set"),
                });
            }
            Mode::Release => self.chosen().map_err(|detail| Refusal {
                folder: None,
                detail,
            })?,
        };
        let Some(Chosen { root, archive }) = root else {
            return Ok(None);
        };
        let refused = |detail| Refusal::at(&root, detail);
        if Archive::id_at(&root).is_ok_and(|id| id == archive) {
            return self
                .open(&root, ArchiveIntent::Open)
                .map(Some)
                .map_err(refused);
        }
        // Missing, unreadable, or holding another Archive.
        Library::disconnected(&root, archive, &self.workspaces)
            .map_err(refused)?
            .map(Some)
            .ok_or_else(|| refused(format!("{} is disconnected", root.display())))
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
    pub fn choose(&self, root: &Path, intent: ArchiveIntent) -> Result<Library, String> {
        let library = self.open(root, intent)?;
        let archive = lock(&library.archive);
        self.remember(archive.root(), archive.id())?;
        drop(archive);
        Ok(library)
    }

    fn open(&self, root: &Path, intent: ArchiveIntent) -> Result<Library, String> {
        if let Mode::Development(permitted) = &self.mode {
            check_root(root, permitted.as_deref())?;
        }
        let archive = match intent {
            ArchiveIntent::Create => Archive::create(root),
            ArchiveIntent::Open => Archive::open(root),
        }
        .map_err(|error| error.to_string())?;
        Library::new(archive, &self.workspaces)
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

/// Chooses the Archive. Lives for the whole run.
pub struct Launcher {
    home: Home,
    /// Why no Archive is open: the launch failed, or the last choice was refused.
    problem: Mutex<Option<Refusal>>,
    /// Held while a choice opens an Archive, so two choices cannot both claim the run.
    choosing: Mutex<()>,
}

impl Launcher {
    /// Opens the Archive of the last run, if any, and manages it as [`Opened`].
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn start(app: &AppHandle, home: Home) -> Self {
        let problem = match home.reopen() {
            Ok(Some(library)) => {
                let library = Arc::new(library);
                app.manage::<Opened>(Ok(library.clone()));
                Background::start(app, library);
                None
            }
            Ok(None) => None,
            Err(refusal) => Some(refusal),
        };
        Self {
            home,
            problem: Mutex::new(problem),
            choosing: Mutex::default(),
        }
    }
}

#[derive(Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ArchiveStatus {
    /// Nothing is open yet. `problem` says why the last attempt failed.
    Closed {
        chosen: Option<String>,
        /// The chosen root is absent, such as on an unplugged drive.
        disconnected: bool,
        problem: Option<Refusal>,
    },
    Open {
        root: String,
        /// The root is reachable. While it is not, the index stays browsable, and collection
        /// and writes wait.
        connected: bool,
        conflicts: Vec<IdentityConflict>,
        staging: Staging,
    },
}

/// What a crash left in the Archive's `staging/`, without the files of running saves and
/// imports. Opening the Archive deletes none of it.
#[derive(Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Staging {
    /// Sorted by name.
    Read {
        leftovers: Vec<Leftover>,
    },
    Unreadable {
        detail: String,
    },
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Leftover {
    /// The file or folder name in `staging/`.
    name: String,
    kind: LeftoverKind,
    // Export a non-null JS number. Keep the actual byte count as u64 for large media.
    #[specta(type = u32)]
    size: u64,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LeftoverKind {
    Media,
    Folder,
    File,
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
    let connected = library.connected();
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
    let staging = match archive.leftovers() {
        Err(_) if !connected => Staging::Read {
            leftovers: Vec::new(),
        },
        Ok(leftovers) => Staging::Read {
            leftovers: leftovers
                .into_iter()
                .map(|leftover| Leftover {
                    name: leftover.name,
                    kind: match leftover.kind {
                        archive::LeftoverKind::Media => LeftoverKind::Media,
                        archive::LeftoverKind::Folder => LeftoverKind::Folder,
                        archive::LeftoverKind::File => LeftoverKind::File,
                    },
                    size: leftover.size,
                })
                .collect(),
        },
        Err(error) => Staging::Unreadable {
            detail: error.to_string(),
        },
    };
    ArchiveStatus::Open {
        root: archive.root().display().to_string(),
        connected,
        conflicts,
        staging,
    }
}

fn clear_staging_of(library: &Library, names: &[String]) -> Result<ArchiveStatus, String> {
    lock(&library.archive)
        .clear_leftovers(names)
        .map_err(|error| error.to_string())?;
    Ok(open_status(library))
}

fn status(app: &AppHandle, launcher: &Launcher) -> ArchiveStatus {
    match app.try_state::<Opened>().as_deref() {
        Some(Ok(library)) => open_status(library),
        _ => {
            let chosen = launcher
                .home
                .chosen()
                .ok()
                .flatten()
                .map(|chosen| chosen.root);
            ArchiveStatus::Closed {
                disconnected: chosen
                    .as_deref()
                    .is_some_and(|root| root.try_exists().is_ok_and(|exists| !exists)),
                chosen: chosen.map(|root| root.display().to_string()),
                problem: lock(&launcher.problem).clone(),
            }
        }
    }
}

/// The open Archive, or why none is open.
#[tauri::command]
#[specta::specta]
pub async fn archive_status(app: AppHandle) -> Result<ArchiveStatus, String> {
    tauri::async_runtime::spawn_blocking(move || status(&app, &app.state::<Launcher>()))
        .await
        .map_err(|error| error.to_string())
}

/// Whether the open Archive's folder was reachable when the background threads last looked.
#[tauri::command]
#[specta::specta]
pub fn archive_connected(opened: tauri::State<'_, Opened>) -> Result<bool, String> {
    Ok(opened.inner().clone()?.connected())
}

/// Opens the Archive at `folder` in place of the disconnected one, which moved or changed its
/// drive. Fermata restarts to open it.
#[tauri::command]
#[specta::specta]
pub async fn relocate_archive(folder: String, app: AppHandle) -> Result<(), String> {
    let opened = app.try_state::<Opened>().ok_or("no Archive is open")?;
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || {
        if library.refresh_connection() {
            return Err("the Archive is connected".to_owned());
        }
        app.state::<Launcher>().home.relocate(Path::new(&folder))?;
        app.request_restart();
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Deletes the leftovers in `staging/` that the person chose from the open status, and returns
/// the status again. Skips files that a running save or import holds.
#[tauri::command]
#[specta::specta]
pub async fn clear_staging(names: Vec<String>, app: AppHandle) -> Result<ArchiveStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let opened = app.try_state::<Opened>().ok_or("no Archive is open")?;
        let library = opened.inner().clone()?;
        clear_staging_of(&library, &names)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Asks for a folder. `None` when the person closes the dialog.
#[tauri::command]
#[specta::specta]
pub async fn pick_archive_folder(app: AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|path| path.into_path().ok())
            .map(|path| path.display().to_string())
    })
    .await
    .map_err(|error| error.to_string())
}

/// Opens or creates the Archive at `folder` for the rest of this run and for later launches.
/// A refusal leaves nothing open and comes back as the `problem` of a closed status.
#[tauri::command]
#[specta::specta]
pub async fn choose_archive(
    folder: String,
    intent: ArchiveIntent,
    app: AppHandle,
) -> Result<ArchiveStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let launcher = app.state::<Launcher>();
        let choosing = lock(&launcher.choosing);
        if app.try_state::<Opened>().is_none() {
            let root = Path::new(&folder);
            let problem = match launcher.home.choose(root, intent) {
                Ok(library) => {
                    let library = Arc::new(library);
                    app.manage::<Opened>(Ok(library.clone()));
                    Background::start(&app, library);
                    None
                }
                Err(detail) => Some(Refusal::at(root, detail)),
            };
            *lock(&launcher.problem) = problem;
        }
        drop(choosing);
        status(&app, &launcher)
    })
    .await
    .map_err(|error| error.to_string())
}
