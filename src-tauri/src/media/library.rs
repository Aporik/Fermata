use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use fermata_core::archive::{
    self, Archive, ArchiveId, ClipId, Connection, ItemId, Leftovers, VersionId,
};
use fermata_core::diagnostics::{App, Event};
use fermata_core::import::{Batch, Cancel, EntryId, ImportError, Importer, MediaTool};
use fermata_core::index::Workspace;
use fermata_core::lock;
use fermata_core::promotion::{Comparator, Gate};
use fermata_core::youtube::chat::live::Store;
use fermata_core::youtube::download::Downloader;

use super::facts::Probed;

/// Development builds open only this Archive, so they never touch a real one by accident.
pub const ARCHIVE_VARIABLE: &str = "FERMATA_ARCHIVE";
/// The Archive this window works on, and the saves and imports running against it.
pub struct Library {
    pub pictures: crate::chat::pictures::Pictures,
    /// The chat of the video that plays online.
    pub online: crate::chat::online::Online,
    pub songs: crate::music::setlists::SongDb,
    /// Held while song lines are brought up to date. Never wait for it while holding the Archive or
    /// Workspace.
    pub deriving: Mutex<()>,
    /// What the last MusicBrainz pass left answered.
    pub answered: Mutex<Option<crate::music::lookup::Answered>>,
    pub summaries: Mutex<crate::language::jobs::Jobs>,
    pub transcription: Mutex<crate::speech::jobs::Jobs>,
    pub detection: crate::music::detection::Detection,
    /// Keeps the analysis lane and a promotion's change of representative off the same item.
    pub analyzing: Gate,
    pub cache_dir: PathBuf,
    pub archive: Mutex<Archive>,
    pub workspace: Mutex<Workspace>,
    pub importer: Result<Importer, ImportError>,
    pub downloader: Arc<Downloader>,
    /// Scratch of this Workspace, never Archive data.
    pub temp: PathBuf,
    /// Holds the vectors of what each channel said. They derive from the Archive and outlast a
    /// launch.
    pub memory_dir: PathBuf,
    /// Held while a channel's memory is brought up to date. Never wait for it while holding the
    /// Archive or Workspace.
    pub remembering: Mutex<()>,
    /// Compares a live item's later versions. `None` without the bundled ffmpeg and ffprobe.
    pub comparator: Option<Comparator>,
    /// What ffprobe read of version files in this run. Read it through [`Self::facts`].
    pub probed: Mutex<HashMap<VersionId, Probed>>,
    /// Held while a version's loudness is measured, so versions are measured one at a time.
    pub measuring: Mutex<()>,
    /// Every save and import batch, so a normal exit can wait for each to remove its own files.
    pub jobs: Jobs,
    /// The clip exports running, one at most for each clip.
    pub exports: Mutex<HashMap<ClipId, Cancel>>,
    batches: Mutex<HashMap<u32, Cancels>>,
    next_batch: AtomicU32,
    /// What the last [`Self::refresh_connection`] found.
    connected: AtomicBool,
    /// How many times the Archive was found disconnected.
    drops: AtomicU64,
}

impl Store for Library {
    fn archive(&self) -> &Mutex<Archive> {
        &self.archive
    }

    fn workspace(&self) -> &Mutex<Workspace> {
        &self.workspace
    }
}

/// Stops a whole batch, or one entry of it.
struct Cancels {
    batch: Cancel,
    entries: HashMap<EntryId, Cancel>,
}

impl Library {
    /// Opens the Archive at `root`, or creates one in a missing or empty folder there.
    pub(crate) fn open_at(
        root: &Path,
        permitted: Option<&OsStr>,
        workspaces: &Path,
    ) -> Result<Self, String> {
        check_root(root, permitted)?;
        let archive = match open_archive(root, workspaces) {
            Err(archive::Error::NotAnArchive(_)) => Archive::create(root),
            Err(archive::Error::Io { path, source })
                if cfg!(debug_assertions)
                    && source.kind() == std::io::ErrorKind::NotFound
                    && path == std::path::absolute(root).map_err(|error| error.to_string())? =>
            {
                fs::create_dir_all(root).map_err(|error| error.to_string())?;
                Archive::create(root)
            }
            result => result,
        }
        .map_err(|error| error.to_string())?;
        Self::new(archive, workspaces)
    }

