use std::fs;
use std::path::Path;
use std::sync::Arc;

use fermata_core::archive::SourceId;
use fermata_core::channels;

use super::*;
use crate::channels::ChannelRuntime;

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
    assert!(open.contains("is not a Fermata Archive"), "{open}");
    let create = home.choose(&folder, ArchiveIntent::Create).err().unwrap();
    assert!(create.contains("already contains files"), "{create}");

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
fn an_absent_chosen_root_is_refused_without_creating_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("unplugged");
    fs::create_dir(&root).unwrap();
    let home = release(dir.path());
    drop(home.choose(&root, ArchiveIntent::Create).unwrap());
    fs::rename(&root, dir.path().join("elsewhere")).unwrap();

    let refusal = home.reopen().err().unwrap();
    assert_eq!(
        refusal.folder,
        Some(std::path::absolute(&root).unwrap().display().to_string())
    );
    assert!(!root.exists());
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
    let runtime = Arc::new(ChannelRuntime::default());
    assert_eq!(runtime.refresh_subscribed(library), Ok(0));
    assert!(runtime.status().active.is_empty());
}
