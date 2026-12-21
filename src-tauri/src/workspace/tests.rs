use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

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

fn leftovers(library: &Library) -> Vec<(String, u64)> {
    let ArchiveStatus::Open { staging, .. } = open_status(library) else {
        panic!("the Archive is open");
    };
    let Staging::Read { leftovers } = staging else {
        panic!("staging is readable");
    };
    leftovers
        .into_iter()
        .map(|leftover| (leftover.name, leftover.size))
        .collect()
}

/// A finished download and yt-dlp's folder of another save, as a crash leaves them.
fn crash(root: &Path) -> Vec<(String, u64)> {
    let staging = root.join("staging");
    let folder = "5d2c9a7e-8b1f-4c3d-9e6a-1f2b3c4d5e6f";
    let media = "0b9f6c1e-3f0c-4f43-9a51-6a2f0d3c8e11.mkv";
    fs::create_dir_all(staging.join(folder)).unwrap();
    fs::write(staging.join(media), "media bytes").unwrap();
    fs::write(staging.join(folder).join("media.f137.mp4.part"), "partial").unwrap();
    vec![(media.to_owned(), 11), (folder.to_owned(), 7)]
}

#[test]
fn reopening_reports_staging_leftovers_and_empties_only_workspace_scratch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    fs::create_dir(&root).unwrap();
    let home = release(dir.path());
    let id = lock(&home.choose(&root, ArchiveIntent::Create).unwrap().archive).id();
    let expected = crash(&root);
    let scratch = dir.path().join(format!("workspaces/{id}.temp"));
    fs::create_dir_all(scratch.join("5d2c9a7e-8b1f-4c3d-9e6a-1f2b3c4d5e6f/_MEIfake")).unwrap();
    let before = tree(&root);

    let library = home.reopen().unwrap().unwrap();
    assert_eq!(leftovers(&library), expected);
    assert!(!scratch.exists());
    drop(library);
    assert_eq!(tree(&root), before);
}

#[test]
fn clearing_staging_keeps_what_a_running_save_holds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    fs::create_dir(&root).unwrap();
    let library = home(dir.path(), "workspaces", &root)
        .choose(&root, ArchiveIntent::Create)
        .unwrap();
    let crashed = crash(&root);
    let running = lock(&library.archive)
        .stage_media(MediaKind::Video, Origin::Download)
        .unwrap();
    fs::write(running.path(), "downloaded").unwrap();
    assert_eq!(leftovers(&library), crashed);

    let file_name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
    let mut names: Vec<_> = crashed.into_iter().map(|(name, _)| name).collect();
    names.push(file_name(running.path()));
    let status = clear_staging_of(&library, &names).unwrap();
    let ArchiveStatus::Open {
        staging: Staging::Read { leftovers: after },
        ..
    } = status
    else {
        panic!("the Archive is open and staging is readable");
    };
    assert!(after.is_empty());
    assert_eq!(fs::read(running.path()).unwrap(), b"downloaded");

    let path = running.path().to_owned();
    drop(running);
    assert_eq!(leftovers(&library), [(file_name(&path), 10)]);
}
