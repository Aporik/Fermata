use super::*;
use crate::archive::{Archive, Channel, Item, Saved, Tab};
use crate::index::marks::Marks;

impl Workspace {
    pub(crate) fn fail_fast_when_blocked(&self) {
        self.db.busy_timeout(Duration::ZERO).unwrap();
    }

    /// Makes a write that needs another page fail as on a full disk.
    pub(crate) fn stop_growing(&self) {
        let set = "PRAGMA max_page_count = 1";
        let _pages: u32 = self.db.query_row(set, [], |row| row.get(0)).unwrap();
    }
}

#[test]
fn a_workspace_indexes_one_archive_and_keeps_settings_apart() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let mut first = Archive::create(dir.path().join("first")).unwrap();
    let mut second = Archive::create(dir.path().join("second")).unwrap();
    let channel = Channel::new("Creator", vec![]);
    let item = Item::new("Video", None);
    for result in [
        first.create_channel(&channel, &mut workspace),
        first.create_item(channel.id(), &item, None, &[], &mut workspace),
    ] {
        assert!(matches!(result, Ok(Saved::Indexed)));
    }
    workspace.set_setting("theme", "dark").unwrap();

    assert!(matches!(
        second.reindex(&mut workspace),
        Err(Error::DifferentArchive)
    ));
    assert!(matches!(
        second.create_channel(&Channel::new("Other", vec![]), &mut workspace),
        Ok(Saved::IndexStale(Error::DifferentArchive))
    ));
    drop((first, second, workspace));

    let workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    assert_eq!(workspace.items().unwrap()[&item.id()].record, item);
    assert_eq!(workspace.channels().unwrap()[&channel.id()].record, channel);
    assert_eq!(workspace.setting("theme").unwrap().as_deref(), Some("dark"));
    assert_eq!(workspace.setting("absent").unwrap(), None);
}

#[test]
fn a_newer_workspace_is_left_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let newer = Connection::open(&path).unwrap();
    newer
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    assert!(matches!(
        Workspace::open(&path),
        Err(Error::UnsupportedSchema(version)) if version == SCHEMA_VERSION + 1
    ));
    let tables: i64 = newer
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .unwrap();
    assert_eq!(tables, 0);
}

#[test]
fn subscriptions_and_completed_sources_survive_rebuild_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("workspace.db");
    let mut workspace = Workspace::open(&db).unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let source = SourceId::youtube("UC-first");
    let channel = Channel::new("Creator", vec![source.clone()]);
    let id = channel.id();
    let _saved = archive.create_channel(&channel, &mut workspace).unwrap();
    assert!(!workspace.is_source_scanned(&source).unwrap());
    for _ in 0..2 {
        workspace.subscribe(id, Timestamp::now()).unwrap();
        workspace
            .mark_source_scanned(&source, Timestamp::now())
            .unwrap();
    }
    archive.reindex(&mut workspace).unwrap();
    drop(workspace);
    let mut workspace = Workspace::open(db).unwrap();
    assert_eq!(
        workspace.subscribed_channels().unwrap(),
        BTreeSet::from([id])
    );
    assert!(workspace.is_subscribed(id).unwrap());
    assert!(workspace.is_source_scanned(&source).unwrap());
    workspace.unsubscribe(id).unwrap();
    workspace.unsubscribe(id).unwrap();
    assert!(!workspace.is_subscribed(id).unwrap());
    assert!(workspace.is_source_scanned(&source).unwrap());
}

#[test]
fn a_schema_5_workspace_keeps_its_rows_and_indexes_the_archive_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("fixtures/schema-5.sql"))
        .unwrap();
    drop(old);

    let mut workspace = Workspace::open(&path).unwrap();
    assert_eq!(workspace.setting("theme").unwrap().as_deref(), Some("dark"));
    let absent = dir.path().join("absent");
    let disconnected = Archive::disconnected(&absent, &workspace).unwrap();
    assert!(disconnected.is_none());

    // The index takes the next Archive that opens.
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    archive.reindex(&mut workspace).unwrap();
    assert!(workspace.items().unwrap().is_empty());
    let id = archive.id();
    drop((archive, workspace));
    let workspace = Workspace::open(&path).unwrap();
    assert_eq!(workspace.indexed_archive().unwrap(), Some(id));
}

