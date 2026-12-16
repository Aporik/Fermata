//! Which Archive this install opens, and where its Workspaces live.

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fermata_core::archive::{Archive, ProblemKind};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::media::{ARCHIVE_VARIABLE, Library, Opened, check_root, lock};

/// Replaces the app's local data folder as the home of Workspaces, such as in development.
const WORKSPACE_VARIABLE: &str = "FERMATA_WORKSPACE";
/// Names the Archive that later launches reopen. Lives beside the Workspaces.
const CHOSEN: &str = "chosen-archive.json";

#[derive(Serialize, Deserialize)]
struct Chosen {
    root: PathBuf,
}

/// The Workspaces of this install and the Archive it opens at launch.
pub struct Home {
    /// Holds one Workspace per Archive ID and the chosen Archive.
    workspaces: PathBuf,
    /// The only root that a debug build opens.
    permitted: Option<OsString>,
}

#[derive(Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ArchiveIntent {
    /// Make a new Archive in an empty folder.
    Create,
    /// Open a folder that holds `archive.json`.
    Open,
}

impl Home {
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn new(app_data: &Path) -> Self {
        Self {
            workspaces: std::env::var_os(WORKSPACE_VARIABLE)
                .map_or_else(|| app_data.join("workspaces"), PathBuf::from),
            permitted: cfg!(debug_assertions)
                .then(|| std::env::var_os(ARCHIVE_VARIABLE))
                .flatten(),
        }
    }

    /// The Archive to open at launch. A debug build opens `FERMATA_ARCHIVE`, creating it when
    /// missing. A release build opens the Archive chosen last, and `None` before the first choice.
    pub fn reopen(&self) -> Result<Option<Library>, String> {
        if let Some(root) = self.permitted.as_deref() {
            return Library::open_at(Path::new(root), Some(root), &self.workspaces).map(Some);
        }
        self.chosen()
            .map(|root| self.choose(&root, ArchiveIntent::Open))
            .transpose()
    }

    /// Opens or creates the Archive at `root` and makes later launches reopen it.
    pub fn choose(&self, root: &Path, intent: ArchiveIntent) -> Result<Library, String> {
        check_root(root, self.permitted.as_deref())?;
        let archive = match intent {
            ArchiveIntent::Create => Archive::create(root),
            ArchiveIntent::Open => Archive::open(root),
        }
        .map_err(|error| error.to_string())?;
        let chosen = Chosen {
            root: archive.root().to_owned(),
        };
        let library = Library::new(archive, &self.workspaces)?;
        let json = serde_json::to_vec(&chosen).map_err(|error| error.to_string())?;
        fs::write(self.workspaces.join(CHOSEN), json).map_err(|error| error.to_string())?;
        Ok(library)
    }

    /// The root that later launches reopen, if one was chosen and its record is readable.
    fn chosen(&self) -> Option<PathBuf> {
        let bytes = fs::read(self.workspaces.join(CHOSEN)).ok()?;
        serde_json::from_slice::<Chosen>(&bytes)
            .ok()
            .map(|chosen| chosen.root)
    }
}

/// Chooses the Archive. Lives for the whole run.
pub struct Launcher {
    home: Home,
    /// Why no Archive is open: the launch failed, or the last choice was refused.
    problem: Mutex<Option<String>>,
    /// Held while a choice opens an Archive, so two choices cannot both claim the run.
    choosing: Mutex<()>,
}

impl Launcher {
    /// Opens the Archive of the last run, if any, and manages it as [`Opened`].
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub fn start(app: &AppHandle, home: Home) -> Self {
        let problem = match home.reopen() {
            Ok(Some(library)) => {
                app.manage::<Opened>(Ok(Arc::new(library)));
                None
            }
            Ok(None) => None,
            Err(error) => Some(error),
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
        problem: Option<String>,
    },
    Open {
        root: String,
        conflicts: Vec<IdentityConflict>,
    },
}

/// Records that claim one identity. Their folders stay out of the index until one is removed.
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
        conflicts,
    }
}

fn status(app: &AppHandle, launcher: &Launcher) -> ArchiveStatus {
    match app.try_state::<Opened>().as_deref() {
        Some(Ok(library)) => open_status(library),
        _ => {
            let chosen = launcher.home.chosen();
            ArchiveStatus::Closed {
                disconnected: chosen
                    .as_deref()
                    .is_some_and(|root| !root.try_exists().unwrap_or(false)),
                chosen: chosen.map(|root| root.display().to_string()),
                problem: lock(&launcher.problem).clone(),
            }
        }
    }
}

/// The open Archive, or why none is open.
#[tauri::command]
#[specta::specta]
pub fn archive_status(app: AppHandle, launcher: State<'_, Launcher>) -> ArchiveStatus {
    status(&app, &launcher)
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
            let problem = match launcher.home.choose(Path::new(&folder), intent) {
                Ok(library) => {
                    app.manage::<Opened>(Ok(Arc::new(library)));
                    None
                }
                Err(error) => Some(error),
            };
            *lock(&launcher.problem) = problem;
        }
        drop(choosing);
        status(&app, &launcher)
    })
    .await
    .map_err(|error| error.to_string())
}
