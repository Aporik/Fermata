//! Saves with a blocked index, recovers it, and restores a moved item and the person's work from
//! a backup.

use std::fs;
use std::path::{Path, PathBuf};

use fermata_core::MediaKind;
use fermata_core::archive::{
    Archive, Channel, ChannelId, Clip, Collection, Item, ItemId, Origin, Saved, SourceId,
};
use fermata_core::index::Workspace;
use jiff::Timestamp;
use rusqlite::Connection;

const PAYLOAD: &[u8] = b"media payload";

fn indexed(result: fermata_core::archive::Result<Saved>) {
    assert!(matches!(result, Ok(Saved::Indexed)), "{result:?}");
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Every file in a folder with its contents.
fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().to_owned();
                files.push((name, fs::read(&path).unwrap()));
            }
        }
    }
    files.sort();
    files
}

fn folder(archive: &Archive, item: ItemId) -> PathBuf {
    archive.root().join(&archive.catalog().items[&item].folder)
}

fn owner(workspace: &Workspace, item: ItemId) -> ChannelId {
    workspace.items().unwrap()[&item].owner
}

#[test]
fn an_archive_recovers_its_index_and_moves_between_workspaces() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    let database = dir.path().join("workspace.db");
    let mut workspace = Workspace::open(&database).unwrap();
    workspace.set_setting("download-limit", "3").unwrap();
    let mut archive = Archive::create(&root).unwrap();
    let first = Channel::new("First", vec![SourceId::youtube("UC-first")]);
    let second = Channel::new("Second", vec![]);
    indexed(archive.create_channel(&first, &mut workspace));
    indexed(archive.create_channel(&second, &mut workspace));

    // Save while another connection blocks SQLite writes.
    let blocker = Connection::open(&database).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let media = archive
        .stage_media(MediaKind::Video, Origin::Download)
        .unwrap();
    fs::write(media.path(), PAYLOAD).unwrap();
    let item = Item::new("Saved", Some(SourceId::youtube("video")));
    let saved = archive.create_item(first.id(), &item, Some(&media), &[], &mut workspace);
    assert!(matches!(saved, Ok(Saved::IndexStale(_))), "{saved:?}");
    assert!(workspace.items().unwrap().is_empty());
    blocker.execute_batch("ROLLBACK").unwrap();
    drop((archive, blocker, workspace));

    // Reindex twice after a restart.
    let mut workspace = Workspace::open(&database).unwrap();
    let mut archive = Archive::open(&root).unwrap();
    for _ in 0..2 {
        archive.rescan().unwrap();
        archive.reindex(&mut workspace).unwrap();
        assert_eq!(workspace.items().unwrap().len(), 1);
        assert_eq!(owner(&workspace, item.id()), first.id());
    }
    indexed(
        archive.update_item(item.id(), None, &[], &mut workspace, |item| {
            item.title = "Renamed".into();
        }),
    );

    indexed(
        archive.edit_user_work(item.id(), jiff::Timestamp::now(), &mut workspace, |work| {
            work.notes = "1:02 starts".into();
            work.set_tag("live", true);
            work.add_clip(Clip::new(
                "Start",
                media.version().id,
                62.0,
                90.0,
                Timestamp::now(),
            ));
        }),
    );
    let collection = Collection::new("Mix", vec![item.id()], jiff::Timestamp::now());
    indexed(archive.create_collection(&collection, &mut workspace));

    // Rename the item folder and the folder of its channel.
    let before = folder(&archive, item.id());
    fs::rename(&before, before.with_file_name("my favorite")).unwrap();
    let channel_dir = root.join(&archive.catalog().channels[&first.id()].folder);
    fs::rename(&channel_dir, root.join("channels/renamed")).unwrap();
    archive.rescan().unwrap();
    archive.reindex(&mut workspace).unwrap();
    assert_eq!(archive.catalog().problems, []);
    assert_eq!(
        workspace.items().unwrap()[&item.id()].folder,
        "channels/renamed/videos/my favorite"
    );
    assert_eq!(owner(&workspace, item.id()), first.id());

    // Move the item, then restore a backup taken from the open Archive.
    let original = folder(&archive, item.id());
    let item_files = contents(&original);
    let record = workspace.items().unwrap()[&item.id()].record.clone();
    let second_dir = root.join(&archive.catalog().channels[&second.id()].folder);
    let moved_items = second_dir.join("My picks");
    fs::create_dir(&moved_items).unwrap();
    fs::rename(&original, moved_items.join("my favorite")).unwrap();
    let backup = dir.path().join("restored elsewhere");
    copy_tree(&root, &backup);
    let backup_files = contents(&backup);

    let mut fresh = Workspace::open(dir.path().join("fresh.db")).unwrap();
    let mut restored = Archive::open(&backup).unwrap();
    restored.reindex(&mut fresh).unwrap();
    assert_eq!(restored.id(), archive.id());
    assert_eq!(restored.catalog().problems, []);
    let rows = fresh.items().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[&item.id()].owner, second.id());
    assert_eq!(rows[&item.id()].record, record);
    assert_eq!(rows[&item.id()].missing, []);
    assert_eq!(contents(&folder(&restored, item.id())), item_files);
    assert_eq!(
        fs::read(folder(&restored, item.id()).join(media.version().file_name())).unwrap(),
        PAYLOAD
    );
    assert_eq!(fresh.user_work().unwrap(), archive.catalog().user_work);
    assert_eq!(fresh.collections().unwrap()[&collection.id()], collection);
    assert_eq!(fresh.setting("download-limit").unwrap(), None);
    drop(restored);
    assert_eq!(contents(&backup), backup_files);

    assert_eq!(
        workspace.setting("download-limit").unwrap().as_deref(),
        Some("3")
    );
    assert!(
        contents(&root)
            .iter()
            .all(|(path, bytes)| !bytes.starts_with(b"SQLite format 3")
                && path.extension().is_none_or(|extension| extension != "db"))
    );
}
