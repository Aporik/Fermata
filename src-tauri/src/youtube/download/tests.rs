use std::cell::Cell;

use fermata_core::archive::{self, Archive, Item, Origin as Source, SourceId};
use jiff::SignedDuration;

use super::ended::tests::SignedOut;
use super::*;
use crate::channels::tests::{open, registered};

/// Ends a save of a broadcast that ended just now, and returns the jobs it leaves as their purpose
/// and the hours until they run.
fn rest(saved: Saved) -> Vec<(Purpose, i64)> {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let channel = registered(&library).id;
    let now = Timestamp::now();
    let mut item = Item::new("Stream", Some(SourceId::youtube("fakevideo01")));
    item.keep_started(now - SignedDuration::from_hours(1));
    item.duration = Some(3600);
    let workspace = &mut lock(&library.workspace);
    add(&mut lock(&library.archive), channel, &item, workspace);
    let job = queue::enqueue(
        workspace,
        item.id(),
        Purpose::Media,
        Quality::Best,
        Origin::User,
        now,
    )
    .unwrap();
    queue_rest(workspace, &job, saved, Context::Anonymous, &SignedOut, now)
        .into_iter()
        .map(|job| job.unwrap())
        .map(|job| (job.purpose, now.duration_until(job.at.unwrap()).as_hours()))
        .collect()
}

fn add(archive: &mut Archive, channel: archive::ChannelId, item: &Item, workspace: &mut Workspace) {
    let media = (archive.stage_media(MediaKind::Video, Source::Download)).unwrap();
    std::fs::write(media.path(), "media").unwrap();
    let _: archive::Saved = archive
        .create_item(channel, item, Some(&media), &[], workspace)
        .unwrap();
}

#[test]
fn a_save_asks_for_captions_later_unless_a_missed_attachment_retries_first() {
    let missed = || Some("Unable to download video subtitles".to_owned());
    let saved = |missed, chat| Saved { missed, chat };
    assert_eq!(rest(saved(None, false)), [(Purpose::Attachments, 3)]);
    assert_eq!(
        rest(saved(missed(), true)),
        [(Purpose::Attachments, 0), (Purpose::Chat, 0)]
    );
}

#[test]
fn a_promotion_asks_for_captions_after_its_vod_and_not_after_the_replay() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let item = Item::new("Stream", None).id();
    let asked = Cell::new(0);
    for (stage, fails, asks) in [
        (Stage::PostLive, false, 0),
        (Stage::Vod, true, 0),
        (Stage::Vod, false, 1),
    ] {
        let saver = LiveSaver {
            save: &|_, _, _| {
                if fails {
                    Status::Failed(DownloadError::NoMedia)
                } else {
                    Status::Done {
                        item,
                        saved: Saved::default(),
                    }
                }
            },
            archive: &library.archive,
            vod_saved: &|| asked.set(asked.get() + 1),
        };
        assert_eq!(saver.save(item, stage, &Cancel::default()).is_ok(), !fails);
        assert_eq!(asked.get(), asks, "{stage:?}");
    }
}