#[test]
fn a_schema_7_workspace_reads_its_jobs_as_starting_anonymous() {
    use crate::queue::{self, Context, Origin, Purpose, State};
    use crate::youtube::download::Quality;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let item: ItemId = "00000000-0000-4000-8000-000000000001".parse().unwrap();
    let now = "2026-12-17T00:00:00Z".parse().unwrap();
    let mut workspace = Workspace::open(&path).unwrap();
    queue::enqueue(
        &mut workspace,
        item,
        Purpose::Media,
        Quality::Best,
        Origin::User,
        now,
    )
    .unwrap();
    drop(workspace);
    // A job as schema 7 wrote it.
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "UPDATE jobs SET record = json_remove(record, '$.context', '$.sign_in');
         DROP TABLE setlist_lines; DROP TABLE setlist_checks; DROP TABLE broadcast_times; DROP TABLE music; DROP TABLE post_sources; DROP TABLE post_image_jobs;
         DROP TABLE posts; DROP TABLE playlists; DROP TABLE user_work;
         DROP TABLE collections;
         DROP TABLE positions;
         DROP TABLE loudness;
         PRAGMA user_version = 7;",
    )
    .unwrap();
    drop(old);

    let job = Workspace::open(&path)
        .unwrap()
        .job(item, Purpose::Media)
        .unwrap()
        .unwrap();
    assert_eq!(
        (job.state, job.context, job.sign_in),
        (State::Waiting, Context::Anonymous, None)
    );
}

#[test]
fn a_schema_8_workspace_gains_user_work_and_collections_at_the_next_rebuild() {
    use crate::archive::Collection;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut workspace = Workspace::open(&path).unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let channel = Channel::new("Creator", vec![]);
    let item = Item::new("Video", None);
    let _saved = archive.create_channel(&channel, &mut workspace).unwrap();
    let _saved = (archive.create_item(channel.id(), &item, None, &[], &mut workspace)).unwrap();
    let _saved = (archive.edit_user_work(item.id(), Timestamp::now(), &mut workspace, |work| {
        work.notes = "First set".into();
    }))
    .unwrap();
    let collection = Collection::new("Mix", vec![item.id()], Timestamp::now());
    let _saved = archive
        .create_collection(&collection, &mut workspace)
        .unwrap();
    drop(workspace);
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "DROP TABLE setlist_lines; DROP TABLE setlist_checks; DROP TABLE broadcast_times; DROP TABLE music; DROP TABLE post_sources; DROP TABLE post_image_jobs;
         DROP TABLE posts; DROP TABLE playlists; DROP TABLE user_work; DROP TABLE collections; DROP TABLE positions;
         DROP TABLE loudness; PRAGMA user_version = 8;",
    )
    .unwrap();
    drop(old);

    let mut workspace = Workspace::open(&path).unwrap();
    assert!(workspace.user_work().unwrap().is_empty());
    assert!(workspace.collections().unwrap().is_empty());
    assert_eq!(workspace.items().unwrap().len(), 1);
    archive.reindex(&mut workspace).unwrap();
    assert_eq!(
        workspace.user_work().unwrap()[&item.id()].notes,
        "First set"
    );
    assert_eq!(
        workspace.collections().unwrap()[&collection.id()],
        collection
    );
    let version: i64 = workspace
        .db
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
}