    /// Indexes `archive` into its own Workspace under `workspaces`, empties that Workspace's
    /// temporary folder, and starts deleting the leftovers in the Archive's `staging/`.
    pub(crate) fn new(mut archive: Archive, workspaces: &Path) -> Result<Self, String> {
        // The Workspace mirrors one Archive, so each Archive gets its own.
        fs::create_dir_all(workspaces).map_err(|error| error.to_string())?;
        let mut workspace = Workspace::open(workspace_file(workspaces, archive.id()))
            .map_err(|error| error.to_string())?;
        archive
            .reindex(&mut workspace)
            .map_err(|error| error.to_string())?;
        save_scan(&mut archive, &mut workspace);
        // Scratch that only this Workspace uses, never Archive data. The Archive's lock keeps
        // other instances out, so nothing in it is in use yet.
        let _ = fs::remove_dir_all(temp_folder(workspaces, archive.id()));
        clear_leftovers(&archive);
        Self::assemble(archive, workspace, workspaces)
    }

    /// Opens the Workspace of the Archive `id` at the disconnected `root`, for browsing until
    /// the root returns. `None` when this install has no Workspace that indexed it.
    pub(crate) fn disconnected(
        root: &Path,
        id: ArchiveId,
        workspaces: &Path,
    ) -> Result<Option<Self>, String> {
        let file = workspace_file(workspaces, id);
        if !file.try_exists().map_err(|error| error.to_string())? {
            return Ok(None);
        }
        let workspace = Workspace::open(file).map_err(|error| error.to_string())?;
        let archive = Archive::disconnected(root, &workspace).map_err(|error| error.to_string())?;
        archive
            .filter(|archive| archive.id() == id)
            .map(|archive| Self::assemble(archive, workspace, workspaces))
            .transpose()
    }

    fn assemble(
        archive: Archive,
        mut workspace: Workspace,
        workspaces: &Path,
    ) -> Result<Self, String> {
        workspace
            .resume_summaries(crate::language::jobs::ACCEPTED)
            .map_err(|error| error.to_string())?;
        let tools = crate::tools::bundled_folder();
        let temp = temp_folder(workspaces, archive.id());
        let chats = chat_folder(workspaces, archive.id());
        let memory_dir = memory_folder(workspaces, archive.id());
        let connected = archive.is_connected();
        Ok(Self {
            connected: AtomicBool::new(connected),
            drops: AtomicU64::new(u64::from(!connected)),
            pictures: crate::chat::pictures::Pictures::default(),
            online: crate::chat::online::Online::default(),
            songs: crate::music::setlists::SongDb::new(
                workspaces.parent().unwrap_or(workspaces).join("music"),
            ),
            deriving: Mutex::default(),
            answered: Mutex::default(),
            summaries: Mutex::default(),
            transcription: Mutex::default(),
            detection: crate::music::detection::Detection::new(
                workspaces
                    .parent()
                    .unwrap_or(workspaces)
                    .join("music/detector"),
            ),
            analyzing: Gate::default(),
            cache_dir: workspaces.join(format!("{}.cache", archive.id())),
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            importer: MediaTool::in_folder(&tools).map(Importer::new),
            downloader: Arc::new(Downloader::in_folder(&tools, &temp, &chats)),
            temp,
            memory_dir,
            remembering: Mutex::default(),
            comparator: Comparator::in_folder(&tools),
            probed: Mutex::default(),
            measuring: Mutex::default(),
            jobs: Jobs::default(),
            exports: Mutex::default(),
            batches: Mutex::default(),
            next_batch: AtomicU32::new(1),
        })
    }

    /// Whether the analysis lane may start a run on `item` now. An item that left the Archive is
    /// left to the run, which ends on its own.
    pub fn may_analyze(&self, item: ItemId, manual: bool) -> bool {
        let archive = lock(&self.archive);
        let Some(entry) = archive.catalog().items.get(&item) else {
            return true;
        };
        let workspace = lock(&self.workspace);
        workspace
            .may_analyze(&entry.record, manual)
            .unwrap_or(false)
    }

    /// Whether the Archive was connected when the background threads last looked. Collection
    /// and writes wait while this is `false`.
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    /// Increases each time the Archive is found disconnected, so a caller can tell whether it
    /// went away for a moment.
    pub fn drops(&self) -> u64 {
        self.drops.load(Ordering::Relaxed)
    }

    /// Looks at the Archive's root again. Releases a root that went away, and takes back,
    /// rescans, reindexes, and clears the leftovers of one that returned. Only the background
    /// threads call this, since a return rescans the whole Archive.
    pub fn refresh_connection(&self) -> bool {
        let mut archive = lock(&self.archive);
        let found = (archive.check_connection(&self.workspace)).unwrap_or_else(|error| {
            eprintln!("archive: {error}");
            Connection::Gone
        });
        if found == Connection::Returned {
            let mut workspace = lock(&self.workspace);
            match archive.reindex(&mut workspace) {
                Ok(()) => save_scan(&mut archive, &mut workspace),
                Err(error) => eprintln!("reindex: {error}"),
            }
            drop(workspace);
            clear_leftovers(&archive);
        }
        if found != Connection::Here {
            // A return also means it was gone, even if no one looked meanwhile.
            if self.connected.load(Ordering::Relaxed) {
                self.drops.fetch_add(1, Ordering::Relaxed);
            }
        }
        let connected = found != Connection::Gone;
        if self.connected.swap(connected, Ordering::Relaxed) != connected {
            crate::diagnostics::emit(Event::App(App::Archive { connected }));
        }
        connected
    }

