use super::*;
use jiff::Timestamp;
use post::{Audience, Choice, Image, PollKind, PostAttachment};
fn post() -> Post {
    Post::new(
        SourceId::youtube("post"),
        Audience::Public,
        Timestamp::UNIX_EPOCH,
    )
}
fn image(url: &str, bytes: &[u8]) -> Image {
    Image {
        url: url.into(),
        file: Some(image_name(bytes)),
    }
}

#[test]
fn poll_updates_reuse_images_and_edits_keep_the_exact_old_bytes() {
    let mut f = Fixture::new();
    let mut p = post();
    let poll = |image: Image, total: &str| PostAttachment::Poll {
        kind: PollKind::Image,
        choices: vec![Choice {
            text: "option".into(),
            image: Some(image),
            percentage: None,
        }],
        total: Some(total.into()),
    };
    p.attachments = vec![poll(image("a=s0", b"first"), "1")];
    indexed(
        f.archive
            .save_post(f.channel, &p, &[b"first"], &mut f.workspace),
    );
    let dir = f
        .archive
        .root()
        .join(&f.archive.catalog().posts[&p.id()].folder);
    p.attachments = vec![poll(
        Image {
            url: "a=s800".into(),
            file: None,
        },
        "2",
    )];
    indexed(f.archive.save_post(f.channel, &p, &[], &mut f.workspace));
    assert!(!dir.join("history").exists());
    let old = fs::read(dir.join("post.json")).unwrap();
    p.attachments = vec![poll(image("b", b"second"), "3")];
    indexed(
        f.archive
            .save_post(f.channel, &p, &[b"second"], &mut f.workspace),
    );
    indexed(
        f.archive
            .save_post(f.channel, &p, &[b"second"], &mut f.workspace),
    );
    assert_eq!(fs::read(dir.join("history/000001.json")).unwrap(), old);
    assert_eq!(file_count(&dir.join("history")), 1);
    f.archive.rescan().unwrap();
    assert_eq!(f.archive.catalog().posts, f.workspace.posts().unwrap());
    fs::remove_file(dir.join(image_name(b"first"))).unwrap();
    f.archive.rescan().unwrap();
    assert_eq!(
        f.archive.catalog().posts[&p.id()].missing,
        [image_name(b"first")]
    );
    fs::write(dir.join("history/000001.json"), b"{").unwrap();
    f.archive.rescan().unwrap();
    assert!(
        f.archive
            .catalog()
            .problems
            .iter()
            .any(|p| matches!(p.kind, ProblemKind::InvalidRecord(_)))
    );
}
#[test]
fn ambiguous_records_cannot_be_republished() {
    let mut f = Fixture::new();
    let p = post();
    let list = Playlist::new(SourceId::youtube("list"), "Mix");
    indexed(f.archive.save_post(f.channel, &p, &[], &mut f.workspace));
    indexed(f.archive.save_playlist(&list, &mut f.workspace));
    let c = f.archive.catalog();
    for folder in [&c.posts[&p.id()].folder, &c.playlists[&list.id()].folder] {
        let path = f.archive.root().join(folder);
        copy_tree(&path, &path.with_file_name("duplicate"));
    }
    f.archive.rescan().unwrap();
    let c = f.archive.catalog();
    assert!(c.posts.is_empty() && c.playlists.is_empty());
    assert!(
        c.problems
            .iter()
            .any(|p| matches!(p.kind, ProblemKind::DuplicatePost(_)))
    );
    assert!(
        c.problems
            .iter()
            .any(|p| matches!(p.kind, ProblemKind::DuplicatePlaylist(_)))
    );
    assert!(
        f.archive
            .save_post(f.channel, &p, &[], &mut f.workspace)
            .is_err()
    );
    assert!(f.archive.save_playlist(&list, &mut f.workspace).is_err());
}

#[test]
fn distinct_ids_claiming_one_source_are_reported_but_remain_indexed() {
    let mut f = Fixture::new();
    let original = post();
    let list = Playlist::new(SourceId::youtube("list"), "Mix");
    indexed(
        f.archive
            .save_post(f.channel, &original, &[], &mut f.workspace),
    );
    indexed(f.archive.save_playlist(&list, &mut f.workspace));
    let second = post();
    let other = Playlist::new(list.source().clone(), "Other");
    assert!(
        f.archive
            .save_post(f.channel, &second, &[], &mut f.workspace)
            .is_err()
    );
    assert!(f.archive.save_playlist(&other, &mut f.workspace).is_err());
    for (folder, file, bytes) in [
        (
            f.channel_dir().join("posts/other"),
            Post::FILE,
            serialize(&second),
        ),
        (
            f.archive.root().join("playlists/other"),
            Playlist::FILE,
            serialize(&other),
        ),
    ] {
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(file), bytes).unwrap();
    }
    f.archive.rescan().unwrap();
    let c = f.archive.catalog();
    assert_eq!((c.posts.len(), c.playlists.len()), (2, 2));
    assert!(
        c.problems
            .iter()
            .any(|p| matches!(p.kind, ProblemKind::DuplicatePostSource(_)))
    );
    assert!(
        c.problems
            .iter()
            .any(|p| matches!(p.kind, ProblemKind::DuplicatePlaylistSource(_)))
    );
}

#[test]
fn an_existing_image_with_different_bytes_blocks_the_entire_edit() {
    let mut f = Fixture::new();
    let mut p = post();
    indexed(f.archive.save_post(f.channel, &p, &[], &mut f.workspace));
    let dir = f
        .archive
        .root()
        .join(&f.archive.catalog().posts[&p.id()].folder);
    let path = dir.join(image_name(b"new"));
    fs::write(&path, b"existing").unwrap();
    p.attachments = vec![PostAttachment::Image(image("new", b"new"))];
    assert!(
        f.archive
            .save_post(f.channel, &p, &[b"new"], &mut f.workspace)
            .is_err()
    );
    assert_eq!(fs::read(path).unwrap(), b"existing");
    assert!(!dir.join("history").exists());
    f.archive.rescan().unwrap();
    assert!(
        f.archive.catalog().posts[&p.id()]
            .record
            .attachments
            .is_empty()
    );
}