#[test]
fn schema_10_adds_records_on_rebuild_without_reopening_the_archive() {
    use crate::archive::{Playlist, Post, post::Audience};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    let mut a = Archive::create(dir.path().join("archive")).unwrap();
    let c = Channel::new("Channel", vec![]);
    let _ = a.create_channel(&c, &mut w).unwrap();
    let post = Post::new(
        SourceId::youtube("post"),
        Audience::Public,
        Timestamp::UNIX_EPOCH,
    );
    let list = Playlist::new(SourceId::youtube("playlist"), "Mix");
    let _ = a.save_post(c.id(), &post, &[], &mut w).unwrap();
    let _ = a.save_playlist(&list, &mut w).unwrap();
    w.set_setting("theme", "dark").unwrap();
    w.db.execute_batch(
        "DROP TABLE setlist_lines; DROP TABLE setlist_checks; DROP TABLE broadcast_times; DROP TABLE music; DROP TABLE post_sources; DROP TABLE post_image_jobs; DROP TABLE posts; DROP TABLE playlists; PRAGMA user_version=10;",
    )
    .unwrap();
    drop(w);
    let mut w = Workspace::open(&path).unwrap();
    assert!(w.posts().unwrap().is_empty() && w.playlists().unwrap().is_empty());
    assert_eq!(w.setting("theme").unwrap().as_deref(), Some("dark"));
    a.reindex(&mut w).unwrap();
    let offline = Archive::disconnected(a.root(), &w).unwrap().unwrap();
    assert_eq!(offline.catalog().posts, a.catalog().posts);
    assert_eq!(offline.catalog().playlists, a.catalog().playlists);
    assert_eq!(
        offline.catalog().post_by_source(post.source()),
        Some(post.id())
    );
    assert_eq!(
        offline.catalog().playlist_by_source(list.source()),
        Some(list.id())
    );
}

#[test]
fn schema_11_migrates_to_schema_12_and_post_state_survives_rebuild() {
    use crate::archive::PostId;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    let mut a = Archive::create(dir.path().join("archive")).unwrap();
    let source = SourceId::youtube("UCpostsmigrate0000000001");
    let c = Channel::new("Channel", vec![source.clone()]);
    let _ = a.create_channel(&c, &mut w).unwrap();
    w.set_setting("theme", "dark").unwrap();
    w.db.execute_batch(
        "DROP TABLE setlist_lines; DROP TABLE setlist_checks; DROP TABLE broadcast_times; DROP TABLE music; DROP TABLE post_sources; DROP TABLE post_image_jobs; PRAGMA user_version=11;",
    )
    .unwrap();
    drop(w);

    let mut w = Workspace::open(&path).unwrap();
    assert_eq!(w.setting("theme").unwrap().as_deref(), Some("dark"));
    let now: Timestamp = "2026-12-18T00:00:00Z".parse().unwrap();
    w.mark_posts_full(&source, false, now).unwrap();
    w.set_source_members_feed(&source, true).unwrap();
    let post_id: PostId = "00000000-0000-4000-8000-000000000099".parse().unwrap();
    w.ensure_post_image_job(
        post_id,
        "https://yt3.ggpht.com/a",
        "https://yt3.ggpht.com/a=s0",
        now,
    )
    .unwrap();
    a.reindex(&mut w).unwrap();

    assert_eq!(w.posts_schedule(&source).unwrap().full_at, Some(now));
    assert!(w.source_has_members_feed(&source).unwrap());
    assert!(
        w.post_image_job(post_id, "https://yt3.ggpht.com/a")
            .unwrap()
            .is_some()
    );
}

#[test]
fn schema_12_keeps_settings_and_gains_music_on_rebuild() {
    use crate::archive::music::{Setlist, UserSong};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    let mut a = Archive::create(dir.path().join("archive")).unwrap();
    let channel = Channel::new("Channel", vec![]);
    let item = Item::new("Live", None);
    let _ = a.create_channel(&channel, &mut w).unwrap();
    let _ = a
        .create_item(channel.id(), &item, None, &[], &mut w)
        .unwrap();
    let mut draft = Setlist::new(item.id());
    draft.singing = Some(true);
    let now = Timestamp::UNIX_EPOCH;
    let _ = a.save_setlist(draft, now, &mut w).unwrap();
    let song = UserSong::new("First".into(), "Artist".into(), now);
    let _ = a.create_user_song(&song, &mut w).unwrap();
    w.set_setting("theme", "dark").unwrap();
    w.db.execute_batch("DROP TABLE setlist_lines; DROP TABLE setlist_checks; DROP TABLE broadcast_times; DROP TABLE music; PRAGMA user_version=12;")
        .unwrap();
    drop(w);
    let mut w = Workspace::open(&path).unwrap();
    assert!(w.music().unwrap().songs.is_empty());
    a.reindex(&mut w).unwrap();
    assert_eq!(w.music().unwrap(), a.catalog().music);
    assert_eq!(w.setting("theme").unwrap().as_deref(), Some("dark"));
}

