use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use fermata_core::MediaKind;
use fermata_core::archive::{Origin, SourceId};
use fermata_core::channels;

use super::*;

fn home(dir: &Path, workspaces: &str, permitted: &Path) -> Home {
    Home {
        workspaces: dir.join(workspaces),
        mode: Mode::Development(Some(permitted.as_os_str().to_owned())),
    }
}

fn release(dir: &Path) -> Home {
    Home {
        workspaces: dir.join("workspaces"),
        mode: Mode::Release,
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn a_folder_that_is_not_an_archive_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("photos");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("cat.jpg"), b"meow").unwrap();
    let home = home(dir.path(), "workspaces", &folder);

    let open = home.choose(&folder, ArchiveIntent::Open).err().unwrap();
    assert!(open.detail.contains("is not a Fermata Archive"), "{open:?}");
    let create = home.choose(&folder, ArchiveIntent::Create).err().unwrap();
    assert!(
        create.detail.contains("already contains files"),
        "{create:?}"
    );

    let names: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["cat.jpg"]);
    assert_eq!(home.chosen(), Ok(None));
}

#[test]
fn a_debug_build_refuses_a_choice_other_than_fermata_archive() {
    let dir = tempfile::tempdir().unwrap();
    let permitted = dir.path().join("disposable");
    let real = dir.path().join("real");
    fs::create_dir(&real).unwrap();
    let home = home(dir.path(), "workspaces", &permitted);

    assert!(home.choose(&real, ArchiveIntent::Create).is_err());
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
}

#[test]
fn a_release_build_reopens_the_archive_it_created() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    fs::create_dir(&root).unwrap();
    let home = release(dir.path());
    assert!(home.reopen().unwrap().is_none());

    let created = home.choose(&root, ArchiveIntent::Create).unwrap();
    let id = lock(&created.archive).id();
    drop(created);

    let reopened = home.reopen().unwrap().unwrap();
    assert_eq!(lock(&reopened.archive).id(), id);
}

#[test]
fn an_absent_chosen_root_opens_its_index_without_creating_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("unplugged");
    fs::create_dir(&root).unwrap();
    let home = release(dir.path());
    let library = home.choose(&root, ArchiveIntent::Create).unwrap();
    let channel = channels::register_local_channel(
        &mut lock(&library.archive),
        &mut lock(&library.workspace),
        "Kept",
    )
    .unwrap();
    drop(library);
    let elsewhere = dir.path().join("elsewhere");
    fs::rename(&root, &elsewhere).unwrap();

    let library = home.reopen().unwrap().unwrap();
    assert!(!root.exists());
    assert!(!library.connected());
    assert!(matches!(
        open_status(&library),
        ArchiveStatus::Open {
            connected: false,
            away: Some(Cause::NoFolder),
            ..
        }
    ));
    assert!(
        lock(&library.archive)
            .catalog()
            .channels
            .contains_key(&channel)
    );
    let refused = channels::register_local_channel(
        &mut lock(&library.archive),
        &mut lock(&library.workspace),
        "Lost",
    );
    assert!(refused.is_err());

    fs::rename(&elsewhere, &root).unwrap();
    assert!(library.refresh_connection());
    channels::register_local_channel(
        &mut lock(&library.archive),
        &mut lock(&library.workspace),
        "Saved",
    )
    .unwrap();
    drop(library);

    // Without the Workspace there is nothing to browse.
    fs::rename(&root, &elsewhere).unwrap();
    for entry in fs::read_dir(&home.workspaces).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|extension| extension == "sqlite")
        {
            fs::remove_file(path).unwrap();
        }
    }
    let refusal = home.reopen().err().unwrap();
    assert_eq!(
        refusal.folder,
        Some(std::path::absolute(&root).unwrap().display().to_string())
    );
    assert_eq!(refusal.cause, Cause::NoFolder);
    assert!(!root.exists());
}

