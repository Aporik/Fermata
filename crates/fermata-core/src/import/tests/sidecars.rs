use super::*;

#[test]
fn cover_art_becomes_a_thumbnail_file_and_identical_sidecars_are_stored_once() {
    let fixture = Fixture::new();
    let red = fixture.cover("red.jpg", "red");
    let blue = fixture.cover("blue.jpg", "blue");
    let song = fixture.song(&fixture.sources().join("song.m4a"), &red);
    fs::copy(&red, fixture.sources().join("song.jpg")).unwrap();
    fs::copy(&blue, fixture.sources().join("song.webp")).unwrap();

    let plan = fixture.plan(&[&fixture.sources()]);
    let song_id = entry(&plan, "song.m4a").id;
    let batch = Batch::new(plan.move_entries(
        &[song_id],
        Target::Existing {
            channel: fixture.channel,
        },
    ))
    .unwrap();
    fixture.run(&batch);

    let id = fixture.items()["song"];
    let (item, file) = fixture.item(id);
    assert_eq!(item.versions()[0].kind, MediaKind::Audio);
    assert_eq!(file.extension(), Some(OsStr::new("mka")));
    assert_eq!(fixture.packets(&file), fixture.packets(&song));
    assert_eq!(
        attachments(&item),
        [
            ("thumbnail.jpg".into(), AttachmentKind::Thumbnail),
            ("thumbnail.webp".into(), AttachmentKind::Thumbnail),
        ]
    );
    let dir = fixture.item_dir(id);
    assert_eq!(
        fs::read(dir.join("thumbnail.jpg")).unwrap(),
        fs::read(&red).unwrap()
    );
    assert_eq!(
        fs::read(dir.join("thumbnail.webp")).unwrap(),
        fs::read(&blue).unwrap()
    );
    let streams = fixture.importer.tool.probe(&file).unwrap().streams;
    assert!(
        streams
            .iter()
            .all(|stream| stream.kind != StreamKind::Picture)
    );
}

#[test]
fn sidecars_with_content_the_item_holds_are_not_copied_again() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let english = "WEBVTT\nKind: captions\nLanguage: en\n\n\
                   00:00:00.000 --> 00:00:00.500 align:start position:0%\nHello <c>there</c>\n\n\
                   00:00:00.500 --> 00:00:01.000\nBye\n";
    let track = fixture.dir.path().join("embedded.vtt");
    fs::write(&track, english).unwrap();
    let stem = format!("Talk [{VIDEO}]");
    let source = fixture.media(
        &folder.join(format!("{stem}.mkv")),
        &format!(
            "-f lavfi -i testsrc=duration=1:size=64x48:rate=10 -f lavfi -i sine=duration=1 \
             -i {} -map 0 -map 1 -map 2 -c:v mpeg4 -c:a aac -c:s copy -shortest",
            track.display()
        ),
    );
    let info = info_json(&folder, &stem, VIDEO, (CHANNEL_A, "Channel A"));
    fs::write(
        folder.join(format!("{stem}.en.vtt")),
        english.replace('\n', "\r\n"),
    )
    .unwrap();
    fs::write(
        folder.join(format!("{stem}.ko.vtt")),
        english.replace("Bye", "안녕"),
    )
    .unwrap();
    fs::write(
        folder.join(format!("{stem}.description")),
        "Line one  \r\nLine two\n\n",
    )
    .unwrap();
    fs::write(
        folder.join(format!("{stem}.live_chat.json")),
        "{\"chat\":1}\n",
    )
    .unwrap();

    let plan = fixture.plan(&[&folder]);
    fixture.run(&Batch::new(plan).unwrap());

    let id = fixture.items()[&format!("{stem} from info")];
    let (item, file) = fixture.item(id);
    assert_eq!(
        attachments(&item),
        [
            ("info.json".into(), AttachmentKind::Info),
            (
                "subtitles.ko.vtt".into(),
                AttachmentKind::Subtitles(Some("ko".into()))
            ),
            ("live_chat.json".into(), AttachmentKind::LiveChat),
        ]
    );
    let dir = fixture.item_dir(id);
    assert_eq!(
        fs::read(dir.join("info.json")).unwrap(),
        fs::read(&info).unwrap()
    );
    assert_eq!(fixture.packets(&file), fixture.packets(&source));
    assert_eq!(
        fixture.packets(&file).len(),
        3,
        "video, audio, and subtitles"
    );
}