#[test]
fn schema_13_gains_broadcast_times_that_outrank_the_feed_and_survive_a_rebuild() {
    use crate::archive::Published;
    use crate::archive::order::Dates;
    let at = |text: &str| -> Timestamp { text.parse().unwrap() };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    let mut a = Archive::create(dir.path().join("archive")).unwrap();
    let channel = Channel::new("Channel", vec![]);
    let mut item = Item::new("Stream", None);
    // The feed dates a stream by when it was set up, days before it airs.
    item.published = Some(Published::Exact {
        at: at("2026-12-15T17:53:00Z"),
    });
    let upload = Item::new("Upload", None);
    let _ = a.create_channel(&channel, &mut w).unwrap();
    for item in [&item, &upload] {
        let _ = a
            .create_item(channel.id(), item, None, &[], &mut w)
            .unwrap();
    }
    // Schema 13 kept a stream's schedule only while a listing showed it upcoming.
    for (item, broadcast) in [
        (
            &item,
            r#"{"state":"upcoming","scheduled":"2026-12-19T08:00:00Z"}"#,
        ),
        (&upload, r#"{"state":"upcoming","scheduled":null}"#),
    ] {
        w.db.execute(
            "INSERT INTO discoveries (item, channel, class, first_seen, broadcast)
             VALUES (?1, ?2, 'new', '2026-12-16T00:00:00Z', ?3)",
            [
                item.id().to_string(),
                channel.id().to_string(),
                broadcast.to_owned(),
            ],
        )
        .unwrap();
    }
    w.db.execute_batch(
        "DROP TABLE setlist_lines; DROP TABLE setlist_checks; DROP TABLE broadcast_times; PRAGMA user_version=13;",
    )
    .unwrap();
    drop(w);
    let mut w = Workspace::open(&path).unwrap();
    let exact = |text| Some(Published::Exact { at: at(text) });
    assert_eq!(
        w.dates().unwrap(),
        Dates::new([(item.id(), at("2026-12-19T08:00:00Z"))])
    );

    w.note_schedule(item.id(), at("2026-12-19T08:00:00Z"))
        .unwrap();
    assert_eq!(w.dates().unwrap().of(&item), exact("2026-12-19T08:00:00Z"));
    let started = a
        .keep_started(item.id(), at("2026-12-19T08:14:31Z"), &mut w)
        .unwrap();
    assert_eq!(started, at("2026-12-19T08:14:31Z"));
    // A later start leaves the record unwritten.
    let history = a.item_folder(item.id()).unwrap().join("history");
    let kept = std::fs::read_dir(&history).unwrap().count();
    let later = a.keep_started(item.id(), at("2026-12-19T08:20:00Z"), &mut w);
    assert_eq!(later.unwrap(), started);
    assert_eq!(std::fs::read_dir(&history).unwrap().count(), kept);
    // A schedule that a later listing still shows never moves a stream that started.
    w.note_schedule(item.id(), at("2026-12-19T09:00:00Z"))
        .unwrap();
    a.reindex(&mut w).unwrap();
    let indexed = &w.items().unwrap()[&item.id()].record;
    assert_eq!(
        w.dates().unwrap().of(indexed),
        exact("2026-12-19T08:14:31Z")
    );
}

#[test]
fn schema_14_gains_setlist_checks_and_keeps_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    w.set_setting("theme", "dark").unwrap();
    w.db.execute_batch(
        "DROP TABLE setlist_lines; DROP TABLE setlist_checks; PRAGMA user_version=14;",
    )
    .unwrap();
    drop(w);
    let w = Workspace::open(&path).unwrap();
    assert!(w.setlist_checks().unwrap().is_empty());
    assert_eq!(w.setting("theme").unwrap().as_deref(), Some("dark"));
}