#[test]
fn a_refusal_names_its_cause() {
    let dir = tempfile::tempdir().unwrap();
    let home = release(dir.path());
    let refused = |root: &Path, intent| home.choose(root, intent).err().unwrap().cause;
    let folder = |name: &str| {
        let folder = dir.path().join(name);
        fs::create_dir(&folder).unwrap();
        folder
    };

    let missing = dir.path().join("missing");
    assert_eq!(refused(&missing, ArchiveIntent::Open), Cause::NoFolder);
    let drive = ('A'..='Z')
        .map(|letter| PathBuf::from(format!(r"{letter}:\")))
        .find(|drive| drive.try_exists().is_ok_and(|exists| !exists))
        .unwrap();
    assert_eq!(
        refused(&drive.join("archive"), ArchiveIntent::Open),
        Cause::NoDrive
    );

    let other = folder("other");
    fs::write(other.join("notes.txt"), "mine").unwrap();
    assert_eq!(refused(&other, ArchiveIntent::Open), Cause::NotAnArchive);
    assert_eq!(refused(&other, ArchiveIntent::Create), Cause::NotEmpty);

    let marker = other.join("archive.json");
    fs::write(&marker, "{").unwrap();
    assert_eq!(refused(&other, ArchiveIntent::Open), Cause::Damaged);
    fs::write(&marker, r#"{"format": 99}"#).unwrap();
    assert_eq!(refused(&other, ArchiveIntent::Open), Cause::Newer);

    let first = folder("first");
    let library = home.choose(&first, ArchiveIntent::Create).unwrap();
    let id = lock(&library.archive).id();
    assert_eq!(refused(&first, ArchiveIntent::Open), Cause::InUse);
    assert_eq!(Cause::away(&first, id), None);
    let second = folder("second");
    drop(home.choose(&second, ArchiveIntent::Create).unwrap());
    assert_eq!(Cause::away(&second, id), Some(Cause::AnotherArchive));
    drop(library);

    // Reopening never takes another Archive found at the chosen root for the chosen one.
    fs::rename(&second, dir.path().join("away")).unwrap();
    fs::rename(&first, &second).unwrap();
    for entry in fs::read_dir(&home.workspaces).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|extension| extension == "sqlite")
        {
            fs::remove_file(path).unwrap();
        }
    }
    let refusal = home.reopen().err().unwrap();
    assert_eq!(refusal.cause, Cause::AnotherArchive);
}

#[test]
fn a_development_build_without_fermata_archive_opens_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home {
        workspaces: dir.path().join("workspaces"),
        mode: Mode::Development(None),
    };
    assert!(home.reopen().is_err());
}

/// A launcher whose last run had the empty Archive at `root` open.
fn launcher(dir: &Path, root: &Path) -> Launcher {
    fs::create_dir(root).unwrap();
    let home = release(dir);
    drop(home.choose(root, ArchiveIntent::Create).unwrap());
    Launcher::new(home)
}

#[test]
fn a_launch_is_over_once_its_archive_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    let launcher = launcher(dir.path(), &root);

    let mut opened = None;
    launcher.launch(|library| {
        assert!(launcher.launched.get().is_none());
        opened = Some(lock(&library.archive).root().to_owned());
    });
    assert_eq!(opened, Some(root));
    assert!(launcher.launched.get().is_some());
}

#[test]
fn a_launch_that_opens_nothing_is_over_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    let launcher = launcher(dir.path(), &root);
    fs::remove_file(root.join("archive.json")).unwrap();
    for entry in fs::read_dir(&launcher.home.workspaces).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "sqlite") {
            fs::remove_file(path).unwrap();
        }
    }

    launcher.launch(|_| panic!("nothing opens"));
    assert!(launcher.launched.get().is_some());
    let ArchiveStatus::Closed {
        chosen,
        problem,
        refused,
    } = launcher.closed()
    else {
        panic!("no Archive is open");
    };
    assert_eq!(chosen, Some(root.display().to_string()));
    assert_eq!(problem.unwrap().cause, Cause::NotAnArchive);
    assert!(refused.is_none());
}

