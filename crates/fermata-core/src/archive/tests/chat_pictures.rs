use std::collections::BTreeMap;

use super::*;
use crate::archive::post::image_name;

fn webp(image: &str) -> Vec<u8> {
    [b"RIFF0000WEBP", image.as_bytes()].concat()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_picture_is_kept_once_by_its_content_and_no_scan_reports_it() {
    let mut f = Fixture::new();
    assert!(f.archive.chat_pictures(f.channel).unwrap().is_empty());
    let mut save = |picture: &str, bytes: &[u8]| {
        f.archive
            .save_chat_picture(f.channel, picture, bytes)
            .unwrap()
    };
    let wave = save("wave", &webp("wave")).unwrap();
    assert_eq!(save("ytc/same", &webp("wave")), Some(wave.clone()));
    let heart = save("heart", &webp("heart")).unwrap();
    // The page could not show these.
    assert_eq!(save("gif", b"GIF89a..."), None);
    assert_eq!(save("html", b"<html>"), None);
    let expected = BTreeMap::from([
        ("heart".to_owned(), heart.clone()),
        ("wave".to_owned(), wave.clone()),
        ("ytc/same".to_owned(), wave.clone()),
    ]);

    let f = f.reopen();
    assert_eq!(f.archive.catalog().problems, []);
    assert_eq!(f.archive.chat_pictures(f.channel).unwrap(), expected);
    let dir = f.channel_dir().join("chat-pictures");
    let mut files = vec![heart, wave.clone(), "index.json".to_owned()];
    files.sort();
    assert_eq!(names(&dir), files);
    assert_eq!(wave, image_name(&webp("wave")));
    let file = f.archive.chat_picture_file(f.channel, &wave).unwrap();
    assert_eq!(fs::read(&file).unwrap(), webp("wave"));
    for refused in ["index.json", "../channel.json", ""] {
        assert_eq!(f.archive.chat_picture_file(f.channel, refused), None);
    }

    // A file that went away is no longer kept, and the next save brings it back.
    fs::remove_file(&file).unwrap();
    assert_eq!(f.archive.chat_pictures(f.channel).unwrap().len(), 1);
    let mut f = f;
    let again = f
        .archive
        .save_chat_picture(f.channel, "wave", &webp("wave"));
    assert_eq!(again.unwrap(), Some(wave));
    assert_eq!(f.archive.chat_pictures(f.channel).unwrap(), expected);
}

#[test]
fn an_interrupted_picture_loses_no_other_and_a_retry_completes_it() {
    for step in [
        Step::Folder,
        Step::Image(0),
        Step::RecordWritten,
        Step::RecordPublished,
    ] {
        let mut f = Fixture::new();
        let save = |f: &mut Fixture, picture: &str| {
            f.archive
                .save_chat_picture(f.channel, picture, &webp(picture))
        };
        save(&mut f, "old").unwrap();
        f.archive.interrupt_at(Some(step));
        assert!(save(&mut f, "new").is_err(), "{step:?}");
        let mut f = f.reopen();
        assert_eq!(f.archive.catalog().problems, []);
        let kept = f.archive.chat_pictures(f.channel).unwrap();
        assert!(kept.contains_key("old"), "{step:?}");
        assert_eq!(kept.contains_key("new"), step == Step::RecordPublished);
        save(&mut f, "new").unwrap();
        assert_eq!(f.archive.chat_pictures(f.channel).unwrap().len(), 2);
        let dir = f.channel_dir().join("chat-pictures");
        assert_eq!(names(&dir).len(), 3, "{step:?}");
    }
}

#[test]
fn an_index_that_cannot_be_read_is_reported_and_stays() {
    for damaged in [
        "{".to_owned(),
        r#"{"format":2,"id":"ID","pictures":{}}"#.to_owned(),
        r#"{"format":1,"id":"ID","pictures":{"a":"../a.png"}}"#.to_owned(),
        r#"{"format":1,"id":"00000000-0000-4000-8000-000000000000","pictures":{}}"#.to_owned(),
    ] {
        let mut f = Fixture::new();
        let saved = f.archive.save_chat_picture(f.channel, "a", &webp("a"));
        saved.unwrap();
        let index = f.channel_dir().join("chat-pictures/index.json");
        let damaged = damaged.replace("ID", &f.channel.to_string());
        fs::write(&index, &damaged).unwrap();
        let mut f = f.reopen();
        let problems = &f.archive.catalog().problems;
        assert_eq!(problems.len(), 1, "{damaged}");
        assert!(problems[0].folders[0].ends_with("/chat-pictures/index.json"));
        assert!(f.archive.chat_pictures(f.channel).is_err());
        let saved = f.archive.save_chat_picture(f.channel, "b", &webp("b"));
        assert!(saved.is_err());
        assert_eq!(fs::read_to_string(&index).unwrap(), damaged);
    }
}
