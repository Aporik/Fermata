use super::*;
use fermata_core::MediaKind;
use fermata_core::archive::{Archive, Channel, Item, Live, Origin, SourceId};
use fermata_core::queue::setlists;
use jiff::Timestamp;
use std::collections::HashMap;

#[test]
fn automatic_only_after_settlement_and_never_after_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let archive = Archive::create(dir.path().join("archive")).unwrap();
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    let item = Item::new("Singing", Some(SourceId::youtube("synthetic")));
    let version = {
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let channel = Channel::new("Fixture", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let media = archive
            .stage_media(MediaKind::Audio, Origin::Recording)
            .unwrap();
        std::fs::write(media.path(), b"synthetic").unwrap();
        let mut provisional = item.clone();
        provisional.live = Some(Live::Provisional);
        let _ = archive
            .create_item(
                channel.id(),
                &provisional,
                Some(&media),
                &[],
                &mut workspace,
            )
            .unwrap();
        setlists::sync(&archive, &mut workspace, Timestamp::now()).unwrap();
        workspace.set_automation(true).unwrap();
        media.version().id
    };
    assert!(automatic(&library).is_none());
    {
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let _ = archive
            .update_item(item.id(), None, &[], &mut workspace, |r| {
                r.live = Some(Live::Settled)
            })
            .unwrap();
        setlists::sync(&archive, &mut workspace, Timestamp::now()).unwrap();
        workspace.set_automation(false).unwrap();
    }
    assert!(automatic(&library).is_none());
    lock(&library.workspace).set_automation(true).unwrap();
    let (id, input) = automatic(&library).unwrap();
    assert_eq!(input, AudioInput::Local(version));
    let jobs = &library.detection;
    // Stand in for the sleeping update worker, so no network is used.
    let (_hold, wait) = std::sync::mpsc::channel::<()>();
    *lock(&jobs.fetch) = Some(thread::spawn(move || {
        let _ = wait.recv();
    }));
    jobs.enqueue(&library, id, input.clone(), false).unwrap();
    assert!(!lock(&library.workspace).audio_attempted(&input).unwrap());
    jobs.available.store(true, Ordering::Release);
    jobs.enqueue(&library, id, input.clone(), false).unwrap();
    let stop = Cancel::default();
    let (_, false, cancel) = jobs.take(id, &stop).unwrap() else {
        panic!("expected automatic job")
    };
    assert!(jobs.take(id, &stop).is_none());
    stop.cancel();
    assert!(cancel.is_cancelled());
    jobs.update(id, SingingStage::Cancelled);
    assert!(automatic(&library).is_none());
    assert!(lock(&library.workspace).audio_attempted(&input).unwrap());
    assert!(lock(&library.archive).catalog().music.setlists.is_empty());
}