#[test]
fn an_archive_read_when_quitting_began_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let launcher = launcher(dir.path(), &dir.path().join("archive"));

    launcher.quit();
    launcher.launch(|_| panic!("nothing opens"));
    assert!(launcher.launched.get().is_some());
}

/// Launches while something else holds the Archive, runs `then` once the launch waits for it, and
/// returns the root that opened. What `then` returns stays held until the launch ends.
fn launch_while_in_use(
    then: impl FnOnce(&Launcher, Library) -> Option<Library>,
) -> Option<PathBuf> {
    let dir = tempfile::tempdir().unwrap();
    let launcher = launcher(dir.path(), &dir.path().join("archive"));
    let held = launcher.home.reopen().unwrap().unwrap();
    thread::scope(|scope| {
        let (over, ended) = mpsc::channel();
        let launcher = &launcher;
        scope.spawn(move || {
            let mut opened = None;
            launcher.launch(|library| opened = Some(lock(&library.archive).root().to_owned()));
            over.send(opened).unwrap();
        });
        let early = ended.recv_timeout(Duration::from_millis(400));
        assert_eq!(early, Err(mpsc::RecvTimeoutError::Timeout));
        let kept = then(launcher, held);
        let opened = ended
            .recv_timeout(Duration::from_secs(5))
            .expect("the launch ends soon after");
        drop(kept);
        opened
    })
}

#[test]
fn a_launch_opens_the_archive_once_the_run_before_it_has_let_go() {
    assert!(launch_while_in_use(|_, _held| None).is_some());
}

#[test]
fn quitting_ends_a_launch_that_waits_for_the_run_before_it() {
    let opened = launch_while_in_use(|launcher, held| {
        launcher.quit();
        Some(held)
    });
    assert_eq!(opened, None);
}

#[test]
fn quitting_works_after_a_panic_while_an_archive_opened() {
    let dir = tempfile::tempdir().unwrap();
    let launcher = launcher(dir.path(), &dir.path().join("archive"));

    let launch = || launcher.launch(|_| panic!("the Archive does not open"));
    assert!(panic::catch_unwind(AssertUnwindSafe(launch)).is_err());
    launcher.quit();
}

#[test]
fn records_that_claim_one_identity_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    fs::create_dir(&root).unwrap();
    let home = home(dir.path(), "workspaces", &root);
    let library = home.choose(&root, ArchiveIntent::Create).unwrap();
    let id = channels::register_local_channel(
        &mut lock(&library.archive),
        &mut lock(&library.workspace),
        "Retired",
    )
    .unwrap();
    let folder = lock(&library.archive).catalog().channels[&id]
        .folder
        .clone();
    drop(library);
    copy_dir(&root.join(&folder), &root.join("channels/Retired copy"));

    let library = home.choose(&root, ArchiveIntent::Open).unwrap();
    let ArchiveStatus::Open { conflicts, .. } = open_status(&library) else {
        panic!("the Archive is open");
    };
    let [conflict] = conflicts.as_slice() else {
        panic!("one conflict, not {}", conflicts.len());
    };
    assert!(matches!(conflict.kind, ConflictKind::Channel));
    assert_eq!(conflict.id, id.to_string());
    assert_eq!(conflict.folders.len(), 2);
    assert!(lock(&library.archive).catalog().channels.is_empty());
}