#[test]
fn schema_15_gains_song_lines_and_keeps_setlist_checks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    w.set_setting("theme", "dark").unwrap();
    w.db.execute_batch("DROP TABLE setlist_lines; PRAGMA user_version=15;")
        .unwrap();
    drop(w);
    let w = Workspace::open(&path).unwrap();
    assert!(w.song_lines().unwrap().is_empty());
    assert_eq!(w.setting("theme").unwrap().as_deref(), Some("dark"));
}

#[test]
fn schema_28_gains_source_names_that_last_while_a_channel_links_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let w = Workspace::open(&path).unwrap();
    w.db.execute_batch("DROP TABLE source_names; PRAGMA user_version=28;")
        .unwrap();
    drop(w);
    let mut w = Workspace::open(&path).unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let [linked, gone] = ["UC-linked", "UC-gone"].map(SourceId::youtube);
    let channel = Channel::new("Creator", vec![linked.clone()]);
    let _saved = archive.create_channel(&channel, &mut w).unwrap();
    assert_eq!(w.source_name(&linked).unwrap(), None);
    let named = SourceName {
        name: "Creator".into(),
        handle: Some("@creator".into()),
    };
    for source in [&linked, &gone] {
        w.name_source(source, &named).unwrap();
    }
    w.rebuild(archive.id(), archive.catalog()).unwrap();
    assert_eq!(w.source_name(&linked).unwrap(), Some(named));
    assert_eq!(w.source_name(&gone).unwrap(), None);
}

#[test]
fn schema_29_keeps_its_jobs_and_finds_them_by_state() {
    use crate::queue::{Origin, Purpose, State, enqueue};
    use crate::youtube::download::Quality;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    let item = Item::new("Video", None).id();
    let [save, mut record] = [Purpose::Media, Purpose::Record].map(|purpose| {
        let (quality, at) = (Quality::Best, Timestamp::UNIX_EPOCH);
        enqueue(&mut w, item, purpose, quality, Origin::User, at).unwrap()
    });
    record.state = State::Running;
    w.put_job(&mut record).unwrap();
    w.db.execute_batch("DROP INDEX jobs_by_state; PRAGMA user_version=29;")
        .unwrap();
    drop(w);
    let w = Workspace::open(&path).unwrap();
    let open = [State::Waiting, State::Running];
    assert_eq!(w.jobs_in(&open).unwrap(), [save, record.clone()]);
    assert_eq!(w.jobs_of(Purpose::Record, &open).unwrap(), [record]);
    for (condition, terms) in [
        ("state = ''", "(state=?)"),
        ("state = '' AND purpose = ''", "(state=? AND purpose=?)"),
    ] {
        let query = format!("SELECT record FROM jobs WHERE {condition} ORDER BY id");
        let plan: String = (w.db)
            .query_row(&format!("EXPLAIN QUERY PLAN {query}"), [], |row| row.get(3))
            .unwrap();
        let expected = format!("SEARCH jobs USING INDEX jobs_by_state {terms}");
        assert_eq!(plan, expected);
    }
}

