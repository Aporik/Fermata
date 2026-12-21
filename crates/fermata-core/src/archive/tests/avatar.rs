use super::*;

fn jpg(image: &str) -> Vec<u8> {
    [b"\xff\xd8\xff", image.as_bytes()].concat()
}

fn png(image: &str) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n", image.as_bytes()].concat()
}

/// The file names and contents of `dir`, sorted.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read(path).unwrap())
        })
        .collect();
    files.sort();
    files
}

#[test]
fn a_replaced_avatar_stays_in_history_and_no_scan_reports_it() {
    let mut f = Fixture::new();
    let mut stamps = Vec::new();
    for (image, saved) in [
        (jpg("first"), true),
        (jpg("first"), false),
        (png("second"), true),
        (b"<html>".to_vec(), false),
        (jpg("third!"), true),
    ] {
        let result = f.archive.save_avatar(f.channel, &image);
        assert_eq!(result.unwrap(), saved);
        let avatar = f.archive.catalog().channels[&f.channel].avatar.clone();
        stamps.push(avatar.unwrap());
    }
    assert_eq!(stamps[0], stamps[1]);
    assert_ne!(stamps[1].stamp, stamps[2].stamp);
    assert_eq!(stamps[2], stamps[3]);
    let dir = f.channel_dir();
    assert_eq!(fs::read(dir.join("avatar.jpg")).unwrap(), jpg("third!"));
    assert!(!dir.join("avatar.png").exists());
    assert_eq!(
        files(&dir.join("history/avatar")),
        [
            ("000001.jpg".to_owned(), jpg("first")),
            ("000002.png".to_owned(), png("second")),
        ]
    );

    // A rename keeps its own history beside the images.
    indexed(
        f.archive
            .update_channel(f.channel, &mut f.workspace, |channel| {
                channel.name = "Renamed".into();
            }),
    );
    let entry = f.archive.catalog().channels[&f.channel].clone();
    assert_eq!(entry.avatar.as_ref(), stamps.last());
    let f = f.reopen();
    assert_eq!(f.archive.catalog().channels[&f.channel], entry);
    assert_eq!(f.archive.catalog().problems, []);
    assert!(dir.join("history/000001.json").exists());
}

#[test]
fn an_interrupted_avatar_loses_no_image_and_a_retry_completes_it() {
    for step in [
        Step::RecordWritten,
        Step::RevisionPublished,
        Step::RecordPublished,
    ] {
        let mut f = Fixture::new();
        f.archive.save_avatar(f.channel, &jpg("old")).unwrap();
        f.archive.interrupt_at(Some(step));
        assert!(f.archive.save_avatar(f.channel, &png("new")).is_err());
        let mut f = f.reopen();
        let dir = f.channel_dir();
        let kept = |path: &str| fs::read(dir.join(path)).is_ok_and(|bytes| bytes == jpg("old"));
        assert!(
            kept("avatar.jpg") || kept("history/avatar/000001.jpg"),
            "{step:?}"
        );
        assert_eq!(f.archive.catalog().problems, []);
        let retried = f.archive.save_avatar(f.channel, &png("new")).unwrap();
        assert_eq!(retried, step != Step::RecordPublished);
        assert_eq!(fs::read(dir.join("avatar.png")).unwrap(), png("new"));
        assert_eq!(files(&dir.join("history/avatar")).len(), 1, "{step:?}");
        assert!(!dir.join("avatar.tmp").exists());
    }
}