#[test]
fn a_restored_backup_starts_no_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    fs::create_dir(&root).unwrap();
    let original = home(dir.path(), "original", &root);
    let library = original.choose(&root, ArchiveIntent::Create).unwrap();
    let id = channels::register_youtube_channel(
        &mut lock(&library.archive),
        &mut lock(&library.workspace),
        SourceId::youtube("UC0123456789abcdefghij_-"),
        "Example",
        channels::now(),
    )
    .unwrap();
    assert!(lock(&library.workspace).is_subscribed(id).unwrap());
    drop(library);

    let backup = dir.path().join("restored");
    copy_dir(&root, &backup);
    let restored = home(dir.path(), "fresh", &backup);
    let library = Arc::new(restored.choose(&backup, ArchiveIntent::Open).unwrap());

    assert!(lock(&library.archive).catalog().channels.contains_key(&id));
    assert!(
        lock(&library.workspace)
            .subscribed_channels()
            .unwrap()
            .is_empty()
    );
    // A fresh Workspace starts with automation off.
    assert_eq!(
        lock(&library.workspace).setting("automation").unwrap(),
        None
    );
}

/// The bytes and modification time of a file, or `None` for a folder.
type Contents = Option<(Vec<u8>, SystemTime)>;

/// Every folder and file under `root`.
fn tree(root: &Path) -> Vec<(PathBuf, Contents)> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if path.is_dir() {
                found.push((relative, None));
                pending.push(path);
            } else {
                let modified = fs::metadata(&path).unwrap().modified().unwrap();
                found.push((relative, Some((fs::read(&path).unwrap(), modified))));
            }
        }
    }
    found.sort();
    found
}

const CRASHED_FOLDER: &str = "5d2c9a7e-8b1f-4c3d-9e6a-1f2b3c4d5e6f";
const CRASHED_MEDIA: &str = "0b9f6c1e-3f0c-4f43-9a51-6a2f0d3c8e11.mkv";

/// A finished download and yt-dlp's folder of another save, as a crash leaves them.
fn crash(root: &Path) {
    let staging = root.join("staging");
    let folder = staging.join(CRASHED_FOLDER);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("media.f137.mp4.part"), "partial").unwrap();
    fs::write(staging.join(CRASHED_MEDIA), "media bytes").unwrap();
}

/// Waits until the thread that clears `staging/` has deleted what [`crash`] left.
fn wait_for_clear(root: &Path) {
    let staging = root.join("staging");
    let start = Instant::now();
    while [CRASHED_FOLDER, CRASHED_MEDIA]
        .iter()
        .any(|name| staging.join(name).exists())
    {
        assert!(start.elapsed() < Duration::from_secs(10), "leftovers stay");
        thread::yield_now();
    }
}

#[test]
fn reopening_empties_staging_and_workspace_scratch_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    fs::create_dir(&root).unwrap();
    let home = release(dir.path());
    let id = lock(&home.choose(&root, ArchiveIntent::Create).unwrap().archive).id();
    fs::create_dir(root.join("staging")).unwrap();
    let before = tree(&root);
    crash(&root);
    let scratch = dir.path().join(format!("workspaces/{id}.temp"));
    fs::create_dir_all(scratch.join("5d2c9a7e-8b1f-4c3d-9e6a-1f2b3c4d5e6f/_MEIfake")).unwrap();

    let library = home.reopen().unwrap().unwrap();
    wait_for_clear(&root);
    assert!(!scratch.exists());
    drop(library);
    assert_eq!(tree(&root), before);
}

#[test]
fn a_returned_archive_drops_leftovers_and_keeps_what_a_running_save_holds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    fs::create_dir(&root).unwrap();
    let library = home(dir.path(), "workspaces", &root)
        .choose(&root, ArchiveIntent::Create)
        .unwrap();
    let running = lock(&library.archive)
        .stage_media(MediaKind::Video, Origin::Download)
        .unwrap();
    fs::write(running.path(), "downloaded").unwrap();
    crash(&root);

    // The marker goes away, as with an unplugged drive.
    let (marker, away) = (root.join("archive.json"), root.join("away.json"));
    fs::rename(&marker, &away).unwrap();
    assert!(!library.refresh_connection());
    fs::rename(&away, &marker).unwrap();
    assert!(library.refresh_connection());
    wait_for_clear(&root);
    assert_eq!(fs::read(running.path()).unwrap(), b"downloaded");
}
