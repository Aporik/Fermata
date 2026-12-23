use std::fs;

use fermata_core::MediaKind;
use fermata_core::archive::{Channel, Item, Origin};

use super::*;

/// A Library over a disposable Archive with one saved item. The folder comes first, so a
/// destructuring `let` drops it last, after the Library closes its files.
fn library() -> (tempfile::TempDir, Library, ItemId, VersionId) {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let library = {
        let mut workspace =
            fermata_core::index::Workspace::open(dir.path().join("index.db")).unwrap();
        let channel = Channel::new("Creator", vec![]);
        let _: archive::Saved = archive.create_channel(&channel, &mut workspace).unwrap();
        let media = archive
            .stage_media(MediaKind::Video, Origin::Download)
            .unwrap();
        fs::write(media.path(), b"payload").unwrap();
        let item = Item::new("Video", None);
        let _: archive::Saved = archive
            .create_item(channel.id(), &item, Some(&media), &[], &mut workspace)
            .unwrap();
        drop(workspace);
        let ids = (item.id(), media.version().id);
        (
            Library::new(archive, &dir.path().join("workspaces")).unwrap(),
            ids,
        )
    };
    let (library, (item, version)) = library;
    (dir, library, item, version)
}

fn work_of(library: &Library, item: ItemId) -> UserWorkDto {
    user_work_of(&lock(&library.archive), &lock(&library.workspace), item).unwrap()
}

#[test]
fn edits_return_the_saved_user_work() {
    let (_dir, library, item, version) = library();
    assert_eq!(
        work_of(&library, item),
        UserWorkDto {
            offered: vec!["mv".into(), "cover".into()],
            ..UserWorkDto::default()
        }
    );
    edit_user_work(&library, item, |work| work.notes = "12:34 chorus".into()).unwrap();
    edit_user_work(&library, item, |work| {
        work.set_tag(" live ", true);
        work.set_tag("LIVE", true);
    })
    .unwrap();
    let input = |id, name: &str| ClipInput {
        id,
        name: name.into(),
        version,
        start: 1.0,
        end: 2.0,
    };
    let before = Timestamp::now();
    let saved = save_clip(&library, item, input(None, "Intro")).unwrap();
    let clip = saved.clips[0].id();
    let made = saved.clips[0].created().unwrap();
    assert!((before..=Timestamp::now()).contains(&made));
    let saved = save_clip(&library, item, input(Some(clip), "Opening")).unwrap();
    assert_eq!(saved.notes, "12:34 chorus");
    assert_eq!(saved.tags, ["live"]);
    assert_eq!(saved.clips.len(), 1);
    assert_eq!(saved.clips[0].name, "Opening");
    assert_eq!(saved.clips[0].created(), Some(made));
    let gone: ClipId = "00000000-0000-4000-8000-000000000000".parse().unwrap();
    assert!(save_clip(&library, item, input(Some(gone), "Lost")).is_err());
    assert_eq!(work_of(&library, item), saved);
}

#[test]
fn deleting_a_note_keeps_the_items_clips_and_tags_and_the_replaced_record() {
    let (_dir, library, item, version) = library();
    let hour_ago = Timestamp::now() - jiff::SignedDuration::from_hours(1);
    let clip = Clip::new("Intro", version, 1.0, 2.0, hour_ago);
    let _: archive::Saved = lock(&library.archive)
        .edit_user_work(item, hour_ago, &mut lock(&library.workspace), |work| {
            work.notes = "12:34 chorus".into();
            work.set_tag("live", true);
            work.add_clip(clip.clone());
        })
        .unwrap();
    let saved = edit_user_work(&library, item, |work| work.notes = String::new()).unwrap();
    assert_eq!(saved.notes, "");
    assert_eq!(saved.tags, ["live"]);
    assert_eq!(saved.clips, [clip]);
    let archive = lock(&library.archive);
    let folder = archive.root().join(&archive.catalog().items[&item].folder);
    let kept = fs::read_to_string(folder.join("history/user/000001.json")).unwrap();
    assert!(kept.contains("12:34 chorus"));
}

#[test]
fn tags_come_with_the_built_in_ones_the_title_suggests() {
    let (_dir, library, item, _) = library();
    let _: archive::Saved = lock(&library.archive)
        .update_item(item, None, &[], &mut lock(&library.workspace), |item| {
            item.title = "【MV】Night".into();
        })
        .unwrap();
    assert_eq!(work_of(&library, item).tags, ["mv"]);
    let set = |tag, on| {
        edit_user_work(&library, item, |work| work.set_tag(tag, on))
            .unwrap()
            .tags
    };
    assert_eq!(set("night", true), ["mv", "night"]);
    assert_eq!(set("Cover", true), ["cover", "night"]);
    assert_eq!(set("cover", false), ["night"]);
    // The setlist holds this one.
    assert_eq!(set(" ｓｉｎｇｉｎｇ\t", true), ["night"]);
}

#[test]
fn collections_list_by_name_and_follow_edits() {
    let (_dir, library, item, _) = library();
    let second = create_collection_in(&library, "beta".into(), vec![]).unwrap();
    let first = create_collection_in(&library, "Alpha".into(), vec![item]).unwrap();
    assert_eq!(
        collections_of(&lock(&library.archive)),
        [first.clone(), second.clone()]
    );
    assert!(create_collection_in(&library, "Twice".into(), vec![item, item]).is_err());
    let renamed = update_collection_in(
        &library,
        CollectionDto {
            name: "Gamma".into(),
            items: vec![item],
            added: first.added.clone(),
            ..second
        },
    )
    .unwrap();
    assert_eq!(renamed.items, [item]);
    assert_eq!(renamed.added, first.added);
    assert!(first.added.contains_key(&item));
    delete_collection_in(&library, first.id).unwrap();
    assert_eq!(collections_of(&lock(&library.archive)), [renamed]);
    assert!(delete_collection_in(&library, first.id).is_err());
}