#[test]
fn schema_30_keeps_its_discoveries_and_finds_the_new_and_airing_ones() {
    use crate::discovery::{Class, Listing, Sighting};
    use crate::queue::{Origin, Purpose, enqueue};
    use crate::youtube::catalog::Broadcast;
    use crate::youtube::download::Quality;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    let [followed, removed] = [0, 1].map(|_| Channel::new("Channel", vec![]).id());
    let at = Timestamp::UNIX_EPOCH;
    w.subscribe(followed, at).unwrap();
    let live = Some(Some(Broadcast::Live));
    let list = |w: &mut Workspace, channel, scanned, broadcast| {
        let item = Item::new("Video", None).id();
        let listing = Listing {
            channel,
            subscribed: at,
            scanned,
        };
        let sighting = Sighting {
            published: None,
            broadcast,
            aired: false,
            seen: at,
        };
        for changed in [true, false] {
            let writes = w.db.total_changes();
            let recorded = w.record_discovery(&listing, item, &sighting).unwrap();
            assert_eq!(recorded.changed(), changed);
            assert_eq!(w.db.total_changes() - writes, u64::from(changed));
        }
        enqueue(w, item, Purpose::Media, Quality::Best, Origin::User, at).unwrap();
        item
    };
    let baseline = list(&mut w, followed, false, None);
    let airing = list(&mut w, followed, false, live);
    let new = list(&mut w, followed, true, live);
    let elsewhere = list(&mut w, removed, true, live);
    w.broadcast_ended(new).unwrap();
    w.db.execute_batch("DROP INDEX airing_discoveries; PRAGMA user_version=30;")
        .unwrap();
    drop(w);

    let w = Workspace::open(&path).unwrap();
    let read = |item| w.discovery(item).unwrap().unwrap();
    assert_eq!(read(baseline).class, Class::Baseline);
    assert_eq!(w.airing_discoveries().unwrap(), [read(airing)]);
    let mut found = w.new_and_airing_discoveries().unwrap();
    found.sort_by_key(|discovery| discovery.item != airing);
    assert_eq!(found, [read(airing), read(new)]);
    let saves = w.waiting_saves_of_airing().unwrap();
    let saves: Vec<_> = saves.iter().map(|job| job.item).collect();
    assert_eq!(saves, [airing, elsewhere]);
    let plan: String = (w.db)
        .query_row(
            "EXPLAIN QUERY PLAN SELECT item FROM discoveries WHERE broadcast IS NOT NULL",
            [],
            |row| row.get(3),
        )
        .unwrap();
    assert!(plan.ends_with("INDEX airing_discoveries"), "{plan}");
}

#[test]
fn schema_32_finds_its_items_by_their_source_beside_an_unreadable_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let channel = Channel::new("Channel", vec![]);
    let _saved = archive.create_channel(&channel, &mut w).unwrap();
    let [first, broken, _] = [Some("first"), Some("second"), None].map(|video| {
        let item = Item::new("Video", video.map(SourceId::youtube));
        let _saved = archive
            .create_item(channel.id(), &item, None, &[], &mut w)
            .unwrap();
        item.id()
    });
    w.db.execute_batch("DROP INDEX items_by_source; PRAGMA user_version=32;")
        .unwrap();
    let damage = "UPDATE items SET record = '{' WHERE id = ?1";
    w.db.execute(damage, [broken.to_string()]).unwrap();
    drop(w);

    let mut w = Workspace::open(&path).unwrap();
    let found = w.items_by_source(&["first", "absent", "first"]).unwrap();
    assert_eq!(found, w.items_by_id(&[first]).unwrap());
    let plan: String = (w.db)
        .query_row(
            &format!(
                "EXPLAIN QUERY PLAN SELECT * FROM (SELECT {SOURCE} AS key, record FROM items)
                 WHERE key IN (SELECT value FROM json_each('[]'))"
            ),
            [],
            |row| row.get(3),
        )
        .unwrap();
    assert_eq!(plan, "SEARCH items USING INDEX items_by_source (<expr>=?)");

    assert!(w.items().is_err());
    archive.reindex(&mut w).unwrap();
    let found = w.items_by_source(&["second"]).unwrap();
    assert!(found.keys().eq([&broken]));
}

#[test]
fn schema_33_gains_a_place_for_the_scanned_folders() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut w = Workspace::open(&path).unwrap();
    archive.reindex(&mut w).unwrap();
    w.db.execute_batch(
        "DROP TABLE scanned_folders; DROP TABLE scanned_folders_scheme; PRAGMA user_version=33;",
    )
    .unwrap();
    drop(w);
    let mut w = Workspace::open(&path).unwrap();
    let changes = ScanChanges {
        scheme: "1".into(),
        unsure: true,
        gone: vec![],
        read: vec![ScannedFolder {
            folder: "channels/a/videos/b".into(),
            listing: vec![1],
            files: vec![2],
            transcript: None,
        }],
    };
    w.save_scan(archive.id(), &changes).unwrap();
    assert_eq!(w.scanned_paths(), ["channels/a/videos/b"]);
}

