use super::*;
use fermata_core::MediaKind;
use fermata_core::archive::{Archive, Channel, Item, Origin, SourceId};
use fermata_core::queue::setlists;
use jiff::Timestamp;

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
    let (_, _, false, cancel) = jobs.next(&stop).unwrap() else {
        panic!("expected automatic job")
    };
    assert!(jobs.next(&stop).is_none());
    stop.cancel();
    assert!(cancel.is_cancelled());
    jobs.update(id, SingingStage::Cancelled);
    assert!(automatic(&library).is_none());
    assert!(lock(&library.workspace).audio_attempted(&input).unwrap());
    assert!(lock(&library.archive).catalog().music.setlists.is_empty());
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
