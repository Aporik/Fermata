use std::collections::BTreeMap;

use jiff::{SignedDuration, Timestamp};

use super::*;

fn start() -> Timestamp {
    "2026-12-01T00:00:00Z".parse().unwrap()
}

fn minutes(count: i64) -> Timestamp {
    start() + SignedDuration::from_mins(count)
}

impl Fixture {
    fn edit_user(&mut self, id: ItemId, at: Timestamp, edit: impl FnOnce(&mut UserWork)) {
        indexed(
            self.archive
                .edit_user_work(id, at, &mut self.workspace, edit),
        );
    }

    fn notes(&mut self, id: ItemId, at: Timestamp, notes: &str) {
        self.edit_user(id, at, |work| work.notes = notes.into());
    }

    /// The notes of each record in `history/user/`, oldest first.
    fn user_history(&self, id: ItemId) -> Vec<String> {
        let history = self.item_dir(id).join("history/user");
        let mut names: Vec<_> = fs::read_dir(&history)
            .map(|entries| entries.map(|entry| entry.unwrap().file_name()).collect())
            .unwrap_or_default();
        names.sort();
        names
            .into_iter()
            .map(|name| {
                let bytes = fs::read(history.join(name)).unwrap();
                parse::<UserWork>(&bytes).unwrap().notes
            })
            .collect()
    }

    fn collection_file(&self, id: CollectionId) -> PathBuf {
        self.archive.root().join(format!("collections/{id}.json"))
    }

    fn index_matches(&self) {
        let catalog = self.archive.catalog();
        assert_eq!(self.workspace.user_work().unwrap(), catalog.user_work);
        assert_eq!(self.workspace.collections().unwrap(), catalog.collections);
    }
}

#[test]
fn user_work_is_saved_beside_the_item_scanned_and_indexed() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Song", Some("video"));
    let media = fixture.staged("payload");
    indexed(
        fixture
            .archive
            .update_item(id, Some(&media), &[], &mut fixture.workspace, |_| {}),
    );
    let version = media.version().id;
    let clip = Clip::new("Chorus", version, 61.5, 92.0, start());
    let clip_id = clip.id();
    fixture.edit_user(id, start(), |work| {
        work.notes = "12:34 the best part\n".into();
        for tag in [" 歌枠 ", "うた", "ウタ", "", "a\tb"] {
            work.set_tag(tag, true);
        }
        work.add_clip(clip.clone());
    });
    let dir = fixture.item_dir(id);
    assert!(dir.join("user.json").is_file());
    assert!(!dir.join("history/user").exists());

    let fixture = fixture.reopen();
    let work = &fixture.archive.catalog().user_work[&id];
    assert_eq!(work.notes, "12:34 the best part\n");
    assert_eq!(work.tags(), ["歌枠", "うた", "a b"]);
    assert_eq!(work.clips(), [clip]);
    assert_eq!(work.clips()[0].id(), clip_id);
    assert_eq!(work.edited(), start());
    assert_eq!(fixture.archive.catalog().problems, []);
    let mut fixture = fixture;
    fixture.archive.reindex(&mut fixture.workspace).unwrap();
    fixture.index_matches();

    // An item edit leaves user work alone.
    let user = fs::read(dir.join("user.json")).unwrap();
    indexed(
        fixture
            .archive
            .update_item(id, None, &[], &mut fixture.workspace, |item| {
                item.title = "Renamed".into();
            }),
    );
    assert_eq!(fs::read(dir.join("user.json")).unwrap(), user);
    fixture.index_matches();
}

#[test]
fn a_record_with_an_earlier_builds_favorite_mark_reads_and_loses_it_at_the_next_edit() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Video", None);
    fixture.notes(id, start(), "first");
    let path = fixture.item_dir(id).join("user.json");
    let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["favorite"] = true.into();
    fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();

    let mut fixture = fixture.reopen();
    assert_eq!(fixture.archive.catalog().problems, []);
    fixture.archive.reindex(&mut fixture.workspace).unwrap();
    fixture.index_matches();
    fixture.notes(id, minutes(1), "second");
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["notes"], "second");
    assert_eq!(saved.get("favorite"), None);
}