#[test]
fn schema_27_keeps_its_marks_and_gains_their_tab() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let w = Workspace::open(&path).unwrap();
    let item = Item::new("Video", None).id();
    w.db.execute_batch(&format!(
        "ALTER TABLE marks DROP COLUMN tab;
         INSERT INTO marks (item, members) VALUES ('{item}', 1);
         PRAGMA user_version=27;"
    ))
    .unwrap();
    drop(w);
    let mut w = Workspace::open(&path).unwrap();
    assert!(w.read_marks(None).unwrap()[&item].members);
    let streamed = Seen {
        tab: Some(Tab::Live),
        ..Seen::default()
    };
    assert!(w.note_marks(item, streamed).unwrap());
    assert_eq!(w.said_tab(item).unwrap(), Some(Tab::Live));
}

#[test]
fn facts_by_id_tell_what_all_facts_tell_of_those_items() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Workspace::open(dir.path().join("workspace.db")).unwrap();
    // Each of six items has another mix of a position, a schedule, a listing's marks and an info.
    let items: Vec<Item> = (0..6)
        .map(|n| {
            let mut item = Item::new(format!("Video {n}"), None);
            item.duration = Some(1200);
            item
        })
        .collect();
    let scheduled = "2026-12-19T08:00:00Z".parse().unwrap();
    for (n, item) in items.iter().enumerate() {
        if n % 2 == 0 {
            w.set_position(item.id(), 300.0).unwrap();
        }
        if n % 3 == 0 {
            w.note_schedule(item.id(), scheduled).unwrap();
        }
        if n < 3 {
            let seen = Seen {
                members: (n == 1).then_some(false),
                collaboration: Some(n == 2),
                tab: (n == 0).then_some(Tab::Shorts),
            };
            w.note_marks(item.id(), seen).unwrap();
        }
        if n % 4 != 0 {
            let info = Info {
                gaming: n % 2 == 1,
                tab: (n == 2).then_some(Tab::Live),
                members: true,
            };
            w.save_info(item.id(), "info.json", info).unwrap();
        }
    }
    let all = w.item_facts().unwrap();
    let told = |facts: &ItemFacts, item: &Item| {
        let id = item.id();
        let marks = facts.marks(id);
        (
            facts.dates.of(item),
            facts.watched(item),
            facts.played(id),
            marks,
        )
    };
    let gaming = w.gaming().unwrap();
    for asked in [&items[..0], &items[..3], &items[3..], &items[..]] {
        let mut ids: Vec<_> = asked.iter().map(Item::id).collect();
        ids.extend([Item::new("Unknown", None).id()]);
        ids.extend(asked.first().map(Item::id));
        let some = w.item_facts_of(&ids).unwrap();
        let dates = w.dates_of(&ids).unwrap();
        for item in &items {
            if asked.iter().any(|one| one.id() == item.id()) {
                assert_eq!(told(&some, item), told(&all, item), "{}", item.title);
                assert_eq!(dates.of(item), all.dates.of(item), "{}", item.title);
            } else {
                assert_eq!(told(&some, item), (None, None, None, Marks::default()));
            }
        }
        let expected: HashSet<_> = (gaming.iter().copied())
            .filter(|id| ids.contains(id))
            .collect();
        assert_eq!(w.gaming_of(&ids).unwrap(), expected);
    }
}

