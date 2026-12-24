use std::time::SystemTime;

use super::*;

const MEDIA: &str = "0b9f6c1e-3f0c-4f43-9a51-6a2f0d3c8e11.mkv";
const FOLDER: &str = "5d2c9a7e-8b1f-4c3d-9e6a-1f2b3c4d5e6f";
const ATTACHMENT: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d-thumbnail.jpg";

/// What a crash leaves in `staging/`: a finished download, yt-dlp's folder for another save, and
/// an attachment that had not joined its item. They hold 26 bytes.
fn crash(root: &Path) {
    let staging = root.join("staging");
    fs::create_dir_all(staging.join(FOLDER).join(".deno")).unwrap();
    fs::write(staging.join(MEDIA), "media bytes").unwrap();
    fs::write(staging.join(FOLDER).join("media.f137.mp4.part"), "partial").unwrap();
    fs::write(staging.join(FOLDER).join(".deno").join("cache"), "js!").unwrap();
    fs::write(staging.join(ATTACHMENT), "image").unwrap();
}

/// The names in `staging/`, sorted.
fn staged(root: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(root.join("staging"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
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

#[test]
fn clearing_after_opening_empties_staging_and_changes_nothing_else() {
    let mut fixture = Fixture::new();
    assert!(fixture.archive.leftovers().unwrap().is_empty());
    let id = fixture.add_item("saved", Some("video"));
    for payload in ["first", "second"] {
        let media = fixture.staged(payload);
        indexed(
            fixture
                .archive
                .update_item(id, Some(&media), &[], &mut fixture.workspace, |_| {}),
        );
    }
    let record = &fixture.archive.catalog().items[&id].record;
    let kept = record.representative().unwrap().id;
    let mut versions = record.versions().iter().map(|version| version.id);
    let discarded = versions.find(|version| *version != kept).unwrap();
    indexed(fixture.archive.discard(
        id,
        &[discarded],
        Reason::Requested,
        &mut fixture.workspace,
        |_| {},
    ));
    let root = fixture.archive.root().to_owned();
    assert_eq!(file_count(&root.join("trash")), 1);
    drop(fixture.archive);
    let before = tree(&root);
    assert_eq!(file_count(&root.join("staging")), 0);
    crash(&root);

    let archive = Archive::open(&root).unwrap();
    let cleared = archive.leftovers().unwrap().clear();
    assert_eq!((cleared.entries, cleared.bytes), (3, 26));
    assert!(cleared.failures.is_empty(), "{cleared:?}");
    assert!(archive.leftovers().unwrap().is_empty());
    drop(archive);
    assert_eq!(tree(&root), before);
}

#[test]
fn clearing_spares_what_a_save_holds_and_what_is_staged_after_the_listing() {
    let mut fixture = Fixture::new();
    let root = fixture.archive.root().to_owned();
    crash(&root);
    let item = fixture.add_item("saving", Some("video"));
    // A save in progress: its media, yt-dlp's folder, and its attachments.
    let media = fixture.staged("downloaded");
    fs::create_dir(media.work_folder()).unwrap();
    fs::write(media.work_folder().join("media.info.json"), "{}").unwrap();
    let attachments = fixture.attachments();
    let leftovers = fixture.archive.leftovers().unwrap();
    let later = fixture.staged("later");
    assert_eq!(leftovers.clear().entries, 3);
    assert_eq!(fs::read_to_string(later.path()).unwrap(), "later");
    fs::remove_file(later.path()).unwrap();
    drop(later);

    // The save publishes as if nothing happened. What it leaves becomes a leftover once it ends.
    indexed(fixture.archive.add_download(
        item,
        &media,
        &Download {
            version: media.version().id,
            formats: "18".into(),
            size: 10,
            sha256: "0".repeat(64),
            at: jiff::Timestamp::UNIX_EPOCH,
        },
        None,
        &attachments,
        &mut fixture.workspace,
        |_| {},
    ));
    assert_eq!(staged(&root), [media.version().id.to_string()]);
    assert!(fixture.archive.leftovers().unwrap().is_empty());
    drop((media, attachments));
    let saved = fixture.reopen();
    assert_eq!(saved.archive.leftovers().unwrap().clear().entries, 1);
    assert_eq!(staged(&root), [""; 0]);
    assert_eq!(saved.archive.catalog().problems, []);
    let record = &saved.archive.catalog().items[&item].record;
    assert_eq!(record.versions().len(), 1);
}

#[test]
fn flushing_leaves_an_unwritten_or_published_file_for_the_save_to_judge() {
    let mut fixture = Fixture::new();
    let item = fixture.add_item("flushed", None);
    let media = fixture.staged("video");
    let attachments = fixture.attachments();
    fs::remove_file(media.path()).unwrap();
    media.flush().unwrap();
    let update = |fixture: &mut Fixture| {
        let (media, workspace) = (Some(&media), &mut fixture.workspace);
        (fixture.archive).update_item(item, media, &attachments, workspace, |_| {})
    };
    assert!(matches!(update(&mut fixture), Err(Error::Io { path, .. }) if path == media.path()));

    fs::write(media.path(), "video").unwrap();
    for _ in 0..2 {
        media.flush().unwrap();
        for attachment in &attachments {
            attachment.flush().unwrap();
        }
        // The second save finds every file in the item folder.
        indexed(update(&mut fixture));
    }
}

/// Links `link` to the folder `target`, as a junction on Windows, which needs no privilege.
fn link_folder(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn clearing_deletes_a_link_and_never_what_it_points_to() {
    let fixture = Fixture::new();
    let root = fixture.archive.root().to_owned();
    let outside = fixture.dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.txt"), "keep").unwrap();
    crash(&root);
    let staging = root.join("staging");
    link_folder(&outside, &staging.join("link"));
    link_folder(&outside, &staging.join(FOLDER).join("link"));

    let cleared = fixture.archive.leftovers().unwrap().clear();
    assert_eq!((cleared.entries, cleared.failures.len()), (4, 0));
    assert_eq!(staged(&root), [""; 0]);
    assert_eq!(
        fs::read_to_string(outside.join("keep.txt")).unwrap(),
        "keep"
    );

    fs::remove_dir(&staging).unwrap();
    link_folder(&outside, &staging);
    assert!(matches!(fixture.archive.leftovers(), Err(Error::Io { .. })));
    assert_eq!(
        fs::read_to_string(outside.join("keep.txt")).unwrap(),
        "keep"
    );
}

#[cfg(windows)]
#[test]
fn clearing_leaves_a_file_that_a_program_holds_open_for_the_next_time() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::new();
    let root = fixture.archive.root().to_owned();
    crash(&root);
    let held = File::options()
        .read(true)
        .share_mode(0)
        .open(
            root.join("staging")
                .join(FOLDER)
                .join(".deno")
                .join("cache"),
        )
        .unwrap();
    let cleared = fixture.archive.leftovers().unwrap().clear();
    assert_eq!((cleared.entries, cleared.failures.len()), (2, 1));
    assert_eq!(staged(&root), [FOLDER]);

    drop(held);
    let fixture = fixture.reopen();
    assert_eq!(fixture.archive.leftovers().unwrap().clear().entries, 1);
    assert_eq!(staged(&root), [""; 0]);
}
