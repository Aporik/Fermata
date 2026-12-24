use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use super::*;

mod avatar;
mod chat_pictures;
mod clock;
mod downloads;
mod item_folders;
mod item_folders_walk;
mod layout;
mod music;
mod post_order;
mod records;
pub(super) mod same_catalog;
mod staging;
mod summary;
mod transcript;
mod trash;
mod user;

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    channel: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        indexed(archive.create_channel(&channel, &mut workspace));
        Self {
            dir,
            archive,
            workspace,
            channel: channel.id(),
        }
    }

    fn add_item(&mut self, title: &str, source: Option<&str>) -> ItemId {
        let item = Item::new(title, source.map(SourceId::youtube));
        indexed(
            self.archive
                .create_item(self.channel, &item, None, &[], &mut self.workspace),
        );
        item.id()
    }

    fn staged(&self, payload: &str) -> StagedMedia {
        self.staged_from(Origin::Download, payload)
    }

    fn staged_from(&self, origin: Origin, payload: &str) -> StagedMedia {
        let staged = self.archive.stage_media(MediaKind::Video, origin).unwrap();
        fs::write(staged.path(), payload).unwrap();
        staged
    }

    /// A thumbnail and an info file, named after their contents.
    fn attachments(&self) -> Vec<StagedAttachment> {
        [
            ("cover.jpg", AttachmentKind::Thumbnail),
            ("info.json", AttachmentKind::Info),
        ]
        .into_iter()
        .map(|(file, kind)| {
            let attachment = Attachment {
                file: file.into(),
                kind,
                chat: None,
            };
            let staged = self.archive.stage_attachment(attachment).unwrap();
            fs::write(staged.path(), file).unwrap();
            staged
        })
        .collect()
    }

    fn item_dir(&self, id: ItemId) -> PathBuf {
        self.archive
            .root()
            .join(&self.archive.catalog().items[&id].folder)
    }

    fn channel_dir(&self) -> PathBuf {
        self.archive
            .root()
            .join(&self.archive.catalog().channels[&self.channel].folder)
    }

    fn reopen(self) -> Self {
        let Self {
            dir,
            archive,
            workspace,
            channel,
        } = self;
        let root = archive.root().to_owned();
        drop(archive);
        Self {
            dir,
            archive: Archive::open(root).unwrap(),
            workspace,
            channel,
        }
    }
}

fn indexed(result: Result<Saved>) {
    assert!(matches!(result, Ok(Saved::Indexed)), "{result:?}");
}

/// Each listed attachment holds its own name, as [`Fixture::attachments`] wrote it.
fn assert_attachments(dir: &Path, item: &Item, staged: &[StagedAttachment]) {
    let listed: Vec<_> = staged.iter().map(|s| s.attachment().clone()).collect();
    assert_eq!(item.attachments(), listed);
    for attachment in &listed {
        let contents = fs::read_to_string(dir.join(&attachment.file)).unwrap();
        assert_eq!(contents, attachment.file);
    }
}

fn file_count(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, Iterator::count)
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn an_interrupted_update_leaves_one_complete_record_and_can_be_retried() {
    for step in [
        Step::Media,
        Step::Attachment,
        Step::RevisionWritten,
        Step::RevisionPublished,
        Step::RecordWritten,
        Step::RecordPublished,
    ] {
        let mut fixture = Fixture::new();
        let id = fixture.add_item("old", Some("video"));
        let old_bytes = fs::read(fixture.item_dir(id).join("item.json")).unwrap();
        let media = fixture.staged("payload");
        let attachments = fixture.attachments();
        let update = |fixture: &mut Fixture| {
            let workspace = &mut fixture.workspace;
            fixture
                .archive
                .update_item(id, Some(&media), &attachments, workspace, |item| {
                    item.title = "new".into();
                })
        };

        fixture.archive.interrupt = Some(step);
        let result = update(&mut fixture);
        assert!(result.is_err(), "{step:?}");
        assert_eq!(fixture.workspace.items().unwrap()[&id].record.title, "old");

        let mut fixture = fixture.reopen();
        let committed = step == Step::RecordPublished;
        let item = &fixture.archive.catalog().items[&id];
        assert_eq!(item.record.title, if committed { "new" } else { "old" });
        assert_eq!(item.record.versions().len(), usize::from(committed));
        let unlisted = ProblemKind::UnlistedMedia(media.version().file_name().to_owned());
        let problems = &fixture.archive.catalog().problems;
        assert_eq!(
            problems.iter().any(|problem| problem.kind == unlisted),
            !committed
        );
        assert_eq!(problems.len(), usize::from(!committed), "{step:?}");

        fixture.archive.interrupt = None;
        indexed(update(&mut fixture));
        let fixture = fixture.reopen();
        let dir = fixture.item_dir(id);
        let item = &fixture.archive.catalog().items[&id];
        assert_eq!(item.record.title, "new");
        assert_attachments(&dir, &item.record, &attachments);
        assert_eq!(item.record.versions(), [media.version().clone()]);
        assert_eq!(item.record.representative(), Some(&media.version()));
        assert_eq!(fixture.archive.catalog().problems, []);
        assert_eq!(
            fs::read_to_string(dir.join(media.version().file_name())).unwrap(),
            "payload"
        );
        assert_eq!(file_count(&dir.join("history")), 1, "{step:?}");
        assert_eq!(
            fs::read(dir.join("history/000001.json")).unwrap(),
            old_bytes
        );
    }
}

#[test]
fn an_interrupted_creation_keeps_other_items_and_can_be_retried() {
    for step in [
        Step::Folder,
        Step::Media,
        Step::Attachment,
        Step::RecordWritten,
        Step::RecordPublished,
    ] {
        let mut fixture = Fixture::new();
        let earlier = fixture.add_item("earlier", None);
        let media = fixture.staged("payload");
        let attachments = fixture.attachments();
        let item = Item::new("new", Some(SourceId::youtube("video")));
        let create = |fixture: &mut Fixture| {
            let (owner, workspace) = (fixture.channel, &mut fixture.workspace);
            fixture
                .archive
                .create_item(owner, &item, Some(&media), &attachments, workspace)
        };

        fixture.archive.interrupt = Some(step);
        assert!(create(&mut fixture).is_err(), "{step:?}");
        fixture.archive.interrupt = None;

        let scanned = scan::scan(fixture.archive.root(), &BTreeMap::new()).unwrap();
        assert!(scanned.items.contains_key(&earlier));
        if step == Step::RecordPublished {
            assert_eq!(scanned.items[&item.id()].record.title, "new");
            assert_eq!(scanned.problems, []);
        } else {
            assert!(!scanned.items.contains_key(&item.id()));
            assert_eq!(scanned.problems.len(), 1);
            assert_eq!(scanned.problems[0].kind, ProblemKind::MissingRecord);
        }

        indexed(create(&mut fixture));
        let fixture = fixture.reopen();
        assert_eq!(fixture.archive.catalog().items.len(), 2);
        assert_eq!(fixture.archive.catalog().problems, []);
        let saved = &fixture.archive.catalog().items[&item.id()].record;
        assert_eq!(saved.versions(), [media.version().clone()]);
        assert_attachments(&fixture.item_dir(item.id()), saved, &attachments);
        assert_eq!(file_count(&fixture.archive.root().join("staging")), 0);
    }
}

