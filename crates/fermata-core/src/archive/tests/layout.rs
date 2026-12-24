//! Readable names: where a first save moves an item, what keeps it in place, and what a person
//! can rename.

use super::*;

const VIDEO: &str = "a1B2c3D4e5F";
/// The folder that [`Fixture::cake`] gets at its first save.
const CAKE: &str = "undated Cake [a1B2c3D4e5F]";

impl Fixture {
    fn cake(&mut self) -> ItemId {
        self.add_item("Cake", Some(VIDEO))
    }

    fn save(&mut self, id: ItemId, media: &StagedMedia) -> Result<Saved> {
        (self.archive).update_item(id, Some(media), &[], &mut self.workspace, |_| {})
    }

    fn save_new(&mut self, id: ItemId, origin: Origin, payload: &str) -> Version {
        let staged = self.staged_from(origin, payload);
        indexed(self.save(id, &staged));
        staged.version()
    }

    fn info(&self, contents: &str) -> StagedAttachment {
        let info = Attachment {
            file: "info.json".into(),
            kind: AttachmentKind::Info,
            chat: None,
        };
        let staged = self.archive.stage_attachment(info).unwrap();
        fs::write(staged.path(), contents).unwrap();
        staged
    }

    /// The item's folder below its channel's.
    fn place(&self, id: ItemId) -> String {
        let catalog = self.archive.catalog();
        let channel = &catalog.channels[&self.channel].folder;
        let place = catalog.items[&id].folder.strip_prefix(channel).unwrap();
        place[1..].to_owned()
    }

    fn discard_first(&mut self, id: ItemId, first: &Version, second: &Version) -> Result<Saved> {
        let second = second.id;
        let workspace = &mut self.workspace;
        (self.archive).discard(id, &[first.id], Reason::Requested, workspace, |item| {
            assert!(item.set_representative(second));
        })
    }

    fn expire_trash(&mut self) {
        let later = Timestamp::now() + TRASH_KEPT + TRASH_KEPT;
        indexed(
            self.archive
                .delete_expired_trash(later, &mut self.workspace),
        );
    }
}

fn names_in(dir: &Path) -> Vec<String> {
    scan::file_names(dir).unwrap().into_iter().collect()
}

#[test]
fn an_item_leaves_the_catalog_with_its_first_media_and_never_moves_again() {
    let mut f = Fixture::new();
    let id = f.cake();
    assert_eq!(f.place(id), format!("catalog/{id}"));
    let [cover, info] = <[_; 2]>::try_from(f.attachments()).unwrap();
    indexed((f.archive).update_item(id, None, &[cover, info], &mut f.workspace, |_| {}));
    assert_eq!(f.place(id), format!("catalog/{id}"));

    let first = f.save_new(id, Origin::Download, "first");
    let placed = format!("videos/{CAKE}");
    assert_eq!(f.place(id), placed);
    assert_eq!(first.file_name(), format!("{CAKE}.mkv"));
    assert_eq!(f.workspace.items().unwrap(), f.archive.catalog().items);

    // Neither a later title and date, nor losing all media, changes a name.
    indexed(
        f.archive
            .update_item(id, None, &[], &mut f.workspace, |item| {
                item.title = "Another title".into();
                item.published = Some(Published::Day {
                    on: "2026-03-15".parse().unwrap(),
                });
                item.live = Some(Live::Provisional);
            }),
    );
    let second = f.save_new(id, Origin::Download, "second");
    assert_eq!(second.file_name(), "undated Cake (2) [a1B2c3D4e5F].mkv");
    let f = f.reopen();
    assert_eq!(f.place(id), placed);
    assert_eq!(f.archive.catalog().problems, []);
    let listed = names_in(&f.item_dir(id));
    for file in [
        "cover.jpg",
        "info.json",
        first.file_name(),
        second.file_name(),
    ] {
        assert!(
            listed.iter().any(|name| name == file),
            "{file} in {listed:?}"
        );
    }
}