#[test]
fn a_built_in_tag_is_kept_by_its_key_and_stays_off_once_taken_off() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Video", None);
    let saved = |fixture: &Fixture| -> serde_json::Value {
        let path = fixture.item_dir(id).join("user.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    fixture.edit_user(id, start(), |work| work.set_tag("mv", false));
    assert_eq!(saved(&fixture)["removed_tags"], serde_json::json!(["mv"]));
    fixture.edit_user(id, start(), |work| {
        work.set_tag("ＭＶ", true);
        work.set_tag("Night", true);
        work.set_tag("Singing", true);
    });
    assert_eq!(saved(&fixture)["tags"], serde_json::json!(["mv", "Night"]));
    // A video is an MV or a cover, never both.
    assert_eq!(
        saved(&fixture)["removed_tags"],
        serde_json::json!(["cover"])
    );
    fixture.edit_user(id, start(), |work| {
        work.set_tag("Cover", true);
        work.set_tag("night", false);
    });
    assert_eq!(saved(&fixture)["tags"], serde_json::json!(["cover"]));
    assert_eq!(saved(&fixture)["removed_tags"], serde_json::json!(["mv"]));
    let fixture = fixture.reopen();
    assert_eq!(fixture.archive.catalog().problems, []);
    let work = &fixture.archive.catalog().user_work[&id];
    assert_eq!(work.choice("mv"), Some(false));
    assert_eq!(work.choice("chat"), None);
}

#[test]
fn edits_within_ten_minutes_of_each_other_keep_one_replaced_record() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Video", None);
    fixture.notes(id, minutes(0), "a");
    fixture.notes(id, minutes(5), "b");
    fixture.notes(id, minutes(14), "c");
    assert_eq!(fixture.user_history(id), Vec::<String>::new());
    // 10 minutes after the last edit starts a new run, keeping the record from before it.
    fixture.notes(id, minutes(24), "d");
    fixture.notes(id, minutes(30), "e");
    assert_eq!(fixture.user_history(id), ["c"]);
    // A clock that went back counts the same distance.
    fixture.notes(id, minutes(-60), "f");
    assert_eq!(fixture.user_history(id), ["c", "e"]);
    assert_eq!(fixture.archive.catalog().user_work[&id].notes, "f");
    assert_eq!(
        fixture.archive.catalog().user_work[&id].edited(),
        minutes(-60)
    );

    // An edit that changes nothing writes nothing, not even its time.
    let before = fs::read(fixture.item_dir(id).join("user.json")).unwrap();
    fixture.notes(id, minutes(100), "f");
    fixture.edit_user(id, minutes(100), |work| work.set_tag("", true));
    assert_eq!(
        fs::read(fixture.item_dir(id).join("user.json")).unwrap(),
        before
    );
    assert_eq!(fixture.user_history(id), ["c", "e"]);

    // Nothing to save creates no record.
    let other = fixture.add_item("Other", None);
    fixture.edit_user(other, start(), |work| work.set_tag("", true));
    assert!(!fixture.item_dir(other).join("user.json").exists());
    assert!(!fixture.archive.catalog().user_work.contains_key(&other));
    fixture.index_matches();
}

