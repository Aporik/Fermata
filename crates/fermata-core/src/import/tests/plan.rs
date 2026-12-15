use super::*;

#[test]
fn sidecars_belong_to_the_media_file_with_their_stem() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let stem = format!("Song [{VIDEO}]");
    fixture.clip(&folder.join(format!("{stem}.mp4")), 300);
    fixture.clip(&folder.join("Plain.mkv"), 400);
    for suffix in [
        ".info.json",
        ".description",
        ".en.vtt",
        ".zh-Hans.srt",
        ".webp",
        ".live_chat.json",
        ".annotations.xml",
    ] {
        fs::write(folder.join(format!("{stem}{suffix}")), "sidecar").unwrap();
    }
    fs::write(folder.join("Plain.lrc"), "[00:01.00]la").unwrap();
    fs::write(folder.join("Lonely [abcdefghijk].info.json"), "{}").unwrap();
    fs::write(folder.join("folder.jpg"), "cover").unwrap();
    fs::write(folder.join("notes.txt"), "not media").unwrap();
    fs::write(folder.join(format!("{stem}.f137.mp4.part")), "partial").unwrap();

    let plan = fixture.plan(&[&folder]);

    let kinds = |name: &str| -> Vec<AttachmentKind> {
        entry(&plan, name)
            .sidecars
            .iter()
            .map(|sidecar| sidecar.kind.clone())
            .collect()
    };
    let mut song = kinds(&format!("{stem}.mp4"));
    song.sort_by_key(|kind| format!("{kind:?}"));
    assert_eq!(
        song,
        [
            AttachmentKind::Annotations,
            AttachmentKind::Description,
            AttachmentKind::Info,
            AttachmentKind::LiveChat,
            AttachmentKind::Subtitles(Some("en".into())),
            AttachmentKind::Subtitles(Some("zh-Hans".into())),
            AttachmentKind::Thumbnail,
        ]
    );
    assert_eq!(kinds("Plain.mkv"), [AttachmentKind::Subtitles(None)]);
    let mut orphans: Vec<_> = plan
        .orphans
        .iter()
        .map(|sidecar| (metadata::base_name(&sidecar.path), sidecar.kind.clone()))
        .collect();
    orphans.sort_by_key(|(name, _)| name.clone());
    assert_eq!(
        orphans,
        [
            (
                "Lonely [abcdefghijk].info.json".into(),
                AttachmentKind::Info
            ),
            ("folder.jpg".into(), AttachmentKind::Thumbnail),
        ]
    );
    let verdict = |name: &str| entry(&plan, name).verdict.clone();
    let unsupported = |reason| Verdict::Unsupported { reason };
    assert_eq!(verdict("notes.txt"), unsupported(Unsupported::NoMedia));
    assert_eq!(
        verdict(&format!("{stem}.f137.mp4.part")),
        unsupported(Unsupported::Incomplete)
    );
    assert_eq!(verdict("Plain.mkv"), Verdict::Ready);

    let picked = fixture.plan(&[&folder.join("Plain.mkv")]);
    assert_eq!(picked.entries().count(), 1);
    assert_eq!(picked.entries().next().unwrap().sidecars.len(), 1);
    assert_eq!(picked.orphans, []);
}

#[test]
fn metadata_comes_from_info_json_then_tags_then_the_file_name() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let tags = "-metadata title=Tagged -metadata date=20200102 \
                -metadata comment=https://www.youtube.com/watch?v=9bZkp7q19f0 \
                -metadata description=Embedded";
    let tagged = |name: &str, tone: u32| {
        fixture.media(
            &folder.join(name),
            &format!(
                "-f lavfi -i testsrc=duration=2:size=64x48:rate=10 \
                 -f lavfi -i sine=duration=2:frequency={tone} -c:v mpeg4 -c:a aac -shortest {tags}"
            ),
        )
    };
    tagged(&format!("Both [{VIDEO}].mkv"), 300);
    info_json(
        &folder,
        &format!("Both [{VIDEO}]"),
        VIDEO,
        (CHANNEL_A, "Channel A"),
    );
    tagged("Tags only [abcdefghijk].mkv", 400);
    fixture.clip(&folder.join("Name only [abcdefghijk].mp4"), 500);

    let plan = fixture.plan(&[&folder]);

    let both = entry(&plan, &format!("Both [{VIDEO}].mkv"));
    assert_eq!(both.title, format!("Both [{VIDEO}] from info"));
    assert_eq!(both.youtube_id.as_deref(), Some(VIDEO));
    let exact = jiff::Timestamp::from_second(1_700_000_000).unwrap();
    assert_eq!(both.published, Some(Published::Exact { at: exact }));
    let tagged = entry(&plan, "Tags only [abcdefghijk].mkv");
    assert_eq!(tagged.title, "Tagged");
    assert_eq!(tagged.youtube_id.as_deref(), Some(OTHER_VIDEO));
    let day = date(2020, 1, 2);
    assert_eq!(tagged.published, Some(Published::Day { on: day }));
    let named = entry(&plan, "Name only [abcdefghijk].mp4");
    assert_eq!(named.title, "Name only");
    assert_eq!(named.youtube_id.as_deref(), Some("abcdefghijk"));
    assert_eq!(named.published, None);

    let batch = Batch::new(plan.clone().move_entries(
        &plan.entries().map(|entry| entry.id).collect::<Vec<_>>(),
        Target::Existing {
            channel: fixture.channel,
        },
    ))
    .unwrap();
    fixture.run(&batch);
    let items = fixture.items();
    let (both, _) = fixture.item(items[&format!("Both [{VIDEO}] from info")]);
    assert_eq!(both.description.as_deref(), Some("Line one\nLine two"));
    assert_eq!(both.duration, Some(213));
    assert_eq!(
        both.thumbnails,
        [format!("https://i.ytimg.com/vi/{VIDEO}/maxresdefault.jpg")]
    );
    let (tagged, _) = fixture.item(items["Tagged"]);
    assert_eq!(tagged.description.as_deref(), Some("Embedded"));
    assert_eq!(tagged.duration, Some(2));
    assert_eq!(tagged.source(), Some(&SourceId::youtube(OTHER_VIDEO)));
}