#[test]
fn a_live_item_keeps_each_kind_of_version_under_its_own_name() {
    let mut f = Fixture::new();
    let id = f.cake();
    let mut names = Vec::new();
    for origin in [
        Origin::Recording,
        Origin::Recording,
        Origin::PostLive,
        Origin::Vod,
    ] {
        let staged = f.staged_from(origin, "payload");
        indexed(
            (f.archive).update_item(id, Some(&staged), &[], &mut f.workspace, |item| {
                item.live.get_or_insert(Live::Provisional);
            }),
        );
        names.push(staged.version().file_name().to_owned());
    }
    assert_eq!(f.place(id), format!("lives/{CAKE}"));
    assert_eq!(
        names,
        [
            "undated Cake (recording) [a1B2c3D4e5F].mkv",
            "undated Cake (recording 2) [a1B2c3D4e5F].mkv",
            "undated Cake (post-live) [a1B2c3D4e5F].mkv",
            "undated Cake [a1B2c3D4e5F].mkv",
        ]
    );
}

#[test]
fn info_json_and_the_channel_tabs_choose_the_folder_of_a_first_save() {
    let started = "2026-03-14T16:00:00Z".parse().unwrap();
    for (info, tab, start, shelf) in [
        ("{}", None, None, "videos"),
        ("{}", Some(Tab::Live), None, "lives"),
        ("{}", Some(Tab::Shorts), None, "shorts"),
        ("{}", None, Some(started), "lives"),
        (r#"{"media_type":"short"}"#, None, None, "shorts"),
        (r#"{"media_type":"livestream"}"#, None, None, "lives"),
        // A Premiere, which the Live tab lists while it airs.
        (
            r#"{"media_type":"video","live_status":"was_live"}"#,
            Some(Tab::Live),
            Some(started),
            "videos",
        ),
        // The channel page shows a video in the tab that lists it.
        (
            r#"{"media_type":"short"}"#,
            Some(Tab::Videos),
            None,
            "videos",
        ),
        (r#"{"live_status":"post_live"}"#, None, None, "lives"),
        (
            r#"{"live_status":"not_live"}"#,
            Some(Tab::Shorts),
            None,
            "shorts",
        ),
        ("damaged", Some(Tab::Live), None, "lives"),
    ] {
        let mut f = Fixture::new();
        let id = f.cake();
        if let Some(tab) = tab {
            indexed(
                (f.archive).update_channel(f.channel, &mut f.workspace, |channel| {
                    let source = SourceId::youtube("UC-creator");
                    channel.set_order(source, tab, vec![VIDEO.into()]);
                }),
            );
        }
        if let Some(at) = start {
            f.archive.keep_started(id, at, &mut f.workspace).unwrap();
        }
        let media = f.staged("payload");
        let info_json = f.info(info);
        let workspace = &mut f.workspace;
        indexed((f.archive).update_item(id, Some(&media), &[info_json], workspace, |_| {}));
        let date = if start.is_some() {
            "2026-03-15"
        } else {
            "undated"
        };
        let expected = format!("{shelf}/{date} Cake [{VIDEO}]");
        assert_eq!(f.place(id), expected, "{info} {tab:?}");
    }
}

#[test]
fn an_item_created_with_media_starts_in_its_named_folder() {
    let mut f = Fixture::new();
    let item = Item::new("Cake", None);
    let media = f.staged_from(Origin::Import, "payload");
    let workspace = &mut f.workspace;
    indexed((f.archive).create_item(f.channel, &item, Some(&media), &[], workspace));
    let tag = &item.id().to_string()[..8];
    assert_eq!(f.place(item.id()), format!("videos/undated Cake [{tag}]"));
    assert_eq!(names_in(&f.channel_dir()), ["channel.json", "videos"]);
}

#[test]
fn a_first_save_stopped_after_its_move_leaves_a_correct_item() {
    let mut f = Fixture::new();
    let id = f.cake();
    let media = f.staged("payload");
    f.archive.interrupt = Some(Step::Placed);
    assert!(f.save(id, &media).is_err());
    let mut f = f.reopen();
    assert_eq!(f.place(id), format!("videos/{CAKE}"));
    assert_eq!(f.archive.catalog().problems, []);
    assert!(f.archive.catalog().items[&id].record.versions().is_empty());
    indexed(f.save(id, &media));
    assert_eq!(media.version().file_name(), format!("{CAKE}.mkv"));
    assert_eq!(f.archive.catalog().items[&id].missing, []);
}

#[test]
fn a_retry_in_the_same_process_updates_a_stale_index_after_a_move() {
    let mut f = Fixture::new();
    let id = f.cake();
    let media = f.staged("payload");
    f.archive.interrupt = Some(Step::Placed);
    assert!(f.save(id, &media).is_err());
    f.archive.interrupt = None;
    // Any save brings the moved folder into the index.
    f.add_item("Another", None);
    assert_eq!(f.workspace.items().unwrap(), f.archive.catalog().items);
}

/// Windows refuses to rename a folder while a program has a file in it open.
#[cfg(windows)]
#[test]
fn a_refused_move_waits_for_the_next_opening_and_keeps_its_kind() {
    let mut f = Fixture::new();
    let id = f.cake();
    let media = f.staged("short");
    let info = f.info(r#"{"media_type":"short"}"#);

    let open = File::create(f.item_dir(id).join("notes.txt")).unwrap();
    indexed((f.archive).update_item(id, Some(&media), &[info], &mut f.workspace, |_| {}));
    assert_eq!(f.place(id), format!("catalog/{id}"));
    assert_eq!(media.version().file_name(), format!("{CAKE}.mkv"));

    let f = f.reopen();
    assert_eq!(f.place(id), format!("catalog/{id}"));
    assert_eq!(f.archive.catalog().problems, []);
    drop(open);
    let f = f.reopen();
    assert_eq!(f.place(id), format!("shorts/{CAKE}"));
    assert_eq!(f.archive.catalog().problems, []);
    assert_eq!(f.archive.catalog().items[&id].missing, []);
}

#[test]
fn a_channel_that_cannot_take_a_named_folder_keeps_the_item_by_id_and_opens() {
    let mut f = Fixture::new();
    let id = f.cake();
    let videos = f.channel_dir().join("videos");
    fs::write(&videos, "a person's file").unwrap();
    f.save_new(id, Origin::Download, "payload");
    let f = f.reopen();
    assert_eq!(f.place(id), format!("catalog/{id}"));
    assert_eq!(f.archive.catalog().items[&id].missing, []);
    fs::remove_file(&videos).unwrap();
    assert_eq!(f.reopen().place(id), format!("videos/{CAKE}"));
}

/// The recorder and the realtime chat each hold a pin, and either can end first.
#[test]
fn a_folder_stays_until_every_pin_on_it_is_dropped() {
    let mut f = Fixture::new();
    let id = f.cake();
    let (folder, recorder) = f.archive.pin_folder(id).unwrap();
    let (_, chat) = f.archive.pin_folder(id).unwrap();
    drop(chat);
    f.save_new(id, Origin::Import, "imported");
    assert_eq!(f.item_dir(id), folder);
    drop(recorder);
    let f = f.reopen();
    assert_eq!(f.place(id), format!("videos/{CAKE}"));
}

#[test]
fn a_name_that_is_taken_gets_a_number_unless_its_folder_is_empty() {
    let mut f = Fixture::new();
    let id = f.cake();
    let videos = f.channel_dir().join("videos");
    // An import that stopped right after it made its folder left this one.
    fs::create_dir_all(videos.join(CAKE)).unwrap();
    f.save_new(id, Origin::Download, "payload");
    assert_eq!(f.place(id), format!("videos/{CAKE}"));

    let mut f = Fixture::new();
    let id = f.cake();
    let theirs = f.channel_dir().join("videos").join(CAKE.to_uppercase());
    fs::create_dir_all(&theirs).unwrap();
    fs::write(theirs.join("mine.txt"), "x").unwrap();
    f.save_new(id, Origin::Download, "payload");
    assert_eq!(f.place(id), format!("videos/{CAKE} (2)"));
}

/// The first save fails before its file moves, and another save takes the name meanwhile.
#[cfg(windows)]
#[test]
fn a_retry_takes_another_name_after_another_save() {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ: u32 = 1;
    let mut f = Fixture::new();
    let id = f.cake();
    let (one, two) = (f.staged("one"), f.staged("two"));
    let held = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(one.path())
        .unwrap();
    assert!(f.save(id, &one).is_err());
    indexed(f.save(id, &two));
    drop(held);
    indexed(f.save(id, &one));
    let read = |media: &StagedMedia| {
        let file = f.item_dir(id).join(media.version().file_name());
        fs::read_to_string(file).unwrap()
    };
    assert_eq!([read(&one), read(&two)], ["one", "two"]);
    assert_eq!(two.version().file_name(), format!("{CAKE}.mkv"));
}

#[test]
fn a_person_can_rename_and_move_every_folder_that_holds_items() {
    let mut f = Fixture::new();
    let saved = f.cake();
    f.save_new(saved, Origin::Download, "payload");
    let listed = f.add_item("Listed", Some("b1B2c3D4e5F"));
    let renamed = f.add_item("Renamed", Some("c1B2c3D4e5F"));
    let dir = f.channel_dir();
    fs::rename(f.item_dir(renamed), dir.join("catalog/Mine")).unwrap();
    fs::rename(dir.join("catalog"), dir.join("Not saved")).unwrap();
    fs::create_dir(dir.join("Best")).unwrap();
    fs::rename(f.item_dir(saved), dir.join("Best/Cake")).unwrap();

    let mut f = f.reopen();
    assert_eq!(f.archive.catalog().problems, []);
    assert_eq!(f.place(saved), "Best/Cake");
    let more = f.save_new(saved, Origin::Download, "more");
    assert_eq!(more.file_name(), "Cake.mkv");
    f.save_new(listed, Origin::Download, "payload");
    assert_eq!(f.place(listed), "videos/undated Listed [b1B2c3D4e5F]");
    let named = f.save_new(renamed, Origin::Download, "payload");
    assert_eq!(f.place(renamed), "Not saved/Mine");
    assert_eq!(named.file_name(), "Mine.mkv");
    assert_eq!(f.reopen().archive.catalog().problems, []);
}

#[test]
fn folders_beside_the_items_hold_none() {
    let mut f = Fixture::new();
    let id = f.cake();
    indexed(
        (f.archive).update_channel(f.channel, &mut f.workspace, |channel| {
            channel.name = "Renamed".into();
        }),
    );
    let dir = f.channel_dir();
    fs::create_dir(dir.join("history/images")).unwrap();
    fs::create_dir_all(dir.join("chat-pictures/emoji")).unwrap();
    fs::create_dir_all(dir.join("videos/Not an item")).unwrap();
    let f = f.reopen();
    assert!(f.archive.catalog().items.contains_key(&id));
    let problems = &f.archive.catalog().problems;
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, ProblemKind::MissingRecord);
    assert!(problems[0].folders[0].ends_with("/videos/Not an item"));
}

/// Nothing tells whether a file that has the name of a discarded one is that file.
#[test]
fn the_trash_never_deletes_another_file_under_a_discarded_name() {
    let mut f = Fixture::new();
    let id = f.cake();
    let first = f.save_new(id, Origin::Download, "first");
    let second = f.save_new(id, Origin::Download, "second");
    indexed(f.discard_first(id, &first, &second));
    let dir = f.item_dir(id);
    // A file of the person's own, while `trash/` holds the discarded one.
    let mine = dir.join(first.file_name());
    fs::write(&mine, "mine").unwrap();
    let mut f = f.reopen();
    let unlisted = ProblemKind::UnlistedMedia(first.file_name().to_owned());
    assert_eq!(f.archive.catalog().problems[0].kind, unlisted);
    let restored = f.archive.restore(id, first.id, &mut f.workspace);
    assert!(matches!(restored, Err(Error::Changed(_))), "{restored:?}");
    f.expire_trash();
    assert_eq!(fs::read_to_string(&mine).unwrap(), "mine");
    assert_eq!(file_count(&f.archive.root().join("trash")), 0);

    // The kept version, renamed to the discarded name after an interrupted discard.
    let mut f = Fixture::new();
    let id = f.cake();
    let first = f.save_new(id, Origin::Download, "first");
    let second = f.save_new(id, Origin::Download, "second");
    f.archive.interrupt = Some(Step::RecordPublished);
    assert!(f.discard_first(id, &first, &second).is_err());
    let dir = f.item_dir(id);
    fs::rename(dir.join(second.file_name()), dir.join(first.file_name())).unwrap();
    let mut f = f.reopen();
    assert_eq!(f.archive.catalog().trash, []);
    // Promotion repeats a discard that an interruption cut short.
    indexed(f.discard_first(id, &first, &second));
    f.expire_trash();
    let kept = fs::read_to_string(dir.join(first.file_name()));
    assert_eq!(kept.unwrap(), "second");
}

/// The trash list follows an item that the opening moved.
#[cfg(windows)]
#[test]
fn a_discard_left_behind_moves_with_its_item_and_is_deleted_there() {
    let mut f = Fixture::new();
    let id = f.cake();
    let open = File::create(f.item_dir(id).join("notes.txt")).unwrap();
    let first = f.save_new(id, Origin::Download, "first");
    let media = f.staged("second");
    drop(open);
    // Another version keeps the folder where it is, since only the first save moves it.
    indexed(f.save(id, &media));
    assert_eq!(f.place(id), format!("catalog/{id}"));
    f.archive.interrupt = Some(Step::RecordPublished);
    assert!(f.discard_first(id, &first, &media.version()).is_err());

    let mut f = f.reopen();
    assert_eq!(f.place(id), format!("videos/{CAKE}"));
    let path = f.archive.catalog().trash[0].path.clone();
    let file = f.archive.root().join(&path);
    assert_eq!(fs::read_to_string(&file).unwrap(), "first");
    indexed(f.archive.delete_trash(&[path], &mut f.workspace));
    assert!(!file.exists());
    assert_eq!(f.archive.catalog().items[&id].record.trash(), []);
}

impl Fixture {
    /// An item that a pin kept under its ID while its first media was saved, then freed.
    fn waiting(&mut self, title: &str, source: &str) -> ItemId {
        let id = self.add_item(title, Some(source));
        let (_, pin) = self.archive.pin_folder(id).unwrap();
        self.save_new(id, Origin::Download, title);
        drop(pin);
        assert_eq!(self.place(id), format!("catalog/{id}"));
        id
    }
}

#[test]
fn moving_waiting_items_leaves_the_catalog_that_a_scan_finds() {
    let mut f = Fixture::new();
    let first = f.waiting("Cake", VIDEO);
    let second = f.waiting("Pie", "pie");
    let earlier = f.staged("another");
    let discarded = f.archive.catalog().items[&second].record.versions()[0].clone();
    let (_, pin) = f.archive.pin_folder(second).unwrap();
    indexed(f.save(second, &earlier));
    f.archive.interrupt = Some(Step::RecordPublished);
    let result = f.discard_first(second, &discarded, &earlier.version());
    assert!(result.is_err());
    f.archive.interrupt = None;
    drop(pin);
    // Findings at the folder and below it, and one that names two items.
    fs::write(f.item_dir(first).join("stray.mkv"), "x").unwrap();
    fs::write(f.item_dir(first).join("user.json"), "{").unwrap();
    let mut copy = serde_json::to_value(&f.archive.catalog().items[&first].record).unwrap();
    copy["id"] = serde_json::json!("6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11");
    let other = f.channel_dir().join("catalog/other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("item.json"), copy.to_string()).unwrap();
    f.archive.rescan().unwrap();
    assert!(f.archive.catalog().problems.len() >= 4);
    assert_eq!(f.archive.catalog().trash.len(), 1);

    // Only a scan would report this one.
    let unseen = f.channel_dir().join("catalog/unseen");
    fs::create_dir(&unseen).unwrap();
    f.archive.place_saved().unwrap();
    fs::remove_dir(&unseen).unwrap();
    assert_eq!(f.place(first), format!("videos/{CAKE}"));
    let scanned = scan::scan(f.archive.root(), &BTreeMap::new()).unwrap();
    assert_eq!(*f.archive.catalog(), scanned);
}

/// Each of these changes what a scan finds beyond the folder's name.
#[test]
fn a_move_that_changes_other_findings_scans_again() {
    type Prepare = fn(&Fixture);
    let cases: [Prepare; 3] = [
        // The move replaces a folder that the scan reported as one without a record.
        |f| fs::create_dir_all(f.channel_dir().join("videos").join(CAKE)).unwrap(),
        // The kind's folder is there under a name that only the case tells apart.
        |f| fs::create_dir(f.channel_dir().join("Videos")).unwrap(),
        // The trash is unreadable during the scan alone.
        |f| fs::write(f.archive.root().join("trash"), "x").unwrap(),
    ];
    for (number, prepare) in cases.into_iter().enumerate() {
        let mut f = Fixture::new();
        f.waiting("Cake", VIDEO);
        prepare(&f);
        f.archive.rescan().unwrap();
        if number == 2 {
            assert_eq!(f.archive.catalog().problems.len(), 1);
            fs::remove_file(f.archive.root().join("trash")).unwrap();
        }
        f.archive.place_saved().unwrap();
        let scanned = scan::scan(f.archive.root(), &BTreeMap::new()).unwrap();
        assert_eq!(*f.archive.catalog(), scanned, "{number}");
        assert_eq!(scanned.problems, [], "{number}");
    }
}

#[test]
fn a_record_names_each_file_once_with_the_extension_of_its_kind() {
    let mut f = Fixture::new();
    let id = f.cake();
    f.save_new(id, Origin::Download, "first");
    f.save_new(id, Origin::Download, "second");
    let record = fs::read_to_string(f.item_dir(id).join("item.json")).unwrap();
    assert!(parse::<Item>(record.as_bytes()).is_ok());
    let listed = "\"undated Cake (2) [a1B2c3D4e5F].mkv\"";
    assert!(record.contains(listed));
    for name in [
        format!("{}.mkv", CAKE.to_uppercase()),
        "a.mka".into(),
        ".mkv".into(),
        "../a.mkv".into(),
        "a:b.mkv".into(),
        "mkv".into(),
    ] {
        let changed = record.replacen(listed, &format!("\"{name}\""), 1);
        assert!(parse::<Item>(changed.as_bytes()).is_err(), "{name}");
    }
}

#[test]
fn an_archive_of_another_format_is_refused_untouched() {
    let Fixture {
        dir: _dir,
        archive,
        workspace,
        ..
    } = Fixture::new();
    let marker = archive.root().join("archive.json");
    let root = archive.root().to_owned();
    drop((archive, workspace));
    let current = fs::read_to_string(&marker).unwrap();
    assert!(current.contains("\"format\": 2"));
    for other in ["1", "3"] {
        let text = current.replace("\"format\": 2", &format!("\"format\": {other}"));
        fs::write(&marker, &text).unwrap();
        let opened = Archive::open(&root).map(|_| ());
        let Err(Error::InvalidRecord { source, .. }) = opened else {
            panic!("{opened:?}");
        };
        let said = match other {
            "1" => RecordError::UnknownFormat(1),
            _ => RecordError::Newer(3),
        };
        assert_eq!(source.to_string(), said.to_string());
        assert_eq!(fs::read_to_string(&marker).unwrap(), text);
    }
}

/// Windows opens a file whatever the case of its name.
#[cfg(windows)]
#[test]
fn a_file_renamed_only_in_case_is_not_missing() {
    let mut f = Fixture::new();
    let id = f.cake();
    let media = f.staged("payload");
    indexed(f.save(id, &media));
    let folder = f.archive.item_folder(id).unwrap();
    let name = media.version().file_name().to_owned();
    let shouted = name.to_uppercase().replace(".MKV", ".mkv");
    fs::rename(folder.join(&name), folder.join(shouted)).unwrap();
    let f = f.reopen();
    assert!(f.archive.catalog().items[&id].missing.is_empty());
    assert_eq!(f.archive.catalog().problems, []);
}