#[test]
fn an_interrupted_user_edit_leaves_one_complete_record_and_can_be_retried() {
    for (joined, steps) in [
        (
            false,
            &[
                Step::RevisionWritten,
                Step::RevisionPublished,
                Step::RecordWritten,
                Step::RecordPublished,
            ][..],
        ),
        (true, &[Step::RecordWritten, Step::RecordPublished][..]),
    ] {
        for &step in steps {
            let mut fixture = Fixture::new();
            let id = fixture.add_item("Video", None);
            fixture.notes(id, start(), "old");
            let at = minutes(if joined { 1 } else { 60 });
            let edit = |fixture: &mut Fixture| {
                fixture
                    .archive
                    .edit_user_work(id, at, &mut fixture.workspace, |work| {
                        work.notes = "new".into();
                    })
            };

            fixture.archive.interrupt = Some(step);
            assert!(edit(&mut fixture).is_err(), "{step:?}");
            assert_eq!(fixture.workspace.user_work().unwrap()[&id].notes, "old");

            let mut fixture = fixture.reopen();
            let committed = step == Step::RecordPublished;
            let notes = &fixture.archive.catalog().user_work[&id].notes;
            assert_eq!(notes, if committed { "new" } else { "old" }, "{step:?}");
            assert_eq!(fixture.archive.catalog().problems, []);

            fixture.archive.interrupt = None;
            indexed(edit(&mut fixture));
            let mut fixture = fixture.reopen();
            fixture.archive.reindex(&mut fixture.workspace).unwrap();
            assert_eq!(fixture.archive.catalog().user_work[&id].notes, "new");
            assert_eq!(fixture.archive.catalog().problems, []);
            let kept: &[&str] = if joined { &[] } else { &["old"] };
            assert_eq!(fixture.user_history(id), kept, "{step:?}");
            fixture.index_matches();
        }
    }
}

#[test]
fn a_new_clip_names_a_listed_version_and_an_old_one_outlives_its_version() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Video", None);
    let first = fixture.staged("first");
    indexed(
        fixture
            .archive
            .update_item(id, Some(&first), &[], &mut fixture.workspace, |_| {}),
    );
    let second = fixture.staged("second");
    indexed(
        fixture
            .archive
            .update_item(id, Some(&second), &[], &mut fixture.workspace, |_| {}),
    );
    let unknown = fixture.staged("unknown").version().id;
    let result = fixture
        .archive
        .edit_user_work(id, start(), &mut fixture.workspace, |work| {
            work.add_clip(Clip::new("Lost", unknown, 0.0, 1.0, start()));
        });
    assert!(matches!(result, Err(Error::UnknownVersion(v)) if v == unknown));
    let result = fixture
        .archive
        .edit_user_work(id, start(), &mut fixture.workspace, |work| {
            work.add_clip(Clip::new(
                "Backwards",
                second.version().id,
                5.0,
                5.0,
                start(),
            ));
        });
    assert!(
        matches!(result, Err(Error::InvalidRecord { .. })),
        "{result:?}"
    );
    assert!(!fixture.item_dir(id).join("user.json").exists());

    let clip = Clip::new("Intro", second.version().id, 0.0, 30.0, start());
    let clip_id = clip.id();
    fixture.edit_user(id, start(), |work| work.add_clip(clip));
    indexed(fixture.archive.discard(
        id,
        &[second.version().id],
        Reason::Requested,
        &mut fixture.workspace,
        |item| assert!(item.set_representative(first.version().id)),
    ));
    indexed(fixture.archive.delete_trash(
        &[format!("trash/{}", second.version().id_name())],
        &mut fixture.workspace,
    ));
    fixture.edit_user(id, minutes(1), |work| {
        work.clip_mut(clip_id).unwrap().name = "Opening".into();
    });
    let clip = &fixture.archive.catalog().user_work[&id].clips()[0];
    assert_eq!(
        (clip.name.as_str(), clip.version),
        ("Opening", second.version().id)
    );
    fixture.edit_user(id, minutes(2), |work| assert!(work.remove_clip(clip_id)));
    assert_eq!(fixture.archive.catalog().user_work[&id].clips(), []);
}