    pub fn start_batch(&self, batch: &Batch) -> u32 {
        let id = self.next_batch.fetch_add(1, Ordering::Relaxed);
        let cancels = Cancels {
            batch: batch.cancel().clone(),
            entries: batch
                .jobs()
                .map(|(entry, cancel)| (entry, cancel.clone()))
                .collect(),
        };
        lock(&self.batches).insert(id, cancels);
        id
    }

    pub fn end_batch(&self, id: u32) {
        lock(&self.batches).remove(&id);
    }

    #[cfg_attr(test, expect(dead_code, reason = "only the tray calls it"))]
    pub fn importing(&self) -> bool {
        !lock(&self.batches).is_empty()
    }

    pub fn cancel(&self, batch: u32, entry: Option<EntryId>) {
        let batches = lock(&self.batches);
        let Some(cancels) = batches.get(&batch) else {
            return;
        };
        let cancel = match entry {
            None => Some(&cancels.batch),
            Some(entry) => cancels.entries.get(&entry),
        };
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
    }
}

/// A Workspace that cannot keep the scan, as on a full drive, only makes the next one slower.
fn save_scan(archive: &mut Archive, workspace: &mut Workspace) {
    if let Err(error) = archive.save_scan(workspace) {
        eprintln!("scan: {error}");
    }
}

/// Deletes what earlier work left in `staging/`, on its own thread, so nothing waits for a slow
/// drive. `archive` is not shared yet or is locked, so nothing stages a file while this lists the
/// entries, and what is staged later has another name.
fn clear_leftovers(archive: &Archive) {
    match archive.leftovers() {
        Ok(leftovers) if leftovers.is_empty() => {}
        Ok(leftovers) => drop(thread::spawn(move || clear(leftovers))),
        Err(error) => {
            // Every other error names the root's path.
            let failure = match error {
                archive::Error::Io { source, .. } => source.to_string(),
                _ => "the Archive's root went away or changed".to_owned(),
            };
            crate::diagnostics::emit(Event::App(App::Leftovers {
                items: 0,
                bytes: 0,
                kept: 0,
                failure: Some(failure),
            }));
        }
    }
}

fn clear(leftovers: Leftovers) {
    let cleared = leftovers.clear();
    crate::diagnostics::emit(Event::App(App::Leftovers {
        items: cleared.entries,
        bytes: cleared.bytes,
        kept: cleared.failures.len(),
        failure: cleared.failures.first().map(ToString::to_string),
    }));
}

/// Opens the Archive at `root` without reading what its Workspace under `workspaces` holds of
/// unchanged item folders and transcripts. [`Library::new`] opens that Workspace again and reports
/// its errors.
pub(crate) fn open_archive(root: &Path, workspaces: &Path) -> archive::Result<Archive> {
    Archive::open_indexed(root, |id| {
        let file = workspace_file(workspaces, id);
        let there = file.try_exists().unwrap_or(false);
        there.then(|| Workspace::open(file).ok()).flatten()
    })
}

fn workspace_file(workspaces: &Path, id: ArchiveId) -> PathBuf {
    workspaces.join(format!("{id}.sqlite"))
}

fn temp_folder(workspaces: &Path, id: ArchiveId) -> PathBuf {
    workspaces.join(format!("{id}.temp"))
}

fn memory_folder(workspaces: &Path, id: ArchiveId) -> PathBuf {
    workspaces.join(format!("{id}.memory"))
}

/// The chat replays that chat jobs are fetching, which outlast a launch so a fetch continues.
fn chat_folder(workspaces: &Path, id: ArchiveId) -> PathBuf {
    workspaces.join(format!("{id}.chat"))
}

/// Threads that write to the Archive, each with the token that cancels it.
#[derive(Default)]
pub struct Jobs(Mutex<Threads>);

#[derive(Default)]
struct Threads {
    stopped: bool,
    running: Vec<(Cancel, JoinHandle<()>)>,
}