#[test]
fn a_write_inside_a_transaction_undoes_only_itself_and_lasts_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let add = |workspace: &mut Workspace, key: &str, commit: bool| -> Result<()> {
        let tx = workspace.write()?;
        tx.execute("INSERT INTO settings VALUES (?1, '')", [key])?;
        if commit {
            tx.commit()?;
        }
        Ok(())
    };
    let kept = |workspace: &Workspace| {
        ["before", "undone", "after"].map(|key| workspace.setting(key).unwrap().is_some())
    };
    let write = |workspace: &mut Workspace| {
        add(workspace, "before", true)?;
        add(workspace, "undone", false)?;
        add(workspace, "after", true)
    };
    let failed = workspace.atomically(|workspace| {
        write(workspace)?;
        assert_eq!(kept(workspace), [true, false, true]);
        Err::<(), _>(Error::DifferentArchive)
    });
    assert!(failed.is_err());
    assert_eq!(kept(&workspace), [false; 3]);
    workspace.atomically(write).unwrap();
    assert_eq!(kept(&workspace), [true, false, true]);
}

#[test]
fn a_job_that_fails_halfway_leaves_no_row() {
    use crate::queue::{Origin, Purpose, State, enqueue};
    use crate::youtube::download::Quality;

    let dir = tempfile::tempdir().unwrap();
    let mut w = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let item = Item::new("Video", None).id();
    let queue = |w: &mut Workspace| {
        let (quality, at) = (Quality::Best, Timestamp::UNIX_EPOCH);
        enqueue(w, item, Purpose::Chat, quality, Origin::User, at)
    };
    let rows = |w: &Workspace| -> u32 {
        (w.db)
            .query_row("SELECT count(*) FROM jobs", [], |row| row.get(0))
            .unwrap()
    };
    let refuse = "CREATE TEMP TRIGGER full BEFORE UPDATE ON jobs
                  BEGIN SELECT RAISE(ABORT, 'full'); END";
    w.db.execute_batch(refuse).unwrap();
    assert!(matches!(queue(&mut w), Err(Error::Database(_))));
    assert_eq!(rows(&w), 0);
    assert_eq!(w.job(item, Purpose::Chat).unwrap(), None);

    // A transaction around it that handles the error keeps no part of the job either.
    w.atomically(|w| {
        assert!(queue(w).is_err());
        w.set_setting("theme", "dark")
    })
    .unwrap();
    assert_eq!(w.setting("theme").unwrap().as_deref(), Some("dark"));
    assert_eq!(rows(&w), 0);

    w.db.execute_batch("DROP TRIGGER full").unwrap();
    let job = queue(&mut w).unwrap();
    assert_eq!(w.job(item, Purpose::Chat).unwrap(), Some(job.clone()));
    assert_eq!(w.jobs_in(&[State::Waiting]).unwrap(), [job]);
}

#[test]
fn schema_37_has_the_page_read_of_each_new_item_that_only_a_feed_listed() {
    use crate::archive::Published;
    use crate::discovery::{Listing, Sighting};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    archive.reindex(&mut w).unwrap();
    let at = Timestamp::UNIX_EPOCH;
    let [followed, removed] = ["Followed", "Removed"].map(|name| {
        let channel = Channel::new(name, vec![]);
        let _saved = archive.create_channel(&channel, &mut w).unwrap();
        channel.id()
    });
    w.subscribe(followed, at).unwrap();
    let mut list = |channel, after: i64, duration: Option<u32>| {
        let mut item = Item::new("Video", None);
        item.duration = duration;
        let _saved = (archive.create_item(channel, &item, None, &[], &mut w)).unwrap();
        let listing = Listing {
            channel,
            subscribed: at,
            scanned: true,
        };
        let published = at + jiff::SignedDuration::from_secs(after);
        let sighting = Sighting {
            published: Some(Published::Exact { at: published }),
            broadcast: None,
            aired: false,
            seen: at,
        };
        w.record_discovery(&listing, item.id(), &sighting).unwrap();
        item.id()
    };
    let unsure = list(followed, 1, None);
    list(followed, 1, Some(60));
    list(followed, -1, None);
    list(removed, 1, None);
    w.db.execute_batch("DROP TABLE waiting_rooms; PRAGMA user_version=37;")
        .unwrap();
    drop(w);

    let w = Workspace::open(&path).unwrap();
    assert_eq!(w.unread_rooms().unwrap(), [unsure].into());
    assert!(w.held_rooms().unwrap().is_empty());
    assert!(w.empty_rooms().unwrap().is_empty());
}