#[test]
fn attachments_never_replace_records_media_or_other_files() {
    let mut fixture = Fixture::new();
    for name in [
        "",
        "item.json",
        "item.json.tmp",
        "ITEM.JSON",
        "Channel.json",
        "ARCHIVE.JSON",
        "History",
        "a.TMP",
        "a.MKV",
        "a.Mka",
        "history",
        "a/b.jpg",
        r"a\b.jpg",
        "..",
        ".hidden",
        "cover.jpg.",
        "x.mkv",
        "x.mka",
        "c:d.jpg",
    ] {
        let attachment = Attachment {
            file: name.into(),
            kind: AttachmentKind::Thumbnail,
            chat: None,
        };
        assert!(
            matches!(
                fixture.archive.stage_attachment(attachment),
                Err(Error::AttachmentName(_))
            ),
            "{name:?}"
        );
    }

    let id = fixture.add_item("item", None);
    let stray = fixture.item_dir(id).join("cover.jpg");
    fs::write(&stray, "someone else's").unwrap();
    let [cover, _] = <[_; 2]>::try_from(fixture.attachments()).unwrap();
    let result = fixture
        .archive
        .update_item(id, None, &[cover], &mut fixture.workspace, |_| {});
    assert!(matches!(result, Err(Error::Changed(_))), "{result:?}");
    assert_eq!(fs::read_to_string(&stray).unwrap(), "someone else's");

    let item = fixture.item_dir(id).join("item.json");
    let listed = fs::read_to_string(&item).unwrap().replacen(
        "\"title\"",
        r#""attachments":[{"file":"a.jpg","kind":"thumbnail"},{"file":"A.JPG","kind":"info"}],"title""#,
        1,
    );
    assert!(matches!(
        parse::<Item>(listed.as_bytes()),
        Err(RecordError::Attachments)
    ));
    let missing = listed.replace(r#",{"file":"A.JPG","kind":"info"}"#, "");
    fs::write(&item, missing).unwrap();
    fixture.archive.rescan().unwrap();
    assert_eq!(
        fixture.archive.catalog().problems[0].kind,
        ProblemKind::MissingAttachment("a.jpg".into())
    );
}

#[test]
fn an_interrupted_channel_creation_can_be_retried() {
    for step in [Step::Folder, Step::RecordWritten, Step::RecordPublished] {
        let mut fixture = Fixture::new();
        let channel = Channel::new("Second", vec![]);
        fixture.archive.interrupt = Some(step);
        assert!(
            fixture
                .archive
                .create_channel(&channel, &mut fixture.workspace)
                .is_err()
        );
        fixture.archive.interrupt = None;
        indexed(
            fixture
                .archive
                .create_channel(&channel, &mut fixture.workspace),
        );
        let fixture = fixture.reopen();
        assert_eq!(fixture.archive.catalog().channels.len(), 2);
        assert_eq!(fixture.archive.catalog().problems, []);
    }
}

#[test]
fn a_channel_folder_shows_its_name() {
    let long = "가".repeat(100);
    for (name, shown) in [
        ("노래 채널", Some("노래 채널")),
        (r"a/b\..\c: live?", Some("a／b＼..＼c： live？")),
        ("../escape", Some("..／escape")),
        ("NUL.txt", Some("NUL_.txt")),
        ("  \t ", None),
        (long.as_str(), Some(&*"가".repeat(40))),
    ] {
        let mut fixture = Fixture::new();
        let channel = Channel::new(name, vec![]);
        let id = channel.id();
        indexed(
            fixture
                .archive
                .create_channel(&channel, &mut fixture.workspace),
        );
        let fixture = fixture.reopen();
        let entry = &fixture.archive.catalog().channels[&id];
        let tag = format!("[{}]", &id.to_string()[..8]);
        let shown = shown.unwrap_or(&tag);
        assert_eq!(entry.folder, format!("channels/{shown}"));
        assert_eq!(entry.record.name, name);
        assert_eq!(fixture.archive.catalog().problems, []);
    }
}

#[test]
fn a_partly_written_temporary_file_is_not_a_record() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("old", None);
    let dir = fixture.item_dir(id);
    fs::create_dir(dir.join("history")).unwrap();
    fs::write(dir.join("item.json.tmp"), "{\"format\":1,").unwrap();
    fs::write(dir.join("history/revision.tmp"), "{").unwrap();

    let mut fixture = fixture.reopen();
    assert_eq!(fixture.archive.catalog().items[&id].record.title, "old");
    assert_eq!(fixture.archive.catalog().problems, []);
    for title in ["second", "third"] {
        indexed(
            fixture
                .archive
                .update_item(id, None, &[], &mut fixture.workspace, |item| {
                    item.title = title.into();
                }),
        );
    }
    let revision = |number: u32| {
        let bytes = fs::read(dir.join(format!("history/{number:06}.json"))).unwrap();
        parse::<Item>(&bytes).unwrap().title
    };
    assert_eq!([revision(1), revision(2)], ["old", "second"]);
}

#[test]
fn a_failed_save_differs_from_a_stale_index() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("old", None);
    let obstacle = fixture.item_dir(id).join("item.json.tmp");
    let rename = |fixture: &mut Fixture, title: &str| {
        fixture
            .archive
            .update_item(id, None, &[], &mut fixture.workspace, |item| {
                item.title = title.into();
            })
    };

    fs::create_dir(&obstacle).unwrap();
    assert!(matches!(
        rename(&mut fixture, "lost"),
        Err(Error::Io { .. })
    ));
    let on_disk = |fixture: &Fixture| {
        scan::scan(fixture.archive.root(), &BTreeMap::new())
            .unwrap()
            .items[&id]
            .record
            .title
            .clone()
    };
    assert_eq!(on_disk(&fixture), "old");
    fs::remove_dir(&obstacle).unwrap();

    let blocker = rusqlite::Connection::open(fixture.dir.path().join("workspace.db")).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    fixture.workspace.fail_fast_when_blocked();
    assert!(matches!(
        rename(&mut fixture, "saved"),
        Ok(Saved::IndexStale(index::Error::Database(_)))
    ));
    assert_eq!(on_disk(&fixture), "saved");
    assert_eq!(fixture.workspace.items().unwrap()[&id].record.title, "old");
    blocker.execute_batch("ROLLBACK").unwrap();

    let other = fixture.add_item("other", None);
    let rows = fixture.workspace.items().unwrap();
    assert_eq!(rows[&id].record.title, "saved");
    assert!(rows.contains_key(&other));
}