impl Jobs {
    /// Runs `work` on its own thread. Returns `false` without running it once quitting began.
    pub fn spawn(&self, cancel: Cancel, work: impl FnOnce() + Send + 'static) -> bool {
        let mut threads = lock(&self.0);
        if threads.stopped {
            return false;
        }
        threads.running.retain(|(_, thread)| !thread.is_finished());
        threads.running.push((cancel, thread::spawn(work)));
        true
    }

    /// Cancels every job, and refuses new ones from then on.
    pub fn stop(&self) {
        let mut threads = lock(&self.0);
        threads.stopped = true;
        for (cancel, _) in &threads.running {
            cancel.cancel();
        }
    }

    /// Waits until each job has ended and removed its own staged files. Call [`Self::stop`] first.
    pub fn join(&self) {
        let running = mem::take(&mut lock(&self.0).running);
        for (_, thread) in running {
            let _ = thread.join();
        }
    }
}

/// A debug build refuses every root except the one that `FERMATA_ARCHIVE` names.
pub fn check_root(root: &Path, permitted: Option<&OsStr>) -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Ok(());
    }
    let absolute = |path: &Path| std::path::absolute(path).ok();
    match permitted {
        Some(permitted) if absolute(root) == absolute(Path::new(permitted)) => Ok(()),
        _ => Err(format!(
            "development builds open only the Archive in {ARCHIVE_VARIABLE}, not {}",
            root.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::capture;

    #[test]
    fn stopping_waits_until_every_job_has_removed_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = Jobs::default();
        let staged: Vec<_> = (0..3)
            .map(|n| dir.path().join(format!("{n}.mkv")))
            .collect();
        for path in staged.clone() {
            fs::write(&path, b"partial").unwrap();
            let cancel = Cancel::default();
            let token = cancel.clone();
            jobs.spawn(cancel, move || {
                while !token.is_cancelled() {
                    thread::yield_now();
                }
                fs::remove_file(path).unwrap();
            });
        }
        jobs.stop();
        jobs.join();
        assert!(staged.iter().all(|path| !path.exists()));
    }

    #[test]
    fn leftovers_are_logged_without_paths_and_never_stop_an_archive_from_opening() {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive::create(dir.path().join("archive")).unwrap();
        let staging = archive.root().join("staging");
        fs::write(&staging, "not a folder").unwrap();
        let events = capture(|| clear_leftovers(&archive));
        let [Event::App(App::Leftovers { failure, .. })] = &*events else {
            panic!("{events:?}");
        };
        let failure = failure.as_ref().unwrap();
        assert!(!failure.contains("staging"), "{failure}");
        let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
        assert_eq!(fs::read(&staging).unwrap(), b"not a folder");

        fs::remove_file(&staging).unwrap();
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("left.mkv"), "media bytes").unwrap();
        let leftovers = lock(&library.archive).leftovers().unwrap();
        assert_eq!(
            capture(|| clear(leftovers)),
            [Event::App(App::Leftovers {
                items: 1,
                bytes: 11,
                kept: 0,
                failure: None,
            })]
        );
    }

    #[test]
    fn a_workspace_that_cannot_keep_a_scan_never_stops_an_archive_from_opening() {
        let dir = tempfile::tempdir().unwrap();
        let (root, workspaces) = (dir.path().join("archive"), dir.path().join("workspaces"));
        let archive = Archive::create(&root).unwrap();
        let database = workspace_file(&workspaces, archive.id());
        drop(Library::new(archive, &workspaces).unwrap());
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER full BEFORE INSERT ON scanned_folders_scheme
                 BEGIN SELECT RAISE(ABORT, 'full'); END;",
            )
            .unwrap();
        for _ in 0..2 {
            let library = Library::open_at(&root, Some(root.as_os_str()), &workspaces);
            assert!(library.unwrap().connected());
        }
    }

    #[test]
    fn a_fresh_checkout_creates_the_permitted_development_archive() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("dev/archive");
        let library = Library::open_at(
            &root,
            Some(root.as_os_str()),
            &dir.path().join("workspaces"),
        )
        .unwrap();
        assert!(root.join("archive.json").is_file());
        assert!(lock(&library.archive).catalog().items.is_empty());
    }

    #[test]
    fn a_debug_build_refuses_an_archive_other_than_fermata_archive() {
        let dir = tempfile::tempdir().unwrap();
        let permitted = dir.path().join("disposable");
        let other = dir.path().join("real");
        fs::create_dir(&permitted).unwrap();
        fs::create_dir(&other).unwrap();

        for refused in [Some(permitted.as_os_str()), None] {
            assert!(Library::open_at(&other, refused, dir.path()).is_err());
        }
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        let library = Library::open_at(&permitted, Some(permitted.as_os_str()), dir.path());
        assert!(library.is_ok());
    }
}
