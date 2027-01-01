//! Later asks for the automatic captions that a save did not find.

use super::*;
use crate::MediaKind;
use crate::archive::{
    Attachment, AttachmentKind, Channel, Download, Item, Origin as Source, Published, SourceId,
};

/// An item whose video ended at [`start`] and was saved 1 hour later, as `edit` leaves it, and the
/// queue that asks for its captions.
struct Asks {
    archive: Archive,
    save: Job,
    /// Last, so the Archive lets go of its lock before the folder goes.
    queue: Queue,
}

impl Asks {
    fn new(edit: impl FnOnce(&mut Item)) -> Self {
        let queue = Queue::new();
        let mut archive = Archive::create(queue._dir.path().join("archive")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        let mut item = Item::new("Stream", Some(SourceId::youtube("aaaaaaaaaaa")));
        edit(&mut item);
        let mut workspace = lock(&queue.workspace);
        let _ = (archive.create_channel(&channel, &mut workspace)).unwrap();
        let _ = (archive.create_item(channel.id(), &item, None, &[], &mut workspace)).unwrap();
        let media = (archive.stage_media(MediaKind::Audio, Source::Download)).unwrap();
        std::fs::write(media.path(), "media").unwrap();
        let download = Download {
            version: media.version().id,
            formats: "251".into(),
            size: 5,
            sha256: "0".repeat(64),
            at: start() + hours(1),
        };
        let _ = archive
            .add_download(
                item.id(),
                &media,
                &download,
                None,
                &[],
                &mut workspace,
                |_| {},
            )
            .unwrap();
        drop(workspace);
        Self {
            save: super::media(item.id()),
            archive,
            queue,
        }
    }

    fn broadcast() -> Self {
        Self::new(|item| {
            item.keep_started(start() - hours(2));
            item.duration = Some(2 * 3600);
        })
    }

    /// Ends a save that found no captions `after` the video's end.
    fn saved(&mut self, after: SignedDuration) -> Option<Job> {
        self.queue.now = start() + after;
        let (workspace, now) = (&mut lock(&self.queue.workspace), self.queue.now);
        ask_captions(workspace, &self.save, Context::SignedIn, now).unwrap()
    }

    fn job(&self) -> Job {
        (lock(&self.queue.workspace).job(self.save.item, Purpose::Attachments))
            .unwrap()
            .unwrap()
    }

    fn planned(&self) -> Option<Job> {
        let workspace = &lock(&self.queue.workspace);
        planned_ask(workspace, self.save.item, self.queue.now).unwrap()
    }

    /// Ends a save now that missed an attachment.
    fn missed(&self) -> Job {
        retry_alone(
            &mut lock(&self.queue.workspace),
            &self.save,
            Purpose::Attachments,
            failed(FailureReason::MissingAttachments),
            Context::Anonymous,
            &self.queue.account,
            self.queue.now,
        )
        .unwrap()
    }

    /// How long after the end each ask ran.
    fn ran(&self) -> Vec<SignedDuration> {
        (self.queue.ran.iter())
            .map(|at| start().duration_until(*at))
            .collect()
    }
}

#[test]
fn asks_run_3_24_and_48_hours_after_the_end_at_the_points_still_ahead() {
    for (after, points) in [(0, &[3, 24, 48][..]), (3, &[24, 48]), (47, &[48])] {
        let mut asks = Asks::broadcast();
        let ask = asks.saved(hours(after)).unwrap();
        assert_eq!(
            (ask.purpose, ask.origin, ask.context),
            (Purpose::Attachments, Origin::User, Context::SignedIn)
        );
        asks.queue.run(start() + hours(200), |_| Outcome::Done);
        let points: Vec<_> = points.iter().copied().map(hours).collect();
        assert_eq!(asks.ran(), points);
        assert_eq!(asks.job().state, State::Done);
    }
    assert_eq!(Asks::broadcast().saved(hours(48)), None);
}

#[test]
fn a_planned_ask_is_one_that_waits_for_a_point_ahead() {
    let mut asks = Asks::broadcast();
    assert_eq!(asks.planned(), None, "no attachments job");
    asks.saved(hours(0)).unwrap();
    for next in [24, 48] {
        let point = asks.job().at.unwrap();
        asks.queue.run(point, |_| Outcome::Done);
        // The run moved the clock on to the next ask.
        asks.queue.now = point;
        let planned = asks.planned().unwrap();
        assert_eq!(planned.at, Some(start() + hours(next)));
        assert_eq!(planned, asks.job());
    }
    asks.queue.run(start() + hours(48), |_| Outcome::Done);
    assert_eq!(asks.job().state, State::Done);
    assert_eq!(asks.planned(), None, "no point ahead");

    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    asks.missed();
    assert_eq!(asks.job().state, State::Waiting);
    assert_eq!(asks.planned(), None, "a retry");

    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    let workspace = &mut lock(&asks.queue.workspace);
    cancel(workspace, asks.save.item, Purpose::Attachments).unwrap();
    let planned = planned_ask(workspace, asks.save.item, asks.queue.now).unwrap();
    assert_eq!(planned, None, "cancelled");
}

#[test]
fn points_missed_while_the_app_was_closed_run_as_one() {
    for (opened, ran) in [(30, &[30, 48][..]), (100, &[100])] {
        let mut asks = Asks::broadcast();
        asks.saved(hours(1)).unwrap();
        asks.queue.now = start() + hours(opened);
        asks.queue.run(start() + hours(200), |_| Outcome::Done);
        let ran: Vec<_> = ran.iter().copied().map(hours).collect();
        assert_eq!(asks.ran(), ran);
    }
}

#[test]
fn an_item_that_holds_automatic_captions_is_asked_for_no_more() {
    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    let Asks {
        queue,
        archive,
        save,
    } = &mut asks;
    let workspace = Mutex::new(Workspace::open(queue._dir.path().join("workspace.db")).unwrap());
    queue.run(start() + hours(200), |_| {
        let captions = archive
            .stage_attachment(Attachment {
                file: "automatic_captions.ja.srv3".into(),
                kind: AttachmentKind::AutomaticCaptions("ja".into()),
                chat: None,
            })
            .unwrap();
        std::fs::write(captions.path(), "<timedtext/>").unwrap();
        let _ = archive
            .update_item(save.item, None, &[captions], &mut lock(&workspace), |_| {})
            .unwrap();
        Outcome::Done
    });
    assert_eq!(asks.ran(), [hours(3)]);
    assert_eq!(asks.job().state, State::Done);
    assert_eq!(asks.saved(hours(4)), None);
}

#[test]
fn a_failed_ask_keeps_the_points_still_ahead() {
    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    let mut failures = 2;
    asks.queue.run(start() + hours(200), |_| {
        if failures == 0 {
            return Outcome::Done;
        }
        failures -= 1;
        failed(FailureReason::Transient)
    });
    let ran = asks.ran();
    assert_eq!(ran.len(), 5, "{ran:?}");
    assert!(ran[2] < hours(4), "{ran:?}");
    assert_eq!(ran[3..], [hours(24), hours(48)]);
}

#[test]
fn spent_retries_keep_the_points_still_ahead_and_a_refusal_ends_them() {
    for (reason, points) in [
        (FailureReason::MissingAttachments, &[3, 24, 48][..]),
        (FailureReason::Outdated, &[3, 24, 48]),
        // Signed in, and not a member.
        (FailureReason::SignInRequired, &[3]),
        (FailureReason::MissingTool, &[3]),
    ] {
        let mut asks = Asks::broadcast();
        (asks.queue.account.signed_in).store(true, Ordering::Relaxed);
        asks.saved(hours(0)).unwrap();
        // The first ask is its round's last attempt.
        let mut ask = Job {
            attempts: OTHER_ATTEMPTS - 1,
            ..asks.job()
        };
        lock(&asks.queue.workspace).put_job(&mut ask).unwrap();
        let mut first = true;
        asks.queue.run(start() + hours(200), |_| {
            if std::mem::take(&mut first) {
                failed(reason)
            } else {
                Outcome::Done
            }
        });
        let points: Vec<_> = points.iter().copied().map(hours).collect();
        assert_eq!(asks.ran(), points, "{reason:?}");
    }
}

#[test]
fn an_ask_that_is_due_brings_a_missed_attachment_at_once() {
    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    asks.queue.now = start() + hours(4);
    asks.missed();
    asks.queue.run(start() + hours(200), |_| Outcome::Done);
    assert_eq!(asks.ran(), [4, 24, 48].map(hours));
}

#[test]
fn a_missed_attachment_retries_before_a_planned_ask_and_leads_back_to_it() {
    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    let job = asks.missed();
    assert!(job.at.unwrap() < start() + SignedDuration::from_mins(10));
    // A retry that waits stays as it is, for another miss and for an ask.
    assert_eq!(asks.missed(), job);
    assert_eq!(asks.saved(hours(0)), None);
    assert_eq!(asks.job(), job);
    asks.queue.run(start() + hours(200), |_| Outcome::Done);
    assert_eq!(asks.ran()[1..], [3, 24, 48].map(hours));
}

#[test]
fn the_end_is_the_uploads_publication_or_when_the_recording_ended_or_the_save() {
    let first = Some(start() + hours(3));
    let at = |mut asks: Asks| asks.saved(hours(0)).and_then(|ask| ask.at);
    let upload = Asks::new(|item| {
        item.published = Some(Published::Exact { at: start() });
        item.duration = Some(3600);
    });
    assert_eq!(at(upload), first);

    // A recorded broadcast without a known length.
    let recorded = Asks::new(|item| {
        item.keep_started(start() - hours(5));
        item.published = Some(Published::Exact {
            at: start() - hours(5),
        });
    });
    let progress = Progress::new(recorded.save.item, "video".into(), start(), start());
    (lock(&recorded.queue.workspace).put_promotion(&progress)).unwrap();
    assert_eq!(at(recorded), first);

    // Without an end, the save's time stands in, not when the broadcast was published.
    let from_save = Some(start() + hours(4));
    assert_eq!(at(Asks::new(|_| {})), from_save);
    let unknown = Asks::new(|item| {
        item.keep_started(start() - hours(5));
        item.published = Some(Published::Exact {
            at: start() - hours(5),
        });
    });
    assert_eq!(at(unknown), from_save);
}

#[test]
fn a_retry_hides_the_planned_ask_until_it_ends() {
    for reason in [
        FailureReason::Unavailable,
        FailureReason::Limited,
        FailureReason::Transient,
    ] {
        let mut asks = Asks::broadcast();
        asks.saved(hours(0)).unwrap();
        asks.queue.run(start() + hours(3), |_| failed(reason));
        asks.queue.now = start() + hours(3);
        assert!(asks.job().failure.is_some(), "{reason:?}");
        assert_eq!(asks.planned(), None, "{reason:?}");
    }
    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    asks.missed();
    asks.queue.run(start() + hours(1), |_| Outcome::Done);
    asks.queue.now = start() + hours(1);
    assert_eq!(asks.planned().unwrap().at, Some(start() + hours(3)));
    // Due, so it starts at any moment.
    asks.queue.now = start() + hours(3);
    assert_eq!(asks.planned(), None);
}
