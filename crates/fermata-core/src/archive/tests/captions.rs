use std::collections::BTreeMap;

use super::*;
use crate::captions::CaptionFile;
use crate::captions::tests::cue;

const PUBLISHER: &str = "subtitles.ja.srv3";
const AUTOMATIC: &str = "automatic_captions.ja.vtt";

fn caption(f: &Fixture, file: &str, kind: AttachmentKind, text: &str) -> StagedAttachment {
    let attachment = Attachment {
        file: file.into(),
        kind,
        chat: None,
    };
    let staged = f.archive.stage_attachment(attachment).unwrap();
    fs::write(staged.path(), text).unwrap();
    staged
}

/// An item with a publisher's caption file that holds no cues.
fn captioned(f: &mut Fixture) -> ItemId {
    let id = f.add_item("Video", None);
    let kind = AttachmentKind::Subtitles(Some("ja".into()));
    let staged = caption(f, PUBLISHER, kind, "<timedtext/>");
    indexed((f.archive).update_item(id, None, &[staged], &mut f.workspace, |_| {}));
    id
}

#[test]
fn caption_files_join_the_cache_when_listed_and_when_they_change() {
    let mut f = Fixture::new();
    let bare = f.add_item("Bare", None);
    let item = captioned(&mut f);
    let file = |name: &str, cues| CaptionFile {
        name: name.into(),
        cues,
    };
    assert_eq!(f.workspace.captions(bare).unwrap(), []);
    let captions = |workspace: &Workspace| workspace.captions(item).unwrap();
    let empty = file(PUBLISHER, vec![]);
    assert_eq!(captions(&f.workspace), std::slice::from_ref(&empty));

    let kind = AttachmentKind::AutomaticCaptions("ja".into());
    let text = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n自動\n";
    let staged = caption(&f, AUTOMATIC, kind, text);
    indexed((f.archive).update_item(item, None, &[staged], &mut f.workspace, |_| {}));
    let automatic = file(AUTOMATIC, vec![cue(1.0, 2.0, "自動")]);
    assert_eq!(captions(&f.workspace), [empty, automatic.clone()]);

    // A file changed outside the app is read again by the next scan, in the item's order.
    fs::write(
        f.item_dir(item).join(PUBLISHER),
        r#"<timedtext><body><p t="3000" d="1500">字幕</p></body></timedtext>"#,
    )
    .unwrap();
    let mut f = f.reopen();
    f.archive.reindex(&mut f.workspace).unwrap();
    let both = [file(PUBLISHER, vec![cue(3.0, 4.5, "字幕")]), automatic];
    assert_eq!(captions(&f.workspace), both);
    let stamps = f.workspace.caption_stamps().unwrap();
    assert!(stamps.keys().eq([&item]));
    f.archive.reindex(&mut f.workspace).unwrap();
    assert_eq!(f.workspace.caption_stamps().unwrap(), stamps);

    // The stamps stay known while the root is away, so that a rebuild then drops nothing.
    let root = f.archive.root().to_owned();
    let offline = Archive::disconnected(&root, &f.workspace).unwrap().unwrap();
    assert_eq!(offline.catalog().captions, stamps);

    // A fresh Workspace on a copy reads every caption file.
    let copy = f.dir.path().join("copy");
    copy_tree(&root, &copy);
    let mut archive = Archive::open(&copy).unwrap();
    let mut workspace = Workspace::open(f.dir.path().join("fresh.db")).unwrap();
    archive.reindex(&mut workspace).unwrap();
    assert_eq!(captions(&workspace), both);

    // Files that are gone leave the cache.
    for name in [PUBLISHER, AUTOMATIC] {
        fs::remove_file(f.item_dir(item).join(name)).unwrap();
    }
    f.archive.rescan().unwrap();
    f.archive.reindex(&mut f.workspace).unwrap();
    assert_eq!(captions(&f.workspace), []);
    assert_eq!(f.workspace.caption_stamps().unwrap(), BTreeMap::new());
}

#[test]
fn a_reindex_writes_the_captions_of_many_items_in_one_commit() {
    let mut f = Fixture::new();
    for _ in 0..5 {
        captioned(&mut f);
    }
    let path = f.dir.path().join("new.db");
    let mut new = Workspace::open(&path).unwrap();
    // The file's header counts the commits that changed it.
    let commits = || {
        let bytes = fs::read(&path).unwrap();
        u32::from_be_bytes(bytes[24..28].try_into().unwrap())
    };
    let before = commits();
    f.archive.reindex(&mut new).unwrap();
    // The other one is that of the records.
    assert_eq!(commits() - before, 2);
    assert_eq!(new.caption_stamps().unwrap().len(), 5);
}

/// `remove_attachment` would delete a file that an attachment took.
#[test]
fn files_of_a_reserved_name_are_left_alone_and_no_attachment_takes_one() {
    const NAMES: [&str; 3] = [
        "transcript-generated.json",
        "transcript.json",
        "summary-generated.json",
    ];
    let mut f = Fixture::new();
    let item = captioned(&mut f);
    for name in NAMES {
        fs::write(f.item_dir(item).join(name), name).unwrap();
    }
    let mut f = f.reopen();
    f.archive.reindex(&mut f.workspace).unwrap();
    assert_eq!(f.archive.catalog().problems, []);
    for name in NAMES {
        for name in [name.to_owned(), name.to_uppercase()] {
            assert!(!Attachment::is_valid_name(&name));
            let attachment = Attachment {
                file: name,
                kind: AttachmentKind::Description,
                chat: None,
            };
            let taken = (f.archive).list_attachment(item, &attachment, &mut f.workspace);
            assert!(matches!(taken, Err(Error::AttachmentName(_))), "{taken:?}");
        }
    }
    let rename = |item: &mut Item| item.title = "Renamed".into();
    indexed((f.archive).update_item(item, None, &[], &mut f.workspace, rename));
    for name in NAMES {
        let kept = fs::read_to_string(f.item_dir(item).join(name)).unwrap();
        assert_eq!(kept, name);
    }
}