#[test]
fn a_disconnected_archive_browses_its_index_and_writes_once_reconnected() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("kept", Some("video"));
    let root = fixture.archive.root().to_owned();
    let items = fixture.archive.catalog().items.clone();
    let channels = fixture.archive.catalog().channels.clone();
    drop(fixture.archive);
    // The drive is unplugged.
    let away = fixture.dir.path().join("away");
    fs::rename(&root, &away).unwrap();

    let mut archive = Archive::disconnected(&root, &fixture.workspace)
        .unwrap()
        .unwrap();
    let mut workspace = Mutex::new(fixture.workspace);
    assert!(!archive.is_connected());
    assert_eq!(archive.catalog().items, items);
    assert_eq!(archive.catalog().channels, channels);
    assert_eq!(
        archive
            .catalog()
            .item_by_source(&SourceId::youtube("video")),
        Some(id)
    );
    let rename = |archive: &mut Archive, workspace: &mut Workspace| {
        archive.update_item(id, None, &[], workspace, |item| item.title = "new".into())
    };
    assert!(matches!(
        rename(&mut archive, workspace.get_mut().unwrap()),
        Err(Error::Disconnected(_))
    ));
    assert_eq!(
        archive.check_connection(&workspace).unwrap(),
        Connection::Gone
    );

    // Plugged in again, possibly with changes made elsewhere.
    fs::rename(&away, &root).unwrap();
    assert!(matches!(
        rename(&mut archive, workspace.get_mut().unwrap()),
        Err(Error::Disconnected(_))
    ));
    assert_eq!(
        archive.check_connection(&workspace).unwrap(),
        Connection::Returned
    );
    assert!(archive.is_connected());
    assert!(matches!(Archive::open(&root), Err(Error::InUse(_))));
    indexed(rename(&mut archive, workspace.get_mut().unwrap()));
    let items = workspace.get_mut().unwrap().items().unwrap();
    assert_eq!(items[&id].record.title, "new");

    // Another Archive takes the path, so the lock goes.
    let marker = root.join(Marker::FILE);
    let bytes = fs::read(&marker).unwrap();
    fs::write(&marker, serialize(&Marker::new())).unwrap();
    assert_eq!(
        archive.check_connection(&workspace).unwrap(),
        Connection::Gone
    );
    assert!(!archive.is_connected());
    fs::write(&marker, bytes).unwrap();
    assert_eq!(
        archive.check_connection(&workspace).unwrap(),
        Connection::Returned
    );
    assert_eq!(
        archive.check_connection(&workspace).unwrap(),
        Connection::Here
    );
}

#[test]
fn one_instance_holds_the_archive() {
    let fixture = Fixture::new();
    let root = fixture.archive.root().to_owned();
    assert!(matches!(Archive::open(&root), Err(Error::InUse(_))));
    drop(fixture.archive);
    let first = Archive::open(&root).unwrap();
    assert!(matches!(Archive::open(&root), Err(Error::InUse(_))));
    drop(first);
}

#[test]
fn creation_resumes_but_never_reuses_a_folder_with_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    fs::create_dir_all(root.join("channels")).unwrap();
    fs::write(root.join("fermata.lock"), "").unwrap();
    fs::write(root.join("archive.json.tmp"), "{").unwrap();
    drop(Archive::create(&root).unwrap());
    assert!(matches!(Archive::create(&root), Err(Error::NotEmpty(_))));

    let photos = dir.path().join("photos");
    fs::create_dir(&photos).unwrap();
    fs::write(photos.join("family.jpg"), "photo").unwrap();
    assert!(matches!(Archive::create(&photos), Err(Error::NotEmpty(_))));
    assert_eq!(file_count(&photos), 1);

    let disconnected = dir.path().join("disconnected/archive");
    assert!(Archive::create(&disconnected).is_err());
    assert!(!dir.path().join("disconnected").exists());
}

#[test]
fn an_absent_root_is_not_an_empty_archive() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("kept", None);
    let root = fixture.archive.root().to_owned();

    let absent = fixture.dir.path().join("absent");
    assert!(matches!(Archive::open(&absent), Err(Error::Io { .. })));
    assert!(!absent.exists());
    assert!(matches!(
        Archive::open(fixture.dir.path()),
        Err(Error::NotAnArchive(_))
    ));
    assert!(!fixture.dir.path().join("fermata.lock").exists());

    let channels = root.join("channels");
    let hidden = root.join("hidden");
    fs::rename(&channels, &hidden).unwrap();
    assert!(fixture.archive.rescan().is_err());
    assert!(fixture.archive.catalog().items.contains_key(&id));
    fs::rename(&hidden, &channels).unwrap();

    fs::remove_file(root.join("archive.json")).unwrap();
    assert!(fixture.archive.rescan().is_err());
    assert!(
        fixture
            .archive
            .stage_media(MediaKind::Video, Origin::Download)
            .is_err()
    );
    assert!(!root.join("staging").exists());
    assert!(fixture.archive.catalog().items.contains_key(&id));

    fs::write(root.join("archive.json"), serialize(&Marker::new())).unwrap();
    assert!(matches!(fixture.archive.rescan(), Err(Error::Changed(_))));
    let channel = Channel::new("Wrong Archive", vec![]);
    assert!(
        fixture
            .archive
            .create_channel(&channel, &mut fixture.workspace)
            .is_err()
    );
    assert_eq!(file_count(&channels), 1);
}

