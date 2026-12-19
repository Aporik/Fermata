use super::*;
use archive::{
    Playlist, Post, image_name,
    playlist::{Availability, Entry},
    post::{Audience, Image, PostAttachment},
};

const STEPS: &[Step] = &[
    Step::Folder,
    Step::ImageStaged(0),
    Step::Image(0),
    Step::ImageStaged(1),
    Step::Image(1),
    Step::RevisionWritten,
    Step::RevisionPublished,
    Step::RecordWritten,
    Step::RecordPublished,
];
const BYTES: [&[u8]; 2] = [b"left", b"right"];

fn save(a: &mut Archive, w: &mut Workspace, path: &Path, op: &str) -> Result {
    let bytes = fs::read(path.with_extension("target"))?;
    if op == "playlist" {
        indexed(a.save_playlist(&serde_json::from_slice(&bytes)?, w)?)
    } else {
        let owner = *a.catalog().channels.keys().next().ok_or("missing owner")?;
        indexed(a.save_post(owner, &serde_json::from_slice(&bytes)?, &BYTES, w)?)
    }
}

pub(super) fn writer(root: &Path, path: &Path, op: &str, step: &str) -> Result {
    let mut a = Archive::open(root)?;
    let mut w = Workspace::open(path)?;
    a.interrupt_at(Some(
        *STEPS
            .iter()
            .find(|s| format!("{s:?}") == step)
            .ok_or("unknown step")?,
    ));
    let save = match op {
        "post" | "edit" | "playlist" => save,
        _ => music::save,
    };
    stop_and_wait(save(&mut a, &mut w, path, op))
}

fn image(bytes: &[u8]) -> PostAttachment {
    let name = image_name(bytes);
    PostAttachment::Image(Image {
        url: format!("https://example.invalid/{name}"),
        file: Some(name),
    })
}

pub(super) fn check() -> Result {
    let mut kills = 0;
    for op in ["post", "edit", "playlist"] {
        for &step in STEPS {
            match step {
                Step::ImageStaged(_) | Step::Image(_) if op == "playlist" => continue,
                Step::RevisionWritten | Step::RevisionPublished if op != "edit" => continue,
                _ => {}
            }
            let temp = tempfile::tempdir()?;
            let root = temp.path().join("archive");
            let path = temp.path().join("workspace.db");
            let mut a = Archive::create(&root)?;
            let mut w = Workspace::open(&path)?;
            let channel = Channel::new("Publisher", vec![]);
            indexed(a.create_channel(&channel, &mut w)?)?;
            let at = Timestamp::UNIX_EPOCH;
            let mut list = Playlist::new(SourceId::youtube("list"), "Mix");
            let mut post = Post::new(SourceId::youtube("post"), Audience::Public, at);
            post.attachments.push(image(b"old"));
            let old = post.clone();
            let entry = Entry {
                video: "video".into(),
                title: Some("Title".into()),
                uploader: None,
                availability: Availability::Available,
            };
            list.complete_read(vec![(0, entry)], at)?;
            let before = list.clone();
            if op == "playlist" {
                indexed(a.save_playlist(&list, &mut w)?)?;
                list.complete_read(vec![], Timestamp::from_second(1)?)?;
                fs::write(path.with_extension("target"), serde_json::to_vec(&list)?)?;
            } else {
                if op == "edit" {
                    indexed(a.save_post(channel.id(), &post, &[b"old"], &mut w)?)?;
                }
                post.attachments = BYTES.into_iter().map(image).collect();
                fs::write(path.with_extension("target"), serde_json::to_vec(&post)?)?;
            }
            drop((a, w));
            kill_at("records-write", &root, &path, op, step)?;
            kills += 1;
            let mut a = Archive::open(&root)?;
            let mut w = Workspace::open(&path)?;
            a.reindex(&mut w)?;
            for retry in [false, true] {
                if retry {
                    save(&mut a, &mut w, &path, op)?;
                    drop(a);
                    a = Archive::open(&root)?;
                }
                let committed = retry || step == Step::RecordPublished;
                let c = a.catalog();
                let mut posts: Vec<_> = c.posts.values().cloned().collect();
                fermata_core::archive::order::sort_posts_newest_first(&mut posts);
                assert_eq!(w.posts()?, posts);
                assert_eq!(w.playlists()?, c.playlists);
                assert!(c.problems.iter().all(|p| !retry
                    && matches!(
                        p.kind,
                        ProblemKind::MissingRecord | ProblemKind::UnlistedMedia(_)
                    )));
                if op == "playlist" {
                    assert_eq!(
                        &c.playlists[&list.id()].record,
                        if committed { &list } else { &before }
                    );
                } else if committed || op == "edit" {
                    let e = &c.posts[&post.id()];
                    assert_eq!(&e.record, if committed { &post } else { &old });
                    assert!(e.missing.is_empty());
                    assert_eq!(
                        e.history,
                        if committed && op == "edit" {
                            vec![old.clone()]
                        } else {
                            vec![]
                        }
                    );
                    let folder = root.join(&e.folder);
                    if committed {
                        for bytes in BYTES {
                            assert_eq!(fs::read(folder.join(image_name(bytes)))?, bytes);
                        }
                    }
                    if op == "edit" {
                        assert_eq!(fs::read(folder.join(image_name(b"old")))?, b"old");
                    }
                } else {
                    assert!(c.posts.is_empty());
                }
            }
        }
    }
    println!("records: {kills} interrupted saves retried");
    Ok(())
}