#[test]
fn a_clip_keeps_when_it_was_made_and_an_earlier_builds_clip_has_no_time() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Video", None);
    let media = fixture.staged("payload");
    indexed(
        fixture
            .archive
            .update_item(id, Some(&media), &[], &mut fixture.workspace, |_| {}),
    );
    let version = media.version().id;
    let old = Clip::new("Old", version, 0.0, 30.0, start());
    let old_id = old.id();
    fixture.edit_user(id, start(), |work| work.add_clip(old));
    let path = fixture.item_dir(id).join("user.json");
    let saved =
        || -> serde_json::Value { serde_json::from_slice(&fs::read(&path).unwrap()).unwrap() };
    let mut record = saved();
    assert_eq!(record["format"], 1);
    assert_eq!(record["clips"][0]["created"], "2026-12-01T00:00:00Z");
    // As an earlier build saved it.
    let clip = record["clips"][0].as_object_mut().unwrap();
    clip.remove("created");
    fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();

    let mut fixture = fixture.reopen();
    assert_eq!(fixture.archive.catalog().problems, []);
    fixture.archive.reindex(&mut fixture.workspace).unwrap();
    fixture.index_matches();
    let new = Clip::new("New", version, 5.0, 6.0, minutes(20));
    let new_id = new.id();
    fixture.edit_user(id, minutes(20), |work| work.add_clip(new));
    fixture.edit_user(id, minutes(40), |work| {
        work.clip_mut(old_id).unwrap().name = "Old again".into();
        work.clip_mut(new_id).unwrap().name = "New again".into();
        work.notes = "notes".into();
    });
    let record = saved();
    assert_eq!(record["format"], 1);
    assert_eq!(record["clips"][0].get("created"), None);
    assert_eq!(record["clips"][1]["created"], "2026-12-01T00:20:00Z");
    let clips = fixture.archive.catalog().user_work[&id].clips();
    let made: Vec<_> = (clips.iter())
        .map(|clip| (clip.name.as_str(), clip.created()))
        .collect();
    assert_eq!(
        made,
        [("Old again", None), ("New again", Some(minutes(20)))]
    );
    fixture.index_matches();
}

#[test]
fn a_damaged_user_record_is_reported_and_never_replaced() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Video", None);
    let other = fixture.add_item("Other", None);
    fixture.notes(other, start(), "theirs");
    let dir = fixture.item_dir(id);
    let moved = fs::read(fixture.item_dir(other).join("user.json")).unwrap();
    for contents in [b"{".to_vec(), moved] {
        fs::write(dir.join("user.json"), &contents).unwrap();
        fixture.archive.rescan().unwrap();
        let catalog = fixture.archive.catalog();
        assert!(catalog.items.contains_key(&id));
        assert!(!catalog.user_work.contains_key(&id));
        assert_eq!(catalog.problems.len(), 1);
        assert!(matches!(
            catalog.problems[0].kind,
            ProblemKind::InvalidRecord(_)
        ));
        assert_eq!(
            catalog.problems[0].folders,
            [format!("{}/user.json", catalog.items[&id].folder)]
        );
        let result = fixture
            .archive
            .edit_user_work(id, start(), &mut fixture.workspace, |work| {
                work.notes = "mine".into();
            });
        assert!(result.is_err());
        assert_eq!(fs::read(dir.join("user.json")).unwrap(), contents);
    }
    assert!(!Attachment::is_valid_name("User.json"));
}

