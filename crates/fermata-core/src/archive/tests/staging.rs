use std::time::SystemTime;

use super::*;

const MEDIA: &str = "0b9f6c1e-3f0c-4f43-9a51-6a2f0d3c8e11.mkv";
const FOLDER: &str = "5d2c9a7e-8b1f-4c3d-9e6a-1f2b3c4d5e6f";
const ATTACHMENT: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d-thumbnail.jpg";

/// What a crash leaves in `staging/`: a finished download, yt-dlp's folder for another save, and
/// an attachment that had not joined its item.
fn crash(root: &Path) -> Vec<Leftover> {
    let staging = root.join("staging");
    fs::create_dir_all(staging.join(FOLDER).join(".deno")).unwrap();
    fs::write(staging.join(MEDIA), "media bytes").unwrap();
    fs::write(staging.join(FOLDER).join("media.f137.mp4.part"), "partial").unwrap();
    fs::write(staging.join(FOLDER).join(".deno").join("cache"), "js!").unwrap();
    fs::write(staging.join(ATTACHMENT), "image").unwrap();
    let leftover = |name: &str, kind, size| Leftover {
        name: name.into(),
        kind,
        size,
    };
    vec![
        leftover(MEDIA, LeftoverKind::Media, 11),
        leftover(FOLDER, LeftoverKind::Folder, 10),
        leftover(ATTACHMENT, LeftoverKind::File, 5),
    ]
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
fn opening_an_archive_reports_staging_leftovers_and_changes_nothing() {
    let fixture = Fixture::new();
    assert_eq!(fixture.archive.leftovers().unwrap(), []);
    let root = fixture.archive.root().to_owned();
    let expected = crash(&root);
    let before = tree(&root);

    let fixture = fixture.reopen();
    let leftovers = fixture.archive.leftovers().unwrap();
    assert_eq!(leftovers, expected);
    assert_eq!(leftovers.iter().map(|l| l.size).sum::<u64>(), 26);
    drop(fixture.archive);
    assert_eq!(tree(&root), before);
}

#[test]
fn clearing_deletes_only_named_leftovers_that_no_save_or_import_holds() {
    let mut fixture = Fixture::new();
    let root = fixture.archive.root().to_owned();
    let crashed = crash(&root);
    let item = fixture.add_item("saving", Some("video"));
    // A save in progress: its media, yt-dlp's folder, and its attachments.
    let media = fixture.staged("downloaded");
    fs::create_dir(media.work_folder()).unwrap();
    fs::write(media.work_folder().join("media.info.json"), "{}").unwrap();
    let attachments = fixture.attachments();
    assert_eq!(fixture.archive.leftovers().unwrap(), crashed);

    // Names every entry of `staging/` except one, and names outside it.
    let mut names: Vec<String> = fs::read_dir(root.join("staging"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != ATTACHMENT)
        .collect();
    names.extend(["..", "../archive.json", "channels", ""].map(String::from));
    fixture.archive.clear_leftovers(&names).unwrap();
    assert_eq!(fixture.archive.leftovers().unwrap(), &crashed[2..]);
    assert!(root.join("archive.json").is_file());
    assert!(fixture.channel_dir().join(Channel::FILE).is_file());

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
    let folder = media.version().id.to_string();
    drop((media, attachments));
    let folder = Leftover {
        name: folder,
        kind: LeftoverKind::Folder,
        size: 2,
    };
    let mut expected = vec![crashed[2].clone(), folder];
    expected.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(fixture.archive.leftovers().unwrap(), expected);
    let saved = fixture.reopen();
    assert_eq!(saved.archive.catalog().problems, []);
    assert_eq!(
        saved.archive.catalog().items[&item].record.versions().len(),
        1
    );

    let names: Vec<_> = expected.into_iter().map(|leftover| leftover.name).collect();
    saved.archive.clear_leftovers(&names).unwrap();
    assert_eq!(saved.archive.leftovers().unwrap(), []);
    assert_eq!(file_count(&root.join("staging")), 0);
}
