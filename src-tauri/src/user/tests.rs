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

#[test]
fn edits_return_the_saved_user_work() {
    let (_dir, library, item, version) = library();
    assert_eq!(
        user_work_of(&lock(&library.archive), item),
        Ok(UserWorkDto::default())
    );
    edit_user_work(&library, item, |work| work.notes = "12:34 chorus".into()).unwrap();
    edit_user_work(&library, item, |work| {
        work.set_tags(vec![" live ".into(), "LIVE".into()]);
    })
    .unwrap();
    let input = |id, name: &str| ClipInput {
        id,
        name: name.into(),
        version,
        start: 1.0,
        end: 2.0,
    };
    let saved = save_clip(&library, item, input(None, "Intro")).unwrap();
    let clip = saved.clips[0].id();
    let saved = save_clip(&library, item, input(Some(clip), "Opening")).unwrap();
    assert_eq!(saved.notes, "12:34 chorus");
    assert_eq!(saved.tags, ["live"]);
    assert_eq!(saved.clips.len(), 1);
    assert_eq!(saved.clips[0].name, "Opening");
    let gone: ClipId = "00000000-0000-4000-8000-000000000000".parse().unwrap();
    assert!(save_clip(&library, item, input(Some(gone), "Lost")).is_err());
    assert_eq!(user_work_of(&lock(&library.archive), item), Ok(saved));
}

#[test]
fn tags_never_hold_singing_which_the_setlist_sets() {
    let (_dir, library, item, _) = library();
    let tags = vec![
        "live".into(),
        "Singing".into(),
        "ｓｉｎｇｉｎｇ".into(),
        " singing\t".into(),
    ];
    assert_eq!(set_tags(&library, item, tags).unwrap().tags, ["live"]);
    // One saved before the rule stays out of sight, and the next edit drops it.
    edit_user_work(&library, item, |work| {
        work.set_tags(vec!["singing".into(), "live".into()]);
    })
    .unwrap();
    assert_eq!(
        user_work_of(&lock(&library.archive), item).unwrap().tags,
        ["live"]
    );
    let tags = vec!["live".into(), "acoustic".into()];
    let _ = set_tags(&library, item, tags).unwrap();
    let catalog = lock(&library.archive);
    assert_eq!(
        catalog.catalog().user_work[&item].tags(),
        ["live", "acoustic"]
    );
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
    let renamed = update_collection_in(&library, second.id, "Gamma".into(), vec![item]).unwrap();
    assert_eq!(renamed.items, [item]);
    delete_collection_in(&library, first.id).unwrap();
    assert_eq!(collections_of(&lock(&library.archive)), [renamed]);
    assert!(delete_collection_in(&library, first.id).is_err());
}
