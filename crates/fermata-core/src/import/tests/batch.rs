use super::*;

#[test]
fn attach_refines_listing_dates_without_changing_identity() {
    for (info, expected) in [
        (
            serde_json::json!({"upload_date":"20231114"}),
            Published::Day {
                on: date(2023, 11, 14),
            },
        ),
        (
            serde_json::json!({"timestamp":1700000000}),
            Published::Exact {
                at: jiff::Timestamp::from_second(1700000000).unwrap(),
            },
        ),
    ] {
        let fixture = Fixture::new();
        let id = fixture.catalog_item("Listing", VIDEO);
        let _ = fixture
            .archive
            .lock()
            .unwrap()
            .update_item(
                id,
                None,
                &[],
                &mut fixture.workspace.lock().unwrap(),
                |item| {
                    item.published = Some(Published::Approximate {
                        ago: 3,
                        unit: crate::archive::TimeUnit::Week,
                        observed: jiff::Timestamp::UNIX_EPOCH,
                    });
                },
            )
            .unwrap();
        let folder = fixture.sources();
        let stem = format!("Song [{VIDEO}]");
        fixture.clip(&folder.join(format!("{stem}.mp4")), 300);
        fs::write(folder.join(format!("{stem}.info.json")), info.to_string()).unwrap();
        let plan = fixture.plan(&[&folder]);
        assert_eq!(
            entry(&plan, &format!("{stem}.mp4")).verdict,
            Verdict::Attach { item: id }
        );
        fixture.run(&Batch::new(plan).unwrap());
        assert_eq!(fixture.item(id).0.published, Some(expected));
    }
}

#[test]
fn a_metadata_only_item_receives_the_media_and_keeps_its_identity() {
    let fixture = Fixture::new();
    let id = fixture.catalog_item("Catalog title", VIDEO);
    let dir = fixture.item_dir(id);
    let before = fs::read(dir.join("item.json")).unwrap();
    let folder = fixture.sources();
    let stem = format!("Song [{VIDEO}]");
    let source = fixture.clip(&folder.join(format!("{stem}.mp4")), 300);
    info_json(&folder, &stem, VIDEO, (CHANNEL_A, "Channel A"));

    let plan = fixture.plan(&[&folder]);
    let planned = entry(&plan, &format!("{stem}.mp4"));
    assert_eq!(planned.verdict, Verdict::Attach { item: id });
    assert_eq!(
        target_of(&plan, &format!("{stem}.mp4")),
        Target::Existing {
            channel: fixture.channel
        }
    );
    let elsewhere = plan.clone().move_entries(&[planned.id], Target::Unassigned);
    assert_eq!(elsewhere, plan);

    let states = fixture.run(&Batch::new(plan).unwrap());
    assert_eq!(
        states.values().next().unwrap().last().unwrap(),
        &format!("Done({id:?})")
    );
    assert_eq!(fixture.item_count(), 1);
    let dir = fixture.item_dir(id);
    let shelf = dir.parent().unwrap();
    assert!(
        shelf.ends_with("videos")
            && !shelf
                .with_file_name("catalog")
                .join(id.to_string())
                .exists()
    );
    let (item, file) = fixture.item(id);
    assert_eq!(item.title, format!("{stem} from info"));
    assert_eq!(item.description.as_deref(), Some("Line one\nLine two"));
    assert_eq!(item.representative(), item.versions().first());
    assert_eq!(item.imports[0].version, item.versions()[0].id);
    assert_eq!(fixture.packets(&file), fixture.packets(&source));
    assert_eq!(fs::read(dir.join("history/000001.json")).unwrap(), before);
    assert_eq!(
        attachments(&item),
        [("info.json".into(), AttachmentKind::Info)]
    );
}

#[test]
fn a_youtube_id_with_media_is_a_duplicate_and_repeats_in_a_plan_import_once() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let existing = done(fixture.import(
        &fixture.clip(&fixture.dir.path().join("old.mp4"), 200),
        Some(VIDEO),
    ));
    fixture.clip(&folder.join(format!("Again [{VIDEO}].mp4")), 300);
    fixture.clip(&folder.join(format!("Twice [{OTHER_VIDEO}].mp4")), 400);
    fs::create_dir(folder.join("again")).unwrap();
    fixture.clip(
        &folder.join(format!("again/Twice [{OTHER_VIDEO}].mkv")),
        500,
    );

    let plan = fixture.plan(&[&folder]);

    assert_eq!(
        entry(&plan, &format!("Again [{VIDEO}].mp4")).verdict,
        Verdict::Duplicate { item: existing }
    );
    let first = entry(&plan, &format!("Twice [{OTHER_VIDEO}].mp4"));
    let second = entry(&plan, &format!("Twice [{OTHER_VIDEO}].mkv"));
    let (first, second) = if first.verdict == Verdict::Ready {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(first.verdict, Verdict::Ready);
    assert_eq!(
        second.verdict,
        Verdict::DuplicateInBatch { first: first.id }
    );

    let ids: Vec<_> = plan.entries().map(|entry| entry.id).collect();
    let target = Target::Existing {
        channel: fixture.channel,
    };
    let batch = Batch::new(plan.move_entries(&ids, target)).unwrap();
    assert_eq!(batch.jobs().count(), 1);
    fixture.run(&batch);
    assert_eq!(fixture.item_count(), 2);
}