#[test]
fn mp4_subtitles_stay_in_the_source_and_their_sidecar_is_kept() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let track = fixture.dir.path().join("track.srt");
    fs::write(&track, "1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();
    fixture.media(
        &folder.join("Lecture.mp4"),
        &format!(
            "-f lavfi -i testsrc=duration=1:size=64x48:rate=10 -f lavfi -i sine=duration=1 \
             -i {} -map 0 -map 1 -map 2 -c:v mpeg4 -c:a aac -c:s mov_text -shortest",
            track.display()
        ),
    );
    fs::copy(&track, folder.join("Lecture.en.srt")).unwrap();

    let plan = fixture.plan(&[&folder]);
    let id = plan.entries().next().unwrap().id;
    let target = Target::Existing {
        channel: fixture.channel,
    };
    fixture.run(&Batch::new(plan.move_entries(&[id], target)).unwrap());

    let (item, file) = fixture.item(fixture.items()["Lecture"]);
    assert_eq!(
        attachments(&item),
        [(
            "subtitles.en.srt".into(),
            AttachmentKind::Subtitles(Some("en".into()))
        )]
    );
    let streams = fixture.importer.tool.probe(&file).unwrap().streams;
    assert!(
        streams
            .iter()
            .all(|stream| stream.kind != StreamKind::Subtitle)
    );
}

#[test]
fn retrying_attach_preserves_unlisted_files() {
    let fixture = Fixture::new();
    let id = fixture.catalog_item("Catalog", VIDEO);
    let dir = fixture.item_dir(id);
    fs::write(dir.join("info.json"), "old").unwrap();
    fs::write(dir.join("INFO-2.JSON"), "older").unwrap();
    let folder = fixture.sources();
    fixture.clip(&folder.join("clip.mp4"), 300);
    let info = info_json(&folder, "clip", VIDEO, (CHANNEL_A, "A"));
    let plan = fixture.plan(&[&folder]);
    assert_eq!(
        entry(&plan, "clip.mp4").verdict,
        Verdict::Attach { item: id }
    );
    fixture.run(&Batch::new(plan).unwrap());
    let dir = fixture.item_dir(id);
    assert_eq!(fs::read(dir.join("info.json")).unwrap(), b"old");
    assert_eq!(fs::read(dir.join("INFO-2.JSON")).unwrap(), b"older");
    assert_eq!(
        fs::read(dir.join("info-3.json")).unwrap(),
        fs::read(info).unwrap()
    );
    assert_eq!(fixture.item(id).0.attachments()[0].file, "info-3.json");
}

#[test]
fn cancelling_after_the_last_sidecar_does_not_publish() {
    let mut fixture = Fixture::new();
    fixture.importer.after_sidecar = Some(Cancel::cancel);
    let mut request = fixture.request(&fixture.video(), None);
    let path = fixture.sources().join("clip.info.json");
    fs::write(&path, "{}").unwrap();
    request.sidecars.push(Sidecar {
        path,
        kind: AttachmentKind::Info,
    });
    let states = fixture.import_with(&request, &Cancel::default(), |_| {});
    assert_eq!(states.last().unwrap(), "Cancelled");
    assert!(!states.iter().any(|state| state == "Publishing"));
    assert_eq!(fixture.item_count(), 0);
    assert_eq!(
        fs::read_dir(lock(&fixture.archive).root().join("staging"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn readonly_info_and_non_utf8_subtitles_keep_their_bytes() {
    let fixture = Fixture::new();
    let mut request = fixture.request(&fixture.video(), None);
    let files = [
        ("info.json", AttachmentKind::Info, b"{}".as_slice()),
        (
            "subtitles.srt",
            AttachmentKind::Subtitles(None),
            b"\xb0\xa1",
        ),
        (
            "subtitles.ass",
            AttachmentKind::Subtitles(None),
            b"\xff\xfe[\0S\0]\0",
        ),
    ];
    for (name, kind, bytes) in &files {
        let path = fixture.sources().join(name);
        fs::write(&path, bytes).unwrap();
        request.sidecars.push(Sidecar {
            path,
            kind: kind.clone(),
        });
    }
    let info = &request.sidecars[0].path;
    let original = fs::metadata(info).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    fs::set_permissions(info, readonly).unwrap();
    let status = fixture.importer.run(
        &fixture.archive,
        &fixture.workspace,
        &request,
        &Cancel::default(),
        |_| {},
    );
    fs::set_permissions(info, original).unwrap();
    let dir = fixture.item_dir(done(status));
    for (name, _, bytes) in files {
        assert_eq!(fs::read(dir.join(name)).unwrap(), bytes);
        assert!(
            !fs::metadata(dir.join(name))
                .unwrap()
                .permissions()
                .readonly()
        );
    }
}