#[test]
fn collections_are_saved_edited_and_deleted_in_the_archive_root() {
    let mut fixture = Fixture::new();
    let first = fixture.add_item("First", None);
    let second = fixture.add_item("Second", None);
    let collection = Collection::new("Mix", vec![first, second], start());
    let id = collection.id();
    indexed(
        fixture
            .archive
            .create_collection(&collection, &mut fixture.workspace),
    );
    indexed(
        fixture
            .archive
            .create_collection(&collection, &mut fixture.workspace),
    );
    indexed(
        fixture
            .archive
            .edit_collection(id, &mut fixture.workspace, |collection| {
                collection.name = "Best".into();
                collection.set_items(vec![second, first], collection.added().clone());
            }),
    );
    assert!(matches!(
        fixture.archive.create_collection(&collection, &mut fixture.workspace),
        Err(Error::CollectionExists(existing)) if existing == id
    ));
    let result = fixture
        .archive
        .edit_collection(id, &mut fixture.workspace, |collection| {
            collection.set_items(vec![second, first, first], BTreeMap::new());
        });
    assert!(
        matches!(result, Err(Error::InvalidRecord { .. })),
        "{result:?}"
    );

    let mut fixture = fixture.reopen();
    let saved = &fixture.archive.catalog().collections[&id];
    assert_eq!(saved.name, "Best");
    assert_eq!(saved.items(), [second, first]);
    assert_eq!(saved.added()[&first], start());
    fixture.archive.reindex(&mut fixture.workspace).unwrap();
    fixture.index_matches();

    // Files that hold no collection are reported and left alone.
    let other = Collection::new("Other", vec![], start());
    let misnamed = fixture
        .collection_file(other.id())
        .with_file_name("copy.json");
    fs::write(&misnamed, serialize(&other)).unwrap();
    fs::write(fixture.collection_file(other.id()), "{").unwrap();
    fs::write(misnamed.with_file_name("notes.txt"), "kept").unwrap();
    // Only the name Fermata writes counts, so a delete never leaves the record behind.
    let third = Collection::new("Third", vec![], start());
    let upper = format!("{}.json", third.id().to_string().to_uppercase());
    fs::write(misnamed.with_file_name(upper), serialize(&third)).unwrap();
    fixture.archive.rescan().unwrap();
    let problems = &fixture.archive.catalog().problems;
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(
        problems
            .iter()
            .all(|problem| matches!(problem.kind, ProblemKind::InvalidRecord(_)))
    );
    assert_eq!(fixture.archive.catalog().collections.len(), 1);

    indexed(
        fixture
            .archive
            .delete_collection(id, &mut fixture.workspace),
    );
    assert!(!fixture.collection_file(id).exists());
    assert!(fixture.archive.catalog().collections.is_empty());
    fixture.index_matches();
    assert!(matches!(
        fixture.archive.delete_collection(id, &mut fixture.workspace),
        Err(Error::UnknownCollection(missing)) if missing == id
    ));
    assert_eq!(fixture.archive.catalog().items.len(), 2);
}

#[test]
fn a_collection_from_an_earlier_build_is_dated_only_by_the_edit_that_adds() {
    let mut fixture = Fixture::new();
    let old = fixture.add_item("Old", None);
    let new = fixture.add_item("New", None);
    let id = Collection::new("", vec![], start()).id();
    let bytes = format!(
        "{{\n  \"format\": 1,\n  \"id\": \"{id}\",\n  \"name\": \"Mix\",\n  \"items\": [\n    \"{old}\"\n  ]\n}}\n"
    );
    let path = fixture.collection_file(id);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &bytes).unwrap();

    let mut fixture = fixture.reopen();
    fixture.archive.reindex(&mut fixture.workspace).unwrap();
    fixture.index_matches();
    let mut edit = |change: &dyn Fn(&mut Collection)| {
        indexed(
            fixture
                .archive
                .edit_collection(id, &mut fixture.workspace, change),
        );
        fs::read_to_string(&path).unwrap()
    };
    assert_eq!(edit(&|_| {}), bytes);
    assert_eq!(
        edit(&|collection| collection.name = "Best".into()),
        bytes.replace("Mix", "Best")
    );

    // Only the new item gets a time, and the old one keeps having none.
    let dated = edit(&|collection| {
        collection.set_items(vec![old, new], [(new, minutes(1))].into());
    });
    let record: serde_json::Value = serde_json::from_str(&dated).unwrap();
    assert_eq!(record["format"], 2);
    assert_eq!(
        record["added"],
        serde_json::json!({ new.to_string(): "2026-12-01T00:01:00Z" })
    );
    // An item that leaves takes its time along.
    let undated = edit(&|collection| {
        collection.set_items(vec![old], collection.added().clone());
    });
    assert_eq!(undated, bytes.replace("Mix", "Best"));
    fixture.index_matches();

    let reject = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut record = record.clone();
        change(&mut record);
        assert!(parse::<Collection>(record.to_string().as_bytes()).is_err());
    };
    reject(&|record| record["format"] = 1.into());
    reject(&|record| record["added"] = serde_json::json!({}));
    reject(&|record| record["items"] = serde_json::json!([old]));
    assert!(matches!(
        parse::<Collection>(dated.replace("\"format\": 2", "\"format\": 3").as_bytes()),
        Err(RecordError::Newer(3))
    ));
}

