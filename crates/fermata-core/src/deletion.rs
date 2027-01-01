//! Deleting the media of a saved item as the person asks. Its versions go to `trash/`, and its
//! record, attachments and the person's own work stay, as for an item that was never saved.

use std::io;

use jiff::Timestamp;

use crate::archive::{self, Archive, ItemId, Live, Origin, Reason, VersionId};
use crate::index::{self, Workspace};
use crate::live::part;
use crate::promotion;
use crate::queue::{self, Purpose, State};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the item has no media")]
    NoMedia,
    #[error("the item is being recorded")]
    Recording,
    #[error("the item is being saved")]
    Saving,
    #[error("the versions of the item are being compared")]
    Comparing,
    #[error(transparent)]
    Archive(#[from] archive::Error),
    #[error(transparent)]
    Index(#[from] index::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

type Result<T> = std::result::Result<T, Error>;

/// Moves every version of `item` to `trash/`. What waits to follow its broadcast ends, and so do
/// retries and later asks for its attachments. No rule or batch saves the item again. Returns a
/// version that [`restore`] brings all of them back with. Changes nothing while the item is
/// recorded, saved or compared, or waits for one of these.
pub fn delete(
    archive: &mut Archive,
    workspace: &mut Workspace,
    item: ItemId,
    now: Timestamp,
) -> Result<VersionId> {
    if !archive.is_connected() {
        return Err(archive::Error::Disconnected(archive.root().to_owned()).into());
    }
    let folder = archive.item_folder(item)?;
    let record = &archive.catalog().items[&item].record;
    // First, so that it is restored first and stands for the item again.
    let representative = record.representative().ok_or(Error::NoMedia)?.id;
    let mut versions = vec![representative];
    versions.extend(
        (record.versions().iter().map(|version| version.id)).filter(|id| *id != representative),
    );
    let open = |purpose| {
        let job = workspace.job(item, purpose)?;
        Ok::<_, index::Error>(job.filter(|job| job.state.is_open()))
    };
    // Parts that a capture left become versions later.
    if open(Purpose::Record)?.is_some() || !part::list(&folder.join(part::FOLDER))?.is_empty() {
        return Err(Error::Recording);
    }
    if open(Purpose::Media)?.is_some() {
        return Err(Error::Saving);
    }
    let promoting = open(Purpose::Promote)?;
    let compared = match workspace.promotion(item)? {
        Some(progress) => {
            progress.pending.is_some() || promoting.is_some_and(|job| job.state == State::Running)
        }
        // It begins with the versions that a capture just left.
        None => promoting.is_some(),
    };
    if compared {
        return Err(Error::Comparing);
    }
    // Before the files go, so an interruption never leaves a deleted item to be saved again.
    promotion::settle_deleted(workspace, item, now)?;
    queue::decline(workspace, item, now)?;
    queue::cancel(workspace, item, Purpose::Attachments)?;
    let discarded = archive.discard(item, &versions, Reason::Requested, workspace, |record| {
        record.clear_representative();
        if record.live.is_some() {
            record.live = Some(Live::Settled);
        }
    });
    match discarded {
        Ok(_) => Ok(representative),
        // The record is saved, and the trash lists a file that another program holds where it is.
        Err(_) if archive.catalog().items[&item].record.versions().is_empty() => Ok(representative),
        Err(error) => Err(error.into()),
    }
}

/// Moves a discarded version back to its item, with the others that one [`delete`] discarded when
/// the item has had no media since. Files that are gone keep none of the others.
pub fn restore(
    archive: &mut Archive,
    workspace: &mut Workspace,
    item: ItemId,
    version: VersionId,
) -> Result<()> {
    let record = (archive.catalog().items.get(&item)).map(|entry| &entry.record);
    let deleted = record
        .filter(|record| record.versions().is_empty())
        .and_then(|record| {
            let asked = (record.trash().iter()).find(|t| t.version.id == version)?;
            let mut together = (record.trash().iter())
                .filter(|t| t.reason == Reason::Requested && t.at == asked.at)
                .map(|t| &t.version)
                .collect::<Vec<_>>();
            // An excerpt cannot stand for the item.
            together.sort_by_key(|version| version.origin == Origin::Excerpt);
            let together = together.iter().map(|version| version.id).collect();
            (asked.reason == Reason::Requested).then_some(together)
        });
    let mut gone = None;
    let mut restored = false;
    for version in deleted.unwrap_or_else(|| vec![version]) {
        match archive.restore(item, version, workspace) {
            Ok(_) => restored = true,
            Err(error @ archive::Error::NotInTrash(_)) => gone = Some(error),
            Err(error) => return Err(error.into()),
        }
    }
    match gone {
        Some(error) if !restored => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;
    use crate::MediaKind;
    use crate::archive::{Attachment, AttachmentKind, Channel, ChannelId, Item, SourceId, Span};
    use crate::channels;
    use crate::promotion::SettleReason;
    use crate::queue::Origin as By;
    use crate::rules::{self, Condition};
    use crate::youtube::download::{FailureReason, Quality};

    struct Fixture {
        archive: Archive,
        workspace: Workspace,
        channel: ChannelId,
        item: ItemId,
        /// Of the versions, the representative last.
        files: Vec<PathBuf>,
        now: Timestamp,
        /// Last, so the files inside close before it goes.
        _dir: tempfile::TempDir,
    }

    impl Fixture {
        /// A broadcast with a recording and the VOD that stands for it.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut archive = Archive::create(dir.path().join("archive")).unwrap();
            let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
            let channel = Channel::new("Fake", vec![SourceId::youtube("UC-fake")]);
            let _ = archive.create_channel(&channel, &mut workspace).unwrap();
            let mut item = Item::new("Broadcast", Some(SourceId::youtube("video")));
            item.live = Some(Live::Provisional);
            let mut recording = archive
                .stage_media(MediaKind::Video, Origin::Recording)
                .unwrap();
            recording.set_map(vec![Span {
                at: 0.0,
                broadcast: 0.0,
                length: 9.0,
                estimated: false,
            }]);
            fs::write(recording.path(), "recording").unwrap();
            let info = archive
                .stage_attachment(Attachment {
                    file: "info.json".into(),
                    kind: AttachmentKind::Info,
                    chat: None,
                })
                .unwrap();
            fs::write(info.path(), "{}").unwrap();
            let id = item.id();
            let _ = archive
                .create_item(
                    channel.id(),
                    &item,
                    Some(&recording),
                    &[info],
                    &mut workspace,
                )
                .unwrap();
            let vod = archive.stage_media(MediaKind::Video, Origin::Vod).unwrap();
            fs::write(vod.path(), "vod").unwrap();
            let _ = archive
                .update_item(id, Some(&vod), &[], &mut workspace, |_| {})
                .unwrap();
            let represents = vod.version().id;
            let _ = archive
                .update_item(id, None, &[], &mut workspace, |item| {
                    assert!(item.set_representative(represents));
                })
                .unwrap();
            let folder = archive.item_folder(id).unwrap();
            let files = (archive.catalog().items[&id].record.versions().iter())
                .map(|version| folder.join(version.file_name()))
                .collect();
            Self {
                archive,
                workspace,
                channel: channel.id(),
                item: id,
                files,
                now: Timestamp::now(),
                _dir: dir,
            }
        }

        fn record(&self) -> &Item {
            &self.archive.catalog().items[&self.item].record
        }

        fn delete(&mut self) -> Result<VersionId> {
            delete(&mut self.archive, &mut self.workspace, self.item, self.now)
        }

        fn restore(&mut self, version: VersionId) {
            restore(&mut self.archive, &mut self.workspace, self.item, version).unwrap();
        }

        fn queue(&mut self, purpose: Purpose, origin: By) -> queue::Job {
            let quality = Quality::Best;
            queue::enqueue(
                &mut self.workspace,
                self.item,
                purpose,
                quality,
                origin,
                self.now,
            )
            .unwrap()
        }
    }

    #[test]
    fn deleting_keeps_the_record_and_restoring_brings_every_version_back() {
        let mut fixture = Fixture::new();
        let item = fixture.item;
        let _ = (fixture.archive)
            .edit_user_work(item, fixture.now, &mut fixture.workspace, |work| {
                work.notes = "a note".into();
            })
            .unwrap();
        let represents = fixture.record().representative().unwrap().id;
        let recording = fixture.record().versions()[0].id;

        assert_eq!(fixture.delete().unwrap(), represents);
        assert!(fixture.record().versions().is_empty());
        assert_eq!(fixture.record().attachments().len(), 1);
        assert_eq!(fixture.archive.catalog().user_work[&item].notes, "a note");
        assert!(fixture.files.iter().all(|file| !file.exists()));
        let trash = &fixture.archive.catalog().trash;
        assert_eq!(trash.len(), 2);
        assert!(trash.iter().all(|entry| entry.path.starts_with("trash/")));
        assert!(matches!(fixture.delete(), Err(Error::NoMedia)));

        // Either one brings back both, and the same one stands for the item.
        fixture.restore(recording);
        assert_eq!(fixture.record().versions().len(), 2);
        assert_eq!(fixture.record().representative().unwrap().id, represents);
        assert!(fixture.files.iter().all(|file| file.exists()));
        assert!(fixture.archive.catalog().trash.is_empty());
    }

    #[test]
    fn only_the_person_saves_a_deleted_item_again() {
        let mut fixture = Fixture::new();
        let _ = fixture.delete().unwrap();
        let everything = Condition::default();
        let preview = rules::preview(
            &fixture.archive,
            &fixture.workspace,
            fixture.channel,
            &everything,
        )
        .unwrap();
        assert_eq!(preview.matched, [fixture.item]);
        assert!(preview.queueable.is_empty());
        let rule = By::Rule(rules::RuleId(1));
        assert_eq!(fixture.queue(Purpose::Media, rule).state, State::Cancelled);
        assert_eq!(
            fixture.queue(Purpose::Media, By::User).state,
            State::Waiting
        );
    }

    #[test]
    fn a_waiting_promotion_ends_and_leaves_saves_to_the_person() {
        let mut fixture = Fixture::new();
        let (item, now) = (fixture.item, fixture.now);
        promotion::begin(&fixture.archive, &mut fixture.workspace, item, now, now).unwrap();
        let _ = fixture.delete().unwrap();
        let progress = fixture.workspace.promotion(item).unwrap().unwrap();
        assert_eq!(progress.settled.unwrap().reason, SettleReason::Requested);
        assert_eq!((progress.settle, progress.probe), (None, None));
        assert_eq!(fixture.record().live, Some(Live::Settled));
        let best = Quality::Best;
        let saving = rules::save(&fixture.archive, &mut fixture.workspace, item, best, now);
        assert!(
            matches!(saving.unwrap(), rules::Saving::Queued(job) if job.purpose == Purpose::Media)
        );
    }

    #[test]
    fn a_failed_save_does_not_try_again_after_a_deletion() {
        let mut fixture = Fixture::new();
        let mut job = fixture.queue(Purpose::Media, By::User);
        job.state = State::Ended;
        job.failure = Some(queue::Failure::Outdated);
        fixture.workspace.put_job(&mut job).unwrap();
        let _ = fixture.delete().unwrap();
        queue::tool_updated(&mut fixture.workspace, fixture.now).unwrap();
        let job = fixture.workspace.job(fixture.item, Purpose::Media).unwrap();
        assert_eq!(job.unwrap().state, State::Cancelled);
    }

    #[test]
    fn a_deleted_item_is_asked_for_no_captions() {
        for outcome in [
            queue::Outcome::Done,
            queue::Outcome::Failed {
                reason: FailureReason::Transient,
                detail: String::new(),
            },
        ] {
            // Deleted while the ask waits, and while it runs.
            for running in [false, true] {
                let mut fixture = Fixture::new();
                let (item, now) = (fixture.item, fixture.now);
                promotion::begin(&fixture.archive, &mut fixture.workspace, item, now, now).unwrap();
                let save = fixture.queue(Purpose::Media, By::User);
                fixture.workspace.delete_job(save.id).unwrap();
                let context = queue::Context::Anonymous;
                let ask = queue::ask_captions(&mut fixture.workspace, &save, context, now);
                let mut at = ask.unwrap().unwrap().at.unwrap();
                if !running {
                    let _ = fixture.delete().unwrap();
                }
                let workspace = Mutex::new(fixture.workspace);
                let archive = &mut fixture.archive;
                let backoff = Mutex::default();
                let mut ran = 0;
                // Past every point and retry.
                for _ in 0..20 {
                    let next = queue::run_next(
                        &workspace,
                        &backoff,
                        &backoff,
                        &queue::NoAccount,
                        &[Purpose::Promote],
                        || at,
                        |job| {
                            ran += 1;
                            if ran == 1 {
                                let workspace = &mut crate::lock(&workspace);
                                let _ = delete(archive, workspace, item, at).unwrap();
                            }
                            Some((outcome.clone(), job.context))
                        },
                    );
                    match next.unwrap() {
                        queue::Next::At(next) => at = next,
                        queue::Next::Idle => break,
                        _ => {}
                    }
                }
                assert_eq!(ran, i32::from(running), "{outcome:?}");
            }
        }
    }

    #[test]
    fn registering_the_channel_again_saves_no_deleted_item() {
        let mut fixture = Fixture::new();
        let mut job = fixture.queue(Purpose::Media, By::Rule(rules::RuleId(1)));
        job.state = State::Ended;
        fixture.workspace.put_job(&mut job).unwrap();
        let _ = fixture.delete().unwrap();
        let source = SourceId::youtube("UC-fake");
        let (archive, workspace) = (&mut fixture.archive, &mut fixture.workspace);
        channels::register_youtube_channel(archive, workspace, source, "Fake", fixture.now)
            .unwrap();
        let job = fixture.workspace.job(fixture.item, Purpose::Media).unwrap();
        assert_eq!(job.unwrap().state, State::Cancelled);
    }

    #[test]
    fn a_missing_file_leaves_the_others_restorable() {
        let mut fixture = Fixture::new();
        let recording = fixture.record().versions()[0].id;
        fs::remove_file(&fixture.files[1]).unwrap();
        let version = fixture.delete().unwrap();
        fixture.restore(version);
        assert_eq!(fixture.record().representative().unwrap().id, recording);
        assert!(fixture.files[0].exists());
    }

    #[test]
    fn an_item_that_is_worked_on_is_left_alone() {
        for purpose in [Purpose::Record, Purpose::Media, Purpose::Promote] {
            let mut fixture = Fixture::new();
            fixture.queue(purpose, By::User);
            let refused = fixture.delete().unwrap_err();
            assert!(
                matches!(
                    (purpose, &refused),
                    (Purpose::Record, Error::Recording)
                        | (Purpose::Media, Error::Saving)
                        | (Purpose::Promote, Error::Comparing)
                ),
                "{refused}"
            );
            assert_eq!(fixture.record().versions().len(), 2);
            assert!(fixture.files.iter().all(|file| file.exists()));
        }
    }

    /// As ffmpeg opens a file, which keeps others from moving it.
    #[cfg(windows)]
    #[test]
    fn a_file_in_use_is_deleted_from_where_it_is() {
        use std::os::windows::fs::OpenOptionsExt;

        let mut fixture = Fixture::new();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&fixture.files[1])
            .unwrap();
        let version = fixture.delete().unwrap();
        assert!(fixture.record().versions().is_empty());
        assert!(fixture.files[1].exists());
        assert_eq!(fixture.archive.catalog().trash.len(), 2);
        drop(held);
        fixture.restore(version);
        assert!(fixture.files.iter().all(|file| file.exists()));
        assert_eq!(fixture.record().versions().len(), 2);
    }
}
