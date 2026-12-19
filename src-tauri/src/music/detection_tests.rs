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
    let (_, _, cancel) = jobs.next(&stop).unwrap();
    assert!(jobs.next(&stop).is_none());
    stop.cancel();
    assert!(cancel.is_cancelled());
    jobs.update(id, SingingStage::Cancelled);
    assert!(automatic(&library).is_none());
    assert!(lock(&library.workspace).audio_attempted(&input).unwrap());
    assert!(lock(&library.archive).catalog().music.setlists.is_empty());
}

#[test]
fn the_singing_tag_in_tags_decides_automatic_detection() {
    use fermata_core::music::{Edit, On};

    let dir = tempfile::tempdir().unwrap();
    let archive = Archive::create(dir.path().join("archive")).unwrap();
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    let db = super::super::setlists::SongDb::new(dir.path().join("music"));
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
        let revision = lock(&library.archive)
            .catalog()
            .music
            .setlists
            .get(&item)
            .map_or(0, |s| u32::try_from(s.revision()).unwrap());
        let _ = super::super::setlists::edit(
            &library,
            &db,
            item,
            revision,
            Edit::Singing { on },
            On::Item,
            None,
        )
        .unwrap();
        let archive = lock(&library.archive);
        assert_eq!(archive.catalog().music.setlists[&item].singing, Some(on));
    };
    tag(titled, false);
    tag(plain, true);
    sync();
    assert_eq!(automatic(&library).map(|(id, _)| id), Some(plain));
    let checks = lock(&library.workspace).setlist_checks().unwrap();
    assert!(
        checks
            .iter()
            .any(|c| c.item == plain && c.on && c.scheduled)
    );
    assert!(checks.iter().any(|c| c.item == titled && !c.on));
}