#[test]
fn files_are_grouped_by_their_youtube_channel() {
    let fixture = Fixture::new();
    let existing = Channel::new("Known A", vec![SourceId::youtube(CHANNEL_A)]);
    let _ = fixture
        .archive
        .lock()
        .unwrap()
        .create_channel(&existing, &mut fixture.workspace.lock().unwrap())
        .unwrap();
    let folder = fixture.sources();
    let a = format!("From A [{VIDEO}]");
    fixture.clip(&folder.join(format!("{a}.mkv")), 300);
    info_json(&folder, &a, VIDEO, (CHANNEL_A, "Channel A"));
    let b = format!("From B [{OTHER_VIDEO}]");
    fixture.clip(&folder.join(format!("{b}.mp4")), 400);
    info_json(&folder, &b, OTHER_VIDEO, (CHANNEL_B, "Channel B"));
    let by_folder = folder.join(format!("Channel B [{CHANNEL_B}]"));
    fs::create_dir(&by_folder).unwrap();
    fixture.clip(&by_folder.join("Also B.mp4"), 500);
    fixture.clip(&folder.join("home video.mp4"), 600);

    let plan = fixture.plan(&[&folder]);

    assert_eq!(
        target_of(&plan, &format!("{a}.mkv")),
        Target::Existing {
            channel: existing.id()
        }
    );
    let channel_b = Target::New {
        name: "Channel B".into(),
        source: Some(SourceId::youtube(CHANNEL_B)),
    };
    assert_eq!(target_of(&plan, &format!("{b}.mp4")), channel_b);
    assert_eq!(target_of(&plan, "Also B.mp4"), channel_b);
    assert_eq!(target_of(&plan, "home video.mp4"), Target::Unassigned);
    assert_eq!(plan.groups.last().unwrap().target, Target::Unassigned);

    let home = entry(&plan, "home video.mp4").id;
    let plan = plan.move_entries(
        &[home],
        Target::New {
            name: "Family".into(),
            source: None,
        },
    );
    let states = fixture.run(&Batch::new(plan).unwrap());
    assert!(
        states
            .values()
            .all(|states| states.last().unwrap().starts_with("Done"))
    );

    let items = fixture.items();
    assert_eq!(
        fixture.owner(items[&format!("{a} from info")]).id(),
        existing.id()
    );
    let b = fixture.owner(items[&format!("From B [{OTHER_VIDEO}] from info")]);
    assert_eq!(
        (b.name.as_str(), b.sources()),
        ("Channel B", &[SourceId::youtube(CHANNEL_B)][..])
    );
    assert_eq!(fixture.owner(items["Also B"]).id(), b.id());
    let family = fixture.owner(items["home video"]);
    assert_eq!(
        (family.name.as_str(), family.sources()),
        ("Family", &[][..])
    );
}

#[test]
fn unreadable_picks_do_not_hide_other_entries_or_scan_archive_subfolders() {
    let fixture = Fixture::new();
    let dir = fixture.item_dir(fixture.catalog_item("Catalog", VIDEO));
    fs::write(dir.join("orphan.info.json"), "{}").unwrap();
    let missing = fixture.sources().join("missing.mp4");
    let plan = fixture.plan(&[&dir, &missing, &fixture.video()]);
    assert_eq!(plan.entries().count(), 2);
    assert!(plan.orphans.is_empty());
    assert_eq!(
        entry(&plan, "missing.mp4").verdict,
        Verdict::Unsupported {
            reason: Unsupported::Unreadable
        }
    );
}

#[test]
fn a_probe_that_disappears_after_discovery_fails_the_plan() {
    let fixture = Fixture::new();
    let tools = tempfile::tempdir().unwrap();
    for name in ["ffprobe", "ffmpeg"] {
        fs::write(
            tools
                .path()
                .join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
            [],
        )
        .unwrap();
    }
    let importer = Importer::new(MediaTool::find(tools.path().as_os_str()).unwrap());
    tools.close().unwrap();
    let result = importer.plan(&fixture.archive, &[fixture.video()], |_| {});
    assert!(matches!(result, Err(ImportError::MissingTool("ffprobe"))));
}