#[test]
fn an_invalid_channel_record_leaves_its_items_unowned() {
    for (contents, invalid) in [
        (None, false),
        (Some("{"), true),
        (
            Some(r#"{"format":2,"id":"6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11","name":"Future"}"#),
            true,
        ),
    ] {
        let mut fixture = Fixture::new();
        fixture.add_item("stray", Some("video"));
        let record = fixture.channel_dir().join("channel.json");
        match contents {
            None => fs::remove_file(&record).unwrap(),
            Some(contents) => fs::write(&record, contents).unwrap(),
        }
        let other = Channel::new("Other", vec![]);

        fixture.archive.rescan().unwrap();
        let catalog = fixture.archive.catalog();
        assert!(catalog.channels.is_empty() && catalog.items.is_empty());
        assert_eq!(catalog.problems.len(), 1);
        assert_eq!(
            matches!(catalog.problems[0].kind, ProblemKind::InvalidRecord(_)),
            invalid
        );
        assert_eq!(catalog.problems[0].folders, ["channels/Creator"]);

        indexed(
            fixture
                .archive
                .create_channel(&other, &mut fixture.workspace),
        );
        let again = Item::new("again", Some(SourceId::youtube("video")));
        assert!(matches!(
            fixture
                .archive
                .create_item(other.id(), &again, None, &[], &mut fixture.workspace),
            Err(Error::ItemExists(_))
        ));
    }
}

#[test]
fn ambiguous_identities_are_reported_and_never_overwritten() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("original", Some("video"));
    let original = fixture.item_dir(id);
    let copy = original.with_file_name("copy");
    copy_tree(&original, &copy);

    let mut fixture = fixture.reopen();
    let problem = &fixture.archive.catalog().problems[0];
    assert_eq!(problem.kind, ProblemKind::DuplicateItem(id));
    assert_eq!(problem.folders.len(), 2);
    assert!(fixture.archive.catalog().items.is_empty());
    assert!(matches!(
        fixture
            .archive
            .update_item(id, None, &[], &mut fixture.workspace, |item| item
                .title
                .clear()),
        Err(Error::UnknownItem(_))
    ));
    for dir in [&original, &copy] {
        assert!(
            fs::read_to_string(dir.join("item.json"))
                .unwrap()
                .contains("original")
        );
    }

    let channel_copy = fixture.channel_dir().with_file_name("copy");
    copy_tree(&fixture.channel_dir(), &channel_copy);
    fixture.archive.rescan().unwrap();
    let catalog = fixture.archive.catalog();
    assert!(catalog.channels.is_empty());
    assert!(
        catalog
            .problems
            .iter()
            .any(|problem| problem.kind == ProblemKind::DuplicateChannel(fixture.channel))
    );
    let item = Item::new("unowned", None);
    assert!(matches!(
        fixture
            .archive
            .create_item(fixture.channel, &item, None, &[], &mut fixture.workspace),
        Err(Error::UnknownChannel(_))
    ));
}

#[test]
fn a_record_swapped_after_the_scan_is_not_overwritten() {
    let mut fixture = Fixture::new();
    let first = fixture.add_item("first", None);
    let second = fixture.add_item("second", None);
    let record = fixture.item_dir(first).join("item.json");
    let swapped = fs::read(fixture.item_dir(second).join("item.json")).unwrap();

    for contents in [swapped.as_slice(), b"damaged"] {
        fs::write(&record, contents).unwrap();
        let result =
            fixture
                .archive
                .update_item(first, None, &[], &mut fixture.workspace, |item| {
                    item.title = "overwritten".into();
                });
        assert!(matches!(
            result,
            Err(Error::Changed(_) | Error::InvalidRecord { .. })
        ));
        assert_eq!(fs::read(&record).unwrap(), contents);
    }
}

#[test]
fn external_ids_deduplicate_but_do_not_identify() {
    let mut fixture = Fixture::new();
    let first = fixture.add_item("first", Some("video"));
    let second = fixture.add_item("second", Some("other"));
    let repeated = Item::new("repeated", Some(SourceId::youtube("video")));
    assert!(matches!(
        fixture.archive.create_item(
            fixture.channel,
            &repeated,
            None,
            &[],
            &mut fixture.workspace
        ),
        Err(Error::ItemExists(id)) if id == first
    ));
    let linked = Channel::new("Linked", vec![SourceId::youtube("UC-creator")]);
    assert!(matches!(
        fixture.archive.create_channel(&linked, &mut fixture.workspace),
        Err(Error::ChannelExists(id)) if id == fixture.channel
    ));

    let record = fixture.item_dir(second).join("item.json");
    let edited = fs::read_to_string(&record)
        .unwrap()
        .replace("other", "video");
    fs::write(&record, edited).unwrap();
    fixture.archive.rescan().unwrap();
    let catalog = fixture.archive.catalog();
    assert_eq!(catalog.items.len(), 2);
    assert_eq!(catalog.problems.len(), 1);
    assert_eq!(
        catalog.problems[0].kind,
        ProblemKind::DuplicateItemSource(SourceId::youtube("video"))
    );
}

#[test]
fn a_record_without_its_media_is_reported_as_incomplete() {
    let mut fixture = Fixture::new();
    let media = fixture.staged("payload");
    let id = fixture.add_item("video", None);
    indexed(
        fixture
            .archive
            .update_item(id, Some(&media), &[], &mut fixture.workspace, |_| {}),
    );
    let version = media.version();
    fs::remove_file(fixture.item_dir(id).join(version.file_name())).unwrap();

    fixture.archive.rescan().unwrap();
    let catalog = fixture.archive.catalog();
    assert_eq!(catalog.items[&id].missing, [version.id]);
    assert_eq!(
        catalog.problems[0].kind,
        ProblemKind::MissingMedia(version.id)
    );
    fixture.archive.reindex(&mut fixture.workspace).unwrap();
    assert_eq!(
        fixture.workspace.items().unwrap(),
        fixture.archive.catalog().items
    );
}

#[test]
fn format_1_channels_and_items_stay_readable() {
    let id = "6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11";
    let version = "0b0f8f0e-93a5-4a0e-8d4b-0d9a5c0c9e22";
    let channel = r#"{"format":1,"id":"6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11","name":"Creator",
        "sources":[{"provider":"youtube","id":"UC1"},{"provider":"youtube","id":"UC2"}]}"#;
    assert_eq!(
        parse::<Channel>(channel.as_bytes())
            .unwrap()
            .sources()
            .len(),
        2
    );

    let metadata_only = format!(r#"{{"format":1,"id":"{id}","title":"Announced"}}"#);
    let item = parse::<Item>(metadata_only.as_bytes()).unwrap();
    assert_eq!(item.id().to_string(), id);
    assert!(item.source().is_none() && item.versions().is_empty());

    let with_media = |representative: &str| {
        format!(
            r#"{{"format":1,"id":"{id}","title":"Saved","source":{{"provider":"youtube","id":"v"}},
            "versions":[{{"id":"{version}","file":"Saved.mka","kind":"audio"}}],"representative":"{representative}"}}"#
        )
    };
    let item = parse::<Item>(with_media(version).as_bytes()).unwrap();
    assert_eq!(item.versions()[0].file_name(), "Saved.mka");
    assert!(parse::<Item>(with_media(id).as_bytes()).is_err());

    let unknown = metadata_only.replace("\"title\"", "\"owner\":\"x\",\"title\"");
    assert!(parse::<Item>(unknown.as_bytes()).is_err());
}