#[test]
fn the_singing_tag_in_tags_decides_automatic_detection() {
    use fermata_core::music::{Edit, On, UserSongs, apply};

    let dir = tempfile::tempdir().unwrap();
    let archive = Archive::create(dir.path().join("archive")).unwrap();
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    let settled = |title: &str, video: &str| {
        let mut item = Item::new(title, Some(SourceId::youtube(video)));
        item.live = Some(Live::Settled);
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let channel = Channel::new("Fixture", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let media = archive
            .stage_media(MediaKind::Audio, Origin::Recording)
            .unwrap();
        std::fs::write(media.path(), b"synthetic").unwrap();
        let _ = archive
            .create_item(channel.id(), &item, Some(&media), &[], &mut workspace)
            .unwrap();
        item.id()
    };
    let plain = settled("Chatting", "plain000001");
    let titled = settled("【歌枠】Night", "titled00001");
    let sync = || {
        let archive = lock(&library.archive);
        setlists::sync(&archive, &mut lock(&library.workspace), Timestamp::now()).unwrap();
    };
    sync();
    lock(&library.workspace).set_automation(true).unwrap();
    assert_eq!(automatic(&library).map(|(id, _)| id), Some(titled));
    // Tags turn the title's suggestion off and a plain title's tag on.
    let tag = |item, on| {
        let mut archive = lock(&library.archive);
        let catalog = archive.catalog();
        let draft = apply(
            &catalog.items[&item].record,
            None,
            catalog.music.setlists.get(&item),
            &UserSongs::new([]),
            Edit::Singing { on },
            &fermata_core::music::tracks::Bar::clock(On::Item),
        )
        .unwrap();
        let _ = archive
            .save_setlist(draft, Timestamp::now(), &mut lock(&library.workspace))
            .unwrap();
    };
    tag(titled, false);
    tag(plain, true);
    sync();
    assert_eq!(automatic(&library).map(|(id, _)| id), Some(plain));
}

#[test]
fn installed_detector_resumes_the_remaining_hour_then_checks_daily() {
    use super::super::{DAY, asset};
    let dir = tempfile::tempdir().unwrap();
    let checked = std::fs::File::create(dir.path().join("checked")).unwrap();
    let hour = Duration::from_secs(3600);
    checked
        .set_modified(std::time::SystemTime::now() - 23 * hour)
        .unwrap();
    drop(checked);
    let available = AtomicBool::default();
    let mut waits = Vec::new();
    let mut requests = 0;
    maintain(
        &available,
        &AtomicBool::default(),
        || {
            let delay = asset::attempt(dir.path(), MusicAsset::Detector, Some(2), || {
                requests += 1;
                Ok(None)
            })
            .unwrap();
            (true, delay)
        },
        |delay| {
            assert!(available.load(Ordering::Acquire));
            waits.push(delay);
            super::super::tests::due(dir.path());
            waits.len() < 2
        },
    );
    assert_eq!(requests, 1);
    assert!((hour - Duration::from_secs(10)..=hour).contains(&waits[0]));
    assert_eq!(waits[1], DAY);
}

#[test]
fn a_failed_open_interrupts_the_daily_wait_but_preserves_download_backoff() {
    let jobs = Detection::new(PathBuf::new());
    jobs.backing_off.store(true, Ordering::Release);
    jobs.invalidate();
    assert!(jobs.backing_off.load(Ordering::Acquire));

    jobs.available.store(true, Ordering::Release);
    jobs.invalidate();
    assert!(!jobs.available.load(Ordering::Acquire));
    assert!(!jobs.backing_off.load(Ordering::Acquire));
}

#[test]
fn a_singing_transcript_waits_while_its_detection_is_due_or_running() {
    let dir = tempfile::tempdir().unwrap();
    let archive = Archive::create(dir.path().join("archive")).unwrap();
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    let mut item = Item::new("【歌枠】Night", Some(SourceId::youtube("titled00001")));
    item.live = Some(Live::Settled);
    let version = {
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let channel = Channel::new("Fixture", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let media = archive
            .stage_media(MediaKind::Audio, Origin::Download)
            .unwrap();
        std::fs::write(media.path(), b"synthetic").unwrap();
        let _ = archive
            .create_item(channel.id(), &item, Some(&media), &[], &mut workspace)
            .unwrap();
        workspace.set_automation(true).unwrap();
        workspace.transcript_media(item.id()).unwrap();
        workspace.transcript_due(&archive, item.id()).unwrap();
        // No setlist sync has run yet, so no setlist check lists the item.
        media.version().id
    };
    let runnable = || {
        let singing = |items: &[ItemId]| singing(&library, items);
        crate::speech::jobs::next(&library, || true, singing).map(|r| r.item)
    };
    let jobs = &library.detection;
    // Stand in for the update worker, so no network is used.
    let (_hold, wait) = std::sync::mpsc::channel::<()>();
    *lock(&jobs.fetch) = Some(thread::spawn(move || {
        let _ = wait.recv();
    }));
    // The detector downloads, so detection is due.
    assert_eq!(runnable(), None);
    // A detector that waits to retry its download holds nothing back.
    jobs.backing_off.store(true, Ordering::Release);
    assert_eq!(runnable(), Some(item.id()));
    jobs.available.store(true, Ordering::Release);
    assert_eq!(runnable(), None);
    // Running counts as due until it ends.
    let input = AudioInput::Local(version);
    jobs.enqueue(&library, item.id(), input.clone(), false)
        .unwrap();
    let _ = jobs.take(item.id(), &Cancel::default()).unwrap();
    assert_eq!(runnable(), None);
    let result = AudioResult {
        model_version: 2,
        audio: fermata_core::music::detection::Analysis {
            duration: 60.0,
            spans: vec![],
        },
    };
    lock(&library.workspace)
        .save_audio(&input, &result)
        .unwrap();
    jobs.update(item.id(), SingingStage::Done { songs: 0 });
    assert_eq!(runnable(), Some(item.id()));
}

#[test]
fn only_a_running_fetch_can_hold_a_job_for_the_model() {
    let detection = Detection::new(PathBuf::new());
    assert!(!detection.waits_for_package());
    let (send, receive) = std::sync::mpsc::channel();
    *lock(&detection.fetch) = Some(thread::spawn(move || {
        let _ = receive.recv();
    }));
    assert!(detection.waits_for_package());
    detection.backing_off.store(true, Ordering::Release);
    assert!(!detection.waits_for_package());
    detection.backing_off.store(false, Ordering::Release);
    detection.available.store(true, Ordering::Release);
    assert!(!detection.waits_for_package());
    send.send(()).unwrap();
    lock(&detection.fetch).take().unwrap().join().unwrap();
}

#[test]
fn manual_detection_goes_first_then_oldest() {
    let jobs = Detection::new(PathBuf::new());
    let ids: HashMap<&str, ItemId> = ["old", "manual", "new"]
        .into_iter()
        .map(|video| (video, Item::new(video, None).id()))
        .collect();
    let job = |manual, queued, video: &str| Job {
        manual,
        queued,
        input: AudioInput::Remote {
            video: video.into(),
            duration: None,
        },
        cancel: Cancel::default(),
        status: SingingJob {
            item: ids[video],
            version: None,
            title: video.into(),
            duration: None,
            stage: SingingStage::Queued,
        },
    };
    lock(&jobs.jobs).extend([
        job(false, 1, "old"),
        job(true, 3, "manual"),
        job(false, 2, "new"),
    ]);
    let none = HashSet::new();
    assert_eq!(jobs.first(&none), Some((ids["manual"], true, 3)));
    // A held item waits while the others go first.
    let held = HashSet::from([ids["manual"]]);
    assert_eq!(jobs.first(&held), Some((ids["old"], false, 1)));
    let stop = Cancel::default();
    let order: Vec<_> = std::iter::from_fn(|| jobs.take(jobs.first(&none)?.0, &stop))
        .map(|(input, ..)| input)
        .collect();
    let video = |input: &AudioInput| match input {
        AudioInput::Remote { video, .. } => video.clone(),
        AudioInput::Local(_) => unreachable!(),
    };
    assert_eq!(
        order.iter().map(video).collect::<Vec<_>>(),
        ["manual", "old", "new"]
    );
}

#[test]
fn the_oldest_ready_manual_job_wins_across_all_three_queues() {
    use fermata_core::index::{SummaryRequest, TranscriptRequest};
    let item = Item::new("Fixture", None).id();
    let t = TranscriptRequest {
        item,
        manual: true,
        queued: 4,
    };
    let s = SummaryRequest {
        item,
        manual: true,
        regenerate: false,
        queued: 3,
    };
    assert_eq!(
        first_ready(Some((item, false, 1)), Some(t), Some(s)),
        Some(Work::Summarize(s))
    );
    assert_eq!(
        first_ready(Some((item, true, 2)), Some(t), Some(s)),
        Some(Work::Detect(item, true))
    );
    assert_eq!(
        first_ready(Some((item, false, 1)), Some(t), None),
        Some(Work::Transcribe(t))
    );
    let s = SummaryRequest { manual: false, ..s };
    assert_eq!(
        first_ready(Some((item, false, 5)), None, Some(s)),
        Some(Work::Summarize(s))
    );
}

#[test]
fn detection_starts_on_the_post_live_replay_and_runs_again_on_the_vod() {
    use fermata_core::archive::{Reason, Span};
    use fermata_core::promotion::{self, Probe, Watch};

    let dir = tempfile::tempdir().unwrap();
    let archive = Archive::create(dir.path().join("archive")).unwrap();
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    let mut item = Item::new("【歌枠】Night", Some(SourceId::youtube("synthetic02")));
    item.live = Some(Live::Provisional);
    let id = item.id();
    let whole = vec![Span {
        at: 0.0,
        broadcast: 0.0,
        length: 60.0,
        estimated: false,
    }];
    let add = |origin| {
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let mut media = archive.stage_media(MediaKind::Audio, origin).unwrap();
        std::fs::write(media.path(), format!("{origin:?}")).unwrap();
        media.set_map(whole.clone());
        let _ = archive
            .update_item(id, Some(&media), &[], &mut workspace, |_| {})
            .unwrap();
        media.version().id
    };
    // Replaces `old` with `new`, as a covering plan does.
    let cover = |new, old, live| {
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let _ = archive
            .discard(id, &[old], Reason::Covered, &mut workspace, |record| {
                assert!(record.set_representative(new));
                record.live = Some(live);
            })
            .unwrap();
        setlists::sync(&archive, &mut workspace, Timestamp::now()).unwrap();
    };
    {
        let mut archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let channel = Channel::new("Fixture", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let _ = archive
            .create_item(channel.id(), &item, None, &[], &mut workspace)
            .unwrap();
        workspace.set_automation(true).unwrap();
    }
    let recording = add(Origin::Recording);
    {
        let archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let now = Timestamp::now();
        let _ = promotion::begin(&archive, &mut workspace, id, now, now).unwrap();
        setlists::sync(&archive, &mut workspace, now).unwrap();
    }
    library.detection.available.store(true, Ordering::Release);
    // Never on the recording at the stream's end.
    assert!(automatic(&library).is_none());
    assert!(singing(&library, &[id]).is_empty());

    let replay = add(Origin::PostLive);
    // Saved, not compared yet.
    assert!(automatic(&library).is_none());
    cover(replay, recording, Live::Provisional);
    assert_eq!(automatic(&library), Some((id, AudioInput::Local(replay))));
    assert_eq!(singing(&library, &[id]), HashSet::from([id]));
    let result = AudioResult {
        model_version: 2,
        audio: fermata_core::music::detection::Analysis {
            duration: 60.0,
            spans: vec![],
        },
    };
    lock(&library.workspace)
        .save_audio(&AudioInput::Local(replay), &result)
        .unwrap();
    assert!(automatic(&library).is_none());

    // The processed VOD's save holds the next run, as does its comparison.
    {
        let archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let probe = Probe {
            watch: Watch::Processed,
            chat_replay: false,
            height: None,
        };
        let now = Timestamp::now();
        let _ = promotion::observe(&archive, &mut workspace, id, Some(probe), now).unwrap();
        assert!(
            !workspace
                .may_analyze(&archive.catalog().items[&id].record, true)
                .unwrap()
        );
    }
    // An automatic run queued on the replay that the VOD replaces before it starts is dropped.
    lock(&library.detection.jobs).push_back(Job {
        manual: false,
        queued: 1,
        input: AudioInput::Local(replay),
        cancel: Cancel::default(),
        status: SingingJob {
            item: id,
            version: Some(replay),
            title: item.title.clone(),
            duration: None,
            stage: SingingStage::Queued,
        },
    });
    let vod = add(Origin::Vod);
    {
        let archive = lock(&library.archive);
        let record = &archive.catalog().items[&id].record;
        assert!(!lock(&library.workspace).analysis_ready(record).unwrap());
    }
    cover(vod, replay, Live::Settled);
    library.detection.prune(&library);
    assert!(lock(&library.detection.jobs).is_empty());
    // Detection runs again on the VOD, once.
    assert_eq!(automatic(&library), Some((id, AudioInput::Local(vod))));
}