#[test]
fn an_interrupted_collection_write_leaves_one_complete_record_and_can_be_retried() {
    for (operation, step) in [
        ("create", Step::RecordWritten),
        ("create", Step::RecordPublished),
        ("edit", Step::RecordWritten),
        ("edit", Step::RecordPublished),
        ("delete", Step::Deleted),
    ] {
        let mut fixture = Fixture::new();
        let item = fixture.add_item("Video", None);
        let collection = Collection::new("Old", vec![item], start());
        let id = collection.id();
        if operation != "create" {
            indexed(
                fixture
                    .archive
                    .create_collection(&collection, &mut fixture.workspace),
            );
        }
        let run = |fixture: &mut Fixture| {
            let workspace = &mut fixture.workspace;
            match operation {
                "create" => fixture.archive.create_collection(&collection, workspace),
                "edit" => fixture
                    .archive
                    .edit_collection(id, workspace, |collection| {
                        collection.name = "New".into();
                    }),
                _ => fixture.archive.delete_collection(id, workspace),
            }
        };

        fixture.archive.interrupt = Some(step);
        assert!(run(&mut fixture).is_err(), "{operation} {step:?}");
        let mut fixture = fixture.reopen();
        assert_eq!(fixture.archive.catalog().problems, []);
        let name = |fixture: &Fixture| {
            (fixture.archive.catalog().collections.get(&id)).map(|c| c.name.clone())
        };
        let committed = matches!(step, Step::RecordPublished | Step::Deleted);
        let expected = match (operation, committed) {
            ("create", false) | ("delete", true) => None,
            ("edit", true) => Some("New".to_owned()),
            _ => Some("Old".to_owned()),
        };
        assert_eq!(name(&fixture), expected, "{operation} {step:?}");

        fixture.archive.interrupt = None;
        if !(operation == "delete" && committed) {
            indexed(run(&mut fixture));
        }
        let mut fixture = fixture.reopen();
        fixture.archive.reindex(&mut fixture.workspace).unwrap();
        let expected = match operation {
            "create" => Some("Old".to_owned()),
            "edit" => Some("New".to_owned()),
            _ => None,
        };
        assert_eq!(name(&fixture), expected, "{operation} {step:?}");
        assert_eq!(fixture.archive.catalog().problems, []);
        fixture.index_matches();
    }
}

#[test]
fn a_disconnected_archive_browses_user_work_and_collections() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Video", None);
    fixture.edit_user(id, start(), |work| work.set_tag("Live", true));
    let collection = Collection::new("Mix", vec![id], start());
    indexed(
        fixture
            .archive
            .create_collection(&collection, &mut fixture.workspace),
    );
    let disconnected = Archive::disconnected(fixture.dir.path().join("absent"), &fixture.workspace)
        .unwrap()
        .unwrap();
    let catalog = disconnected.catalog();
    assert_eq!(catalog.user_work[&id].tags(), ["Live"]);
    assert_eq!(catalog.collections[&collection.id()], collection);
}

#[test]
fn a_hidden_item_keeps_the_mark_and_an_item_shown_again_leaves_none() {
    let mut fixture = Fixture::new();
    let id = fixture.add_item("Video", None);
    let path = fixture.item_dir(id).join("user.json");
    fixture.notes(id, start(), "plain");

    fixture.edit_user(id, minutes(1), |work| work.hidden = true);
    let mut fixture = fixture.reopen();
    fixture.archive.reindex(&mut fixture.workspace).unwrap();
    assert!(fixture.archive.catalog().is_hidden(id));
    assert!(fixture.workspace.hidden().unwrap().contains(&id));
    assert!(fixture.workspace.is_hidden(id).unwrap());

    fixture.edit_user(id, minutes(2), |work| work.hidden = false);
    let shown = fs::read_to_string(&path).unwrap();
    assert!(!shown.contains("hidden"), "{shown}");
    assert_eq!(fixture.workspace.hidden().unwrap().len(), 0);
    assert!(!fixture.workspace.is_hidden(id).unwrap());
}
