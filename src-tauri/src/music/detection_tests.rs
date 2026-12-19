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
    // Stand in for a completed prefetch, so no network is used.
    *lock(&jobs.fetch) = Some((Instant::now(), thread::spawn(|| {})));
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