#[test]
fn rerunning_a_folder_imports_nothing_again() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let stem = format!("Song [{VIDEO}]");
    fixture.clip(&folder.join(format!("{stem}.mp4")), 300);
    info_json(&folder, &stem, VIDEO, (CHANNEL_A, "Channel A"));
    fixture.clip(&folder.join("home video.mp4"), 400);
    let everything = |plan: ImportPlan| {
        let ids: Vec<_> = plan.entries().map(|entry| entry.id).collect();
        let target = Target::Existing {
            channel: fixture.channel,
        };
        Batch::new(plan.move_entries(&ids, target)).unwrap()
    };
    fixture.run(&everything(fixture.plan(&[&folder])));
    let items = fixture.items();
    assert_eq!(items.len(), 2);
    fs::copy(
        folder.join("home video.mp4"),
        fixture.dir.path().join("renamed copy.mp4"),
    )
    .unwrap();

    let again = fixture.plan(&[&folder]);
    for entry in again.entries() {
        assert!(
            matches!(entry.verdict, Verdict::AlreadyImported { item } if items.values().any(|id| *id == item)),
            "{entry:?}"
        );
    }
    assert_eq!(everything(again).jobs().count(), 0);

    let copy = fixture.dir.path().join("renamed copy.mp4");
    let plan = fixture.plan(&[&copy]);
    let item = items["home video"];
    assert_eq!(
        plan.entries().next().unwrap().verdict,
        Verdict::AlreadyImported { item }
    );
    assert_eq!(everything(plan).jobs().count(), 0);
    // An import that no plan looked at is refused when it is published.
    let error = failed(fixture.import(&copy, None));
    assert!(
        matches!(error, ImportError::AlreadyImported(found) if found == item),
        "{error:?}"
    );
    assert_eq!(fixture.item_count(), 2);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn a_copy_of_another_picked_file_is_not_imported() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let original = fixture.clip(&folder.join("home video.mp4"), 300);
    fs::copy(&original, folder.join("home video (1).mp4")).unwrap();
    // The same size with another sound.
    let mut other = fs::read(&original).unwrap();
    let middle = other.len() / 2;
    other[middle] ^= 0xff;
    fs::write(folder.join("other video.mp4"), other).unwrap();

    let plan = fixture.plan(&[&folder]);
    let first = entry(&plan, "home video.mp4");
    let second = entry(&plan, "home video (1).mp4");
    let (first, second) = if first.verdict == Verdict::Ready {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(first.verdict, Verdict::Ready);
    assert_eq!(
        second.verdict,
        Verdict::DuplicateInBatch { first: first.id }
    );
    assert_eq!(entry(&plan, "other video.mp4").verdict, Verdict::Ready);

    let ids: Vec<_> = plan.entries().map(|entry| entry.id).collect();
    let target = Target::Existing {
        channel: fixture.channel,
    };
    let batch = Batch::new(plan.move_entries(&ids, target)).unwrap();
    assert_eq!(batch.jobs().count(), 2);
    fixture.run(&batch);
    assert_eq!(fixture.item_count(), 2);
}

#[test]
fn a_file_is_a_duplicate_only_of_an_entry_that_is_imported() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let plain = fixture.clip(&folder.join("plain.mp4"), 300);
    fs::copy(&plain, folder.join("Copy [abcdefghijk].mp4")).unwrap();
    fixture.clip(&folder.join("Other [abcdefghijk].mp4"), 400);

    // Whichever order the files are inspected in.
    for _ in 0..8 {
        let plan = fixture.plan(&[&folder]);
        for entry in plan.entries() {
            if let Verdict::DuplicateInBatch { first } = entry.verdict {
                let first = plan.entries().find(|other| other.id == first).unwrap();
                assert!(first.verdict.imports(), "{entry:?} after {first:?}");
            }
        }
        assert!(
            plan.entries()
                .any(|entry| entry.youtube_id.is_some() && entry.verdict.imports())
        );
    }
}

#[test]
fn cancelling_a_batch_stops_the_running_entry_and_the_queued_ones() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    for (number, tone) in [(1, 300), (2, 400), (3, 500)] {
        fixture.clip(&folder.join(format!("{number}.mp4")), tone);
    }
    let everything = |plan: ImportPlan| {
        let ids: Vec<_> = plan.entries().map(|entry| entry.id).collect();
        let target = Target::Existing {
            channel: fixture.channel,
        };
        Batch::new(plan.move_entries(&ids, target)).unwrap()
    };

    let plan = fixture.plan(&[&folder]);
    let second = entry(&plan, "2.mp4").id;
    let batch = everything(plan);
    let (_, cancel) = batch.jobs().find(|(id, _)| *id == second).unwrap();
    cancel.cancel();
    let states = fixture.run(&batch);
    assert_eq!(states[&second], ["Queued", "Cancelled"]);
    assert_eq!(fixture.item_count(), 2);

    let batch = everything(fixture.plan(&[&folder.join("2.mp4")]));
    let mut more = everything(fixture.plan(&[&fixture.video()]));
    let states = fixture.run_with(&batch, |_, status| {
        if matches!(status, Status::Copying { .. }) {
            batch.cancel().cancel();
        }
    });
    assert_eq!(states.values().next().unwrap().last().unwrap(), "Cancelled");
    more.cancel().cancel();
    let states = fixture.run(&more);
    assert_eq!(states.values().next().unwrap(), &["Queued", "Cancelled"]);
    more = everything(fixture.plan(&[&fixture.sources().join("clip.mp4")]));
    fixture.run(&more);
    assert_eq!(fixture.item_count(), 3);
    assert_eq!(fixture.staged_files(), 0);
}