/// What [`parse`] makes of `json`, which must be what a JSON value in between makes of it.
fn both_ways<R: Record + PartialEq + std::fmt::Debug>(
    json: &str,
) -> std::result::Result<R, String> {
    let read = |result: std::result::Result<R, RecordError>| result.map_err(|e| e.to_string());
    let parsed = read(parse(json.as_bytes()));
    assert_eq!(parsed, read(record::parse_value(json.as_bytes())), "{json}");
    parsed
}

#[test]
fn a_record_reads_the_same_with_and_without_a_json_value_in_between() {
    let id = "6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11";
    let item = |format: &str, rest: &str| {
        both_ways::<Item>(&format!(
            r#"{{"format":{format},"id":"{id}","title":"Saved"{rest}}}"#
        ))
    };
    let version = |origin: &str| {
        format!(
            r#","versions":[{{"id":"{id}","file":"Saved.mka","kind":"audio"{origin}}}],"representative":"{id}""#
        )
    };
    // An item from before versions had an origin gets one.
    let origin = |rest: &str| item("1", &version(rest)).unwrap().versions()[0].origin;
    assert_eq!(origin(""), Origin::Download);
    assert_eq!(origin(r#","origin":"import""#), Origin::Import);
    assert!(item("2", r#","duration":60"#).is_ok());
    // The last of a repeated key counts.
    let repeated = item("1", r#","title":"Later""#).unwrap();
    assert_eq!(repeated.title, "Later");
    for (format, rest) in [
        ("3", ""),
        ("0", ""),
        ("-1", ""),
        ("1.0", ""),
        ("null", ""),
        ("1", r#","owner":1"#),
        ("1", r#","duration":1e999"#),
        ("1", r#","description":"\ud800""#),
        ("1", r#","published":{"precision":"day"}"#),
        ("1", "} "),
    ] {
        assert!(item(format, rest).is_err(), "{format} {rest}");
    }
    let newer = item("3", "").unwrap_err();
    assert_eq!(newer, RecordError::Newer(3).to_string());

    let work = |rest: &str| {
        both_ways::<UserWork>(&format!(
            r#"{{"format":1,"item":"{id}","edited":"2026-01-01T00:00:00Z"{rest}}}"#
        ))
    };
    assert!(work(r#","favorite":[true]"#).is_ok());
    assert!(work(r#","favorite":1e999"#).is_err());
    assert!(work(r#","favorite":"\ud800""#).is_err());

    // One item ID in two spellings, the first of them twice.
    let (upper, day) = (id.to_uppercase(), |day| format!("2026-01-0{day}T00:00:00Z"));
    let collection = both_ways::<Collection>(&format!(
        r#"{{"format":2,"id":"{id}","name":"List","items":["{id}"],
        "added":{{"{upper}":"{}","{id}":"{}","{upper}":"{}"}}}}"#,
        day(1),
        day(2),
        day(3),
    ));
    let added: Vec<_> = collection.unwrap().added().values().copied().collect();
    assert_eq!(added, [day(2).parse::<Timestamp>().unwrap()]);
}

#[test]
fn a_broadcast_start_is_kept_once_in_utc() {
    let id = "6f2c1f3e-2f0a-4c53-9a55-0d6a1f0d7c11";
    let unknown = format!(r#"{{"format":1,"id":"{id}","title":"Stream"}}"#);
    let mut item = parse::<Item>(unknown.as_bytes()).unwrap();
    assert_eq!(item.started(), None);
    assert!(
        serde_json::to_value(&item)
            .unwrap()
            .get("started")
            .is_none()
    );

    let first: jiff::Timestamp = "2026-12-19T08:14:31Z".parse().unwrap();
    assert_eq!(item.keep_started(first), first);
    let later = "2026-12-19T08:20:00Z".parse().unwrap();
    assert_eq!(item.keep_started(later), first);
    let written = serde_json::to_value(&item).unwrap();
    assert_eq!(written["started"], "2026-12-19T08:14:31Z");
    let read = parse::<Item>(&serde_json::to_vec(&written).unwrap()).unwrap();
    assert_eq!(read.started(), Some(first));
}

/// An exclusive share mode makes any open for reading fail, so a scan that succeeds read nothing.
#[cfg(windows)]
#[test]
fn a_scan_succeeds_while_media_payloads_cannot_be_opened() {
    use std::os::windows::fs::OpenOptionsExt;

    let mut fixture = Fixture::new();
    let media = fixture.staged("payload");
    let id = fixture.add_item("video", None);
    indexed(
        fixture
            .archive
            .update_item(id, Some(&media), &[], &mut fixture.workspace, |_| {}),
    );
    let payload = fixture.item_dir(id).join(media.version().file_name());
    let exclusive = File::options()
        .read(true)
        .share_mode(0)
        .open(&payload)
        .unwrap();
    assert!(fs::read(&payload).is_err());

    fixture.archive.rescan().unwrap();
    assert_eq!(fixture.archive.catalog().problems, []);
    assert!(fixture.archive.catalog().items[&id].missing.is_empty());
    drop(exclusive);
}

#[test]
fn attachment_conflicts_are_detected_before_any_move() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("item", None);
    let media = fixture.staged("payload");
    let mut attachments = fixture.attachments();
    let mut duplicate = attachments[0].attachment.clone();
    duplicate.file.make_ascii_uppercase();
    let staged = fixture.archive.stage_attachment(duplicate).unwrap();
    fs::write(staged.path(), "duplicate").unwrap();
    attachments.push(staged);
    let dir = fixture.item_dir(id);
    let mut update = |files: &[StagedAttachment]| {
        fixture
            .archive
            .update_item(id, Some(&media), files, &mut fixture.workspace, |_| {})
    };
    assert!(matches!(
        update(&attachments),
        Err(Error::AttachmentName(_))
    ));
    let stray = dir.join(attachments[1].attachment.file.to_ascii_uppercase());
    fs::write(&stray, "unlisted").unwrap();
    assert!(matches!(update(&attachments[..2]), Err(Error::Changed(_))));
    assert_eq!(fs::read(stray).unwrap(), b"unlisted");
    assert!(media.path().exists());
    assert!(attachments.iter().all(|file| file.path().exists()));
}

#[test]
fn channel_order_is_validated_and_published_atomically() {
    for step in [Step::RecordWritten, Step::RecordPublished] {
        let mut fixture = Fixture::new();
        let dir = fixture.channel_dir();
        let id = fixture.channel;
        let order = TabOrder {
            source: SourceId::youtube("UC-creator"),
            tab: Tab::Videos,
            videos: vec!["video".into()],
        };
        let edit = |channel: &mut Channel| {
            channel.set_order(order.source.clone(), order.tab, order.videos.clone())
        };
        let result = fixture
            .archive
            .update_channel(id, &mut fixture.workspace, |channel| {
                channel.set_order(order.source.clone(), order.tab, vec!["video".into(); 2]);
            });
        assert!(matches!(result, Err(Error::InvalidRecord { .. })));
        fixture.archive.interrupt = Some(step);
        assert!(
            fixture
                .archive
                .update_channel(id, &mut fixture.workspace, edit)
                .is_err()
        );
        let (_, channel) = read_record::<Channel>(&dir, id).unwrap().unwrap();
        assert_eq!(
            channel.orders().len(),
            usize::from(step == Step::RecordPublished)
        );
        fixture.archive.interrupt = None;
        indexed(
            fixture
                .archive
                .update_channel(id, &mut fixture.workspace, edit),
        );
        assert_eq!(
            fixture.workspace.channels().unwrap()[&id].record.orders(),
            [order]
        );
        assert!(!dir.join("history").exists());
        indexed(
            fixture
                .archive
                .update_channel(id, &mut fixture.workspace, |channel| channel.name.push('!')),
        );
        assert_eq!(file_count(&dir.join("history")), 1);
    }
}

#[test]
fn unknown_unit_requires_zero_count() {
    let mut item = Item::new("Title", None);
    item.published = Some(Published::Approximate {
        ago: 1,
        unit: TimeUnit::Unknown,
        observed: jiff::Timestamp::UNIX_EPOCH,
    });
    assert!(matches!(item.validate(), Err(RecordError::UnknownCount)));
}

#[test]
fn invalid_channel_leaves_no_folder_and_changed_sources_prevent_edits() {
    let mut f = Fixture::new();
    let mut bad = Channel::new("Bad", vec![]);
    bad.set_order(SourceId::youtube("other"), Tab::Videos, vec!["id".into()]);
    assert!(matches!(
        f.archive.create_channel(&bad, &mut f.workspace),
        Err(Error::InvalidRecord { .. })
    ));
    assert!(
        !f.archive
            .root()
            .join("channels")
            .join(names::owner_folder(&bad.name, bad.id(), |_| false))
            .exists()
    );
    let path = f.channel_dir().join("channel.json");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(path, text.replace("UC-creator", "UC-other")).unwrap();
    assert!(matches!(
        f.archive
            .update_channel(f.channel, &mut f.workspace, |_| panic!("stale sources")),
        Err(Error::Changed(_))
    ));
}

#[test]
fn linking_preserves_previous_record_and_exclusive_source_ownership() {
    let mut f = Fixture::new();
    let source = SourceId::youtube("UC-second");
    let other = Channel::new("Other", vec![]);
    indexed(f.archive.create_channel(&other, &mut f.workspace));
    let folder = f
        .archive
        .root()
        .join(&f.archive.catalog().channels[&f.channel].folder);
    let old = fs::read(folder.join("channel.json")).unwrap();
    indexed(
        f.archive
            .link_channel_source(f.channel, source.clone(), &mut f.workspace),
    );
    assert_eq!(fs::read(folder.join("history/000001.json")).unwrap(), old);
    for id in [f.channel, other.id()] {
        assert!(
            matches!(f.archive.link_channel_source(id,source.clone(),&mut f.workspace),Err(Error::ChannelExists(owner)) if owner==f.channel)
        );
    }
    assert_eq!(fs::read_dir(folder.join("history")).unwrap().count(), 1);
    let root = f.dir.path().join("archive");
    drop(f.archive);
    f.archive = Archive::open(root).unwrap();
    assert_eq!(
        f.archive.catalog().channel_by_source(&source),
        Some(f.channel)
    );
    assert_eq!(
        f.workspace.channels().unwrap(),
        f.archive.catalog().channels
    );
    let duplicate = Channel::new("Invalid", vec![source.clone(), source]);
    assert!(matches!(
        duplicate.validate(),
        Err(RecordError::DuplicateSource)
    ));
}

#[test]
fn only_live_chat_carries_chat_details() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("item", None);
    let item = fixture.item_dir(id).join("item.json");
    let with = |attachments: &str| {
        fs::read_to_string(&item).unwrap().replacen(
            "\"title\"",
            &format!(r#""attachments":[{attachments}],"title""#),
            1,
        )
    };
    let details = r#""chat":{"mode":"replay","view":"full","at":"2026-12-17T01:02:03Z"}"#;

    let fetched = parse::<Item>(
        with(&format!(
            r#"{{"file":"live_chat-2.json","kind":"live_chat",{details}}}"#
        ))
        .as_bytes(),
    )
    .unwrap();
    assert_eq!(
        fetched.attachments()[0].chat,
        Some(ChatSource {
            mode: ChatMode::Replay,
            view: ChatView::Full,
            at: "2026-12-17T01:02:03Z".parse().unwrap(),
            gaps: Vec::new(),
        })
    );
    assert!(
        !String::from_utf8(serialize(&fetched))
            .unwrap()
            .contains("gaps")
    );

    // Realtime chat lists the broadcast-time ranges that its collection may have missed.
    let realtime = r#"{"file":"live_chat.realtime.json","kind":"live_chat","chat":{"mode":"realtime","view":"full","at":"2026-12-17T01:02:03Z","gaps":[{"from":12.5,"to":40.0},{"from":40.0,"to":41.0}]}}"#;
    let collected = parse::<Item>(with(realtime).as_bytes()).unwrap();
    assert_eq!(
        collected.attachments()[0].chat.as_ref().unwrap().gaps,
        [
            Gap {
                from: 12.5,
                to: 40.0
            },
            Gap {
                from: 40.0,
                to: 41.0
            }
        ]
    );
    assert!(
        String::from_utf8(serialize(&fetched))
            .unwrap()
            .contains(r#""view": "full""#)
    );

    // Chat from yt-dlp or an import has no details, and none are written for it.
    let unknown =
        parse::<Item>(with(r#"{"file":"live_chat.json","kind":"live_chat"}"#).as_bytes()).unwrap();
    assert_eq!(unknown.attachments()[0].chat, None);
    assert!(
        !String::from_utf8(serialize(&unknown))
            .unwrap()
            .contains("\"chat\"")
    );

    for wrong in [
        format!(r#"{{"file":"info.json","kind":"info",{details}}}"#),
        // Only realtime chat has gaps, and each is a forward range after the one before.
        r#"{"file":"live_chat.json","kind":"live_chat","chat":{"mode":"replay","view":"full","at":"2026-12-17T01:02:03Z","gaps":[{"from":1.0,"to":2.0}]}}"#.to_owned(),
        r#"{"file":"live_chat.json","kind":"live_chat","chat":{"mode":"realtime","view":"full","at":"2026-12-17T01:02:03Z","gaps":[{"from":2.0,"to":2.0}]}}"#.to_owned(),
        r#"{"file":"live_chat.json","kind":"live_chat","chat":{"mode":"realtime","view":"full","at":"2026-12-17T01:02:03Z","gaps":[{"from":5.0,"to":9.0},{"from":8.0,"to":10.0}]}}"#.to_owned(),
        r#"{"file":"live_chat.json","kind":"live_chat","chat":{"mode":"replay","view":"full","at":"2026-12-17T01:02:03Z","complete":true}}"#.to_owned(),
    ] {
        assert!(parse::<Item>(with(&wrong).as_bytes()).is_err(), "{wrong}");
    }
    assert!(matches!(
        parse::<Item>(
            with(&format!(
                r#"{{"file":"info.json","kind":"info",{details}}}"#
            ))
            .as_bytes()
        ),
        Err(RecordError::Attachments)
    ));
}

/// Realtime chat as a collection lists it, saved at `second` past the minute.
fn realtime_chat(second: u8) -> Attachment {
    Attachment {
        file: "live_chat.realtime.json".into(),
        kind: AttachmentKind::LiveChat,
        chat: Some(ChatSource {
            mode: ChatMode::Realtime,
            view: ChatView::Full,
            at: format!("2026-12-17T01:02:{second:02}Z").parse().unwrap(),
            gaps: vec![Gap { from: 1.0, to: 2.0 }],
        }),
    }
}

impl Fixture {
    fn add_realtime_chat(&mut self, id: ItemId) {
        let staged = self.archive.stage_attachment(realtime_chat(0)).unwrap();
        fs::write(staged.path(), "whole\n").unwrap();
        indexed(
            self.archive
                .update_item(id, None, &[staged], &mut self.workspace, |_| {}),
        );
    }
}

#[test]
fn an_interrupted_attachment_replacement_keeps_the_new_bytes_and_can_be_retried() {
    for step in [Step::Attachment, Step::RecordWritten, Step::RecordPublished] {
        let mut fixture = Fixture::new();
        let id = fixture.add_item("live", Some("video"));
        fixture.add_realtime_chat(id);
        let staged = fixture.archive.stage_attachment(realtime_chat(9)).unwrap();
        fs::write(staged.path(), "remainder\n").unwrap();
        let replace = |fixture: &mut Fixture| {
            fixture
                .archive
                .replace_attachment(id, &staged, &mut fixture.workspace)
        };

        fixture.archive.interrupt = Some(step);
        assert!(replace(&mut fixture).is_err(), "{step:?}");
        let mut fixture = fixture.reopen();
        let file = fixture.item_dir(id).join("live_chat.realtime.json");
        // The file moves first, and the record lists it under either version.
        assert_eq!(fs::read_to_string(&file).unwrap(), "remainder\n");
        let listed = fixture.archive.catalog().items[&id].record.attachments()[0].clone();
        let committed = step == Step::RecordPublished;
        assert_eq!(listed, realtime_chat(if committed { 9 } else { 0 }));
        assert_eq!(fixture.archive.catalog().problems, []);

        indexed(replace(&mut fixture));
        let fixture = fixture.reopen();
        let item = &fixture.archive.catalog().items[&id].record;
        assert_eq!(item.attachments(), [realtime_chat(9)]);
        assert_eq!(fs::read_to_string(&file).unwrap(), "remainder\n");
    }
}

#[test]
fn removing_an_attachment_saves_the_record_before_deleting_its_file() {
    for step in [Step::RecordWritten, Step::RecordPublished, Step::Deleted] {
        let mut fixture = Fixture::new();
        let id = fixture.add_item("live", Some("video"));
        fixture.add_realtime_chat(id);
        fixture.archive.interrupt = Some(step);
        let removed = fixture.archive.remove_attachment(
            id,
            "live_chat.realtime.json",
            &mut fixture.workspace,
        );
        assert!(removed.is_err(), "{step:?}");
        if step == Step::Deleted {
            // The catalog follows the saved record even when the file outlives it.
            assert!(
                fixture.archive.catalog().items[&id]
                    .record
                    .attachments()
                    .is_empty()
            );
        }
        let fixture = fixture.reopen();
        let file = fixture.item_dir(id).join("live_chat.realtime.json");
        let listed = !fixture.archive.catalog().items[&id]
            .record
            .attachments()
            .is_empty();
        assert_eq!(listed, step == Step::RecordWritten, "{step:?}");
        // Only a listed file or one whose removal was saved is ever left.
        assert_eq!(file.exists(), step != Step::Deleted, "{step:?}");
    }

    let mut fixture = Fixture::new();
    let id = fixture.add_item("live", Some("video"));
    fixture.add_realtime_chat(id);
    indexed(fixture.archive.remove_attachment(
        id,
        "live_chat.realtime.json",
        &mut fixture.workspace,
    ));
    assert!(
        !fixture
            .item_dir(id)
            .join("live_chat.realtime.json")
            .exists()
    );
    assert_eq!(file_count(&fixture.item_dir(id).join("history")), 2);
    // A name that the item does not list, or a replacement of another kind, changes nothing.
    assert!(matches!(
        fixture
            .archive
            .remove_attachment(id, "live_chat.realtime.json", &mut fixture.workspace),
        Err(Error::AttachmentName(_))
    ));
    fixture.add_realtime_chat(id);
    let mut other = realtime_chat(0);
    other.kind = AttachmentKind::Info;
    other.chat = None;
    let staged = fixture.archive.stage_attachment(other).unwrap();
    assert!(matches!(
        fixture
            .archive
            .replace_attachment(id, &staged, &mut fixture.workspace),
        Err(Error::AttachmentName(_))
    ));
}

#[test]
fn a_file_already_in_the_item_folder_is_listed_once() {
    for step in [Step::RecordWritten, Step::RecordPublished] {
        let mut fixture = Fixture::new();
        let id = fixture.add_item("live", Some("video"));
        let file = fixture.item_dir(id).join("live_chat.realtime.json");
        // Nothing lists a file that is not there.
        assert!(matches!(
            fixture
                .archive
                .list_attachment(id, &realtime_chat(0), &mut fixture.workspace),
            Err(Error::Changed(_))
        ));
        fs::write(&file, "first\n").unwrap();
        fixture.archive.interrupt = Some(step);
        assert!(
            fixture
                .archive
                .list_attachment(id, &realtime_chat(0), &mut fixture.workspace)
                .is_err()
        );
        let mut fixture = fixture.reopen();
        let listed = fixture.archive.catalog().items[&id]
            .record
            .attachments()
            .len();
        assert_eq!(
            listed,
            usize::from(step == Step::RecordPublished),
            "{step:?}"
        );
        // A retry lists it once, and keeps its bytes.
        for _ in 0..2 {
            indexed(
                fixture
                    .archive
                    .list_attachment(id, &realtime_chat(0), &mut fixture.workspace),
            );
        }
        assert_eq!(
            fixture.archive.catalog().items[&id].record.attachments(),
            [realtime_chat(0)]
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "first\n");
        // Another attachment of the same name is refused.
        assert!(matches!(
            fixture
                .archive
                .list_attachment(id, &realtime_chat(1), &mut fixture.workspace),
            Err(Error::AttachmentName(_))
        ));
    }
}

#[test]
fn a_parallel_scan_matches_a_sequential_one() {
    let mut fixture = Fixture::new();
    let ids: Vec<_> = (0..40)
        .map(|i| fixture.add_item(&format!("item {i}"), Some(&format!("video{i}"))))
        .collect();
    let media = fixture.staged("payload");
    indexed(
        fixture
            .archive
            .update_item(ids[0], Some(&media), &[], &mut fixture.workspace, |_| {}),
    );
    let version = media.version();
    fs::remove_file(fixture.item_dir(ids[0]).join(version.file_name())).unwrap();
    fs::write(fixture.item_dir(ids[1]).join("stray.mkv"), "x").unwrap();
    fs::write(fixture.item_dir(ids[2]).join("item.json"), "{").unwrap();
    fs::remove_file(fixture.item_dir(ids[3]).join("item.json")).unwrap();
    let original = fixture.item_dir(ids[4]);
    copy_tree(&original, &original.with_file_name("copy"));
    let other = Channel::new("Other", vec![]);
    indexed(
        fixture
            .archive
            .create_channel(&other, &mut fixture.workspace),
    );
    let stray = Item::new("stray", None);
    indexed(
        fixture
            .archive
            .create_item(other.id(), &stray, None, &[], &mut fixture.workspace),
    );
    let root = fixture.archive.root().to_owned();
    let other_dir = root.join(&fixture.archive.catalog().channels[&other.id()].folder);
    fs::write(other_dir.join("channel.json"), "{").unwrap();
    fs::create_dir_all(root.join("trash")).unwrap();
    fs::write(root.join("trash").join("leftover.mkv"), "x").unwrap();

    add_unreadable_records(&mut fixture);

    let none = BTreeMap::new();
    let sequential = scan::scan_with(&root, 1, &none).unwrap();
    let reported = |folder: &str| {
        let folders = sequential.problems.iter().flat_map(|p| &p.folders);
        folders.filter(|found| found.contains(folder)).count()
    };
    for (folder, least) in [
        ("channels/", 6),
        ("/posts/", 2),
        ("/chat-pictures/", 1),
        ("playlists/", 3),
        ("collections/", 2),
        ("songs/", 2),
    ] {
        assert!(reported(folder) >= least, "{:?}", sequential.problems);
    }
    assert!(!sequential.trash.is_empty());
    let read = (
        sequential.posts.len(),
        sequential.playlists.len(),
        sequential.collections.len(),
        sequential.music.songs.len(),
    );
    assert_eq!(read, (6, 6, 6, 6));
    for readers in [2, 8] {
        let parallel = scan::scan_with(&root, readers, &none).unwrap();
        assert_eq!(parallel, sequential, "{readers}");
    }
}

/// Six posts, playlists, collections and songs that a scan reads, and beside them some that it
/// reports.
fn add_unreadable_records(f: &mut Fixture) {
    let root = f.archive.root().to_owned();
    for number in 0..6 {
        let source = SourceId::youtube(format!("source{number}"));
        let post = Post::new(
            source.clone(),
            post::Audience::Public,
            Timestamp::UNIX_EPOCH,
        );
        indexed((f.archive).save_post(f.channel, &post, &[], &mut f.workspace));
        let playlist = Playlist::new(source, format!("Mix {number}"));
        indexed(f.archive.save_playlist(&playlist, &mut f.workspace));
        let collection = Collection::new(format!("List {number}"), vec![], Timestamp::UNIX_EPOCH);
        indexed((f.archive).create_collection(&collection, &mut f.workspace));
        let (title, artist) = (format!("Song {number}"), "Group".into());
        let song = super::music::UserSong::new(title, artist, Timestamp::UNIX_EPOCH);
        indexed(f.archive.create_user_song(&song, &mut f.workspace));
    }
    for parent in [f.channel_dir().join("posts"), root.join("playlists")] {
        for name in ["empty 1", "empty 2", "zz damaged"] {
            fs::create_dir(parent.join(name)).unwrap();
        }
        fs::write(parent.join("zz damaged/post.json"), "[]").unwrap();
        fs::write(parent.join("zz damaged/playlist.json"), "[]").unwrap();
    }
    for parent in ["collections", "songs"] {
        fs::write(root.join(parent).join("a damaged.json"), "{").unwrap();
        fs::write(root.join(parent).join("z damaged.json"), "{\"format\":9}").unwrap();
        fs::write(root.join(parent).join("notes.txt"), "a person's file").unwrap();
    }
    let pictures = f.channel_dir().join("chat-pictures");
    fs::create_dir(&pictures).unwrap();
    fs::write(pictures.join("index.json"), "{").unwrap();
}

/// Times sequential and parallel scans of a large disposable Archive.
/// `cargo test --release -p fermata-core --lib large_scan -- --ignored --nocapture`
#[test]
#[ignore = "benchmark"]
fn large_scan() {
    use std::time::Instant;
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    for c in 0..30 {
        let channel = Channel::new(format!("Generated channel {c}"), vec![]);
        indexed(archive.create_channel(&channel, &mut workspace));
        for i in 0..1000 {
            let item = Item::new(format!("Sample stream {i}"), None);
            let media = (i % 10 == 0).then(|| {
                let staged = archive
                    .stage_media(MediaKind::Video, Origin::Download)
                    .unwrap();
                fs::write(staged.path(), "x").unwrap();
                staged
            });
            let _ = archive.create_item(channel.id(), &item, media.as_ref(), &[], &mut workspace);
        }
    }
    let root = archive.root().to_owned();
    drop(archive);
    for readers in [1, 8, 1, 8] {
        let mut times: Vec<_> = (0..5)
            .map(|_| {
                let start = Instant::now();
                let catalog = scan::scan_with(&root, readers, &BTreeMap::new()).unwrap();
                assert_eq!(catalog.items.len(), 30_000);
                start.elapsed()
            })
            .collect();
        times.sort();
        eprintln!("readers {readers}: median {:?} (runs {times:?})", times[2]);
    }
}
