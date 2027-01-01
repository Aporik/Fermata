//! Later asks for the automatic captions that a save did not find.

use super::*;
use crate::archive::{Attachment, Channel, Published, SourceId};

/// An item whose video ended at [`start`], as `edit` leaves it, and the queue that asks for it.
struct Asks {
    queue: Queue,
    archive: Archive,
    save: Job,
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
        drop(workspace);
        Self {
            save: media(item.id()),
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
fn a_round_that_spent_its_retries_leaves_the_points_ahead_and_a_video_that_has_gone_none() {
    let spent = |failure, reason| {
        let mut asks = Asks::broadcast();
        asks.saved(hours(0)).unwrap();
        let mut ask = Job {
            attempts: OTHER_ATTEMPTS - 1,
            failure: Some(failure),
            first_failure: Some(start()),
            ..asks.job()
        };
        lock(&asks.queue.workspace).put_job(&mut ask).unwrap();
        asks.queue.run(start() + hours(3), |_| failed(reason));
        asks.job()
    };
    let job = spent(Failure::Other, FailureReason::MissingAttachments);
    assert_eq!(
        (job.state, job.at, job.attempts, job.round),
        (State::Waiting, Some(start() + hours(24)), 0, 2)
    );
    let job = spent(Failure::Other, FailureReason::ChatOff);
    assert_eq!(job.state, State::Ended);

    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    (asks.queue).run(start() + hours(200), |_| failed(FailureReason::Unavailable));
    assert_eq!(asks.ran(), [3, 4, 27, 75].map(hours));
    assert_eq!(asks.job().state, State::Ended);
}

#[test]
fn a_missed_attachment_retries_before_a_planned_ask_and_leads_back_to_it() {
    let mut asks = Asks::broadcast();
    asks.saved(hours(0)).unwrap();
    let retry = |asks: &Asks| {
        let (workspace, now) = (&mut lock(&asks.queue.workspace), asks.queue.now);
        retry_alone(
            workspace,
            &asks.save,
            Purpose::Attachments,
            failed(FailureReason::MissingAttachments),
            Context::Anonymous,
            &asks.queue.account,
            now,
        )
        .unwrap()
    };
    let job = retry(&asks);
    assert!(job.at.unwrap() < start() + SignedDuration::from_mins(10));
    // A retry that waits stays as it is, for another miss and for an ask.
    assert_eq!(retry(&asks), job);
    assert_eq!(asks.saved(hours(0)), Some(job));
    asks.queue.run(start() + hours(200), |_| Outcome::Done);
    assert_eq!(asks.ran()[1..], [3, 24, 48].map(hours));
}

#[test]
fn the_end_is_the_uploads_publication_or_when_the_recording_ended() {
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
}
