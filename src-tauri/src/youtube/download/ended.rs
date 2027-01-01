//! The states that jobs reached, told to the windows together.

use std::sync::Mutex;

use fermata_core::index::Workspace;
use fermata_core::queue::{self, Job, Purpose, RetryTimes, State as JobState};

use super::Slot;
use super::dto::{DownloadEventDto, DownloadStatusDto, job_status};
use crate::live::Recorder;
use crate::media::{Library, lock};

/// Hands the states that `jobs` reached to `send` in one call, under one lock of the Workspace. A
/// runner that takes one of the jobs waits for that lock, so its own reports come later.
pub(super) fn tell(
    library: &Library,
    recorder: &Recorder,
    slot: &Mutex<Slot>,
    mut jobs: Vec<Job>,
    retries: impl FnOnce() -> RetryTimes,
    send: impl FnOnce(Vec<DownloadEventDto>),
) {
    jobs.retain(|job| matches!(job.purpose, Purpose::Media | Purpose::Chat));
    if jobs.is_empty() {
        return;
    }
    let mut events = Vec::with_capacity(jobs.len());
    let mut chats = Vec::new();
    let mut workspace = lock(&library.workspace);
    let retries = retries();
    for job in jobs {
        let Some((job, status)) = settle(&mut workspace, recorder, slot, job, &retries) else {
            continue;
        };
        let (item, chat) = (job.item, job.purpose == Purpose::Chat);
        if chat && !job.state.is_open() {
            chats.push(job);
        }
        events.push(DownloadEventDto { item, chat, status });
    }
    if !events.is_empty() {
        send(events);
    }
    drop(workspace);
    for chat in chats {
        if chat.state == JobState::Done {
            library.pictures.collect(chat.item);
        }
        library.downloader.discard_chat(chat.item);
    }
}

/// The job that shows for `job` now and its state, after applying a cancel that arrived while it
/// ran. `None` when something else reports it.
fn settle(
    workspace: &mut Workspace,
    recorder: &Recorder,
    slot: &Mutex<Slot>,
    job: Job,
    retries: &RetryTimes,
) -> Option<(Job, DownloadStatusDto)> {
    // Another runner, a cancel, or a new save may have moved the job on since this state.
    let mut gone = false;
    let mut job = match workspace.job(job.item, job.purpose) {
        Ok(Some(current)) => current,
        // A media save that became a recording, which the cancel below still ends.
        Ok(None) => {
            gone = true;
            job
        }
        Err(error) => {
            eprintln!("queue: {error}");
            job
        }
    };
    // A running attempt applies its own cancel and reports its own states.
    if job.state == JobState::Running {
        return None;
    }
    let cancelled = (lock(slot).cancelled).remove(&(job.item, job.purpose == Purpose::Chat));
    if cancelled && job.state.is_open() {
        match queue::cancel_save(workspace, job.item, job.purpose) {
            Ok(Some(record)) if record.purpose == Purpose::Record => {
                // Under the lock, so the recording is still open when told to end.
                recorder.finish(record.item);
                // One that has begun reports its end on the live subscribers.
                let quality = Some(record.quality.into());
                return (record.state == JobState::Waiting)
                    .then_some((record, DownloadStatusDto::Cancelled { quality }));
            }
            Ok(Some(cancelled)) => job = cancelled,
            // Its promotion took the save over, and shows the item from now on.
            Ok(None) => return Some((job, DownloadStatusDto::Dropped)),
            Err(error) => eprintln!("queue: {error}"),
        }
    }
    let held = job.waits_while_hidden() && workspace.is_hidden(job.item).unwrap_or(false);
    let status = if held || gone && job.state.is_open() {
        // The recording shows the item from now on, or nothing does while it is hidden.
        DownloadStatusDto::Dropped
    } else {
        job_status(&job, retries)?
    };
    Some((job, status))
}

#[cfg(test)]
pub(super) mod tests {
    use fermata_core::archive::{self, Archive, Channel, Item, ItemId};
    use fermata_core::queue::{Account, Origin};
    use fermata_core::rules::{BatchId, RuleId};
    use fermata_core::youtube::Backoff;
    use fermata_core::youtube::download::Quality;
    use jiff::Timestamp;

    use super::*;

    pub(in super::super) struct SignedOut;

    impl Account for SignedOut {
        fn signed_in(&self) -> bool {
            false
        }

        fn session(&self) -> u64 {
            0
        }

        fn sign_in(&self) -> Option<u64> {
            None
        }
    }

    /// A Library over a disposable Archive with `count` items that have no media. The folder
    /// comes first, so a destructuring `let` drops it last, after the Library closes its files.
    fn library(count: usize) -> (tempfile::TempDir, Library, Vec<ItemId>) {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("index.db")).unwrap();
        let channel = Channel::new("Creator", vec![]);
        let _: archive::Saved = archive.create_channel(&channel, &mut workspace).unwrap();
        let items = (0..count)
            .map(|n| {
                let item = Item::new(format!("Video {n}"), None);
                let _: archive::Saved = archive
                    .create_item(channel.id(), &item, None, &[], &mut workspace)
                    .unwrap();
                item.id()
            })
            .collect();
        drop(workspace);
        let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
        (dir, library, items)
    }

    fn enqueue(library: &Library, item: ItemId, purpose: Purpose, origin: Origin) -> Job {
        let mut workspace = lock(&library.workspace);
        let now = Timestamp::now();
        queue::enqueue(&mut workspace, item, purpose, Quality::Best, origin, now).unwrap()
    }

    /// The messages that `jobs` lead to, each as its items, whether it is the chat, and states.
    fn told(
        library: &Library,
        slot: &Mutex<Slot>,
        jobs: Vec<Job>,
    ) -> Vec<Vec<(ItemId, bool, String)>> {
        let backoff = Mutex::new(Backoff::default());
        let retries = || RetryTimes::new(Timestamp::now(), &SignedOut, &backoff, &backoff);
        let mut messages = Vec::new();
        tell(
            library,
            &Recorder::default(),
            slot,
            jobs,
            retries,
            |events| {
                // No runner can take a job before its state is sent.
                assert!(library.workspace.try_lock().is_err());
                let state = |event: DownloadEventDto| {
                    let status = serde_json::to_value(event.status).unwrap();
                    (
                        event.item,
                        event.chat,
                        status["state"].as_str().unwrap().into(),
                    )
                };
                messages.push(events.into_iter().map(state).collect());
            },
        );
        messages
    }

    #[test]
    fn many_jobs_are_told_in_one_message() {
        let (_dir, library, items) = library(3);
        let origin = Origin::Batch(BatchId(1));
        let jobs = (items.iter())
            .map(|item| enqueue(&library, *item, Purpose::Media, origin))
            .collect();
        let queued = (items.iter()).map(|item| (*item, false, "queued".into()));
        assert_eq!(
            told(&library, &Mutex::default(), jobs),
            [queued.collect::<Vec<_>>()]
        );
        // Attachments jobs report no states.
        let attachments = enqueue(&library, items[0], Purpose::Attachments, origin);
        assert!(told(&library, &Mutex::default(), vec![attachments]).is_empty());
    }

    #[test]
    fn each_job_is_told_as_it_is_now() {
        let (_dir, library, items) = library(4);
        let [waits, hidden, cancelled, gone] = items[..] else {
            unreachable!("four items")
        };
        let rule = Origin::Rule(RuleId(1));
        let mut jobs: Vec<_> = (items[..3].iter())
            .map(|item| enqueue(&library, *item, Purpose::Media, rule))
            .collect();
        jobs.push(enqueue(&library, waits, Purpose::Chat, Origin::User));
        // Its row left the queue, as when a promotion took the save over.
        let mut left = jobs[0].clone();
        left.item = gone;
        jobs.push(left);
        // The person cancelled this one just before its attempt ended another way.
        let slot = Mutex::<Slot>::default();
        lock(&slot).cancelled.insert((cancelled, false));
        let _: archive::Saved = lock(&library.archive)
            .edit_user_work(
                hidden,
                Timestamp::now(),
                &mut lock(&library.workspace),
                |work| work.hidden = true,
            )
            .unwrap();

        assert_eq!(
            told(&library, &slot, jobs),
            [vec![
                (waits, false, "queued".into()),
                (hidden, false, "dropped".into()),
                (cancelled, false, "cancelled".into()),
                (waits, true, "queued".into()),
                (gone, false, "dropped".into()),
            ]]
        );
        let job = lock(&library.workspace).job(cancelled, Purpose::Media);
        assert_eq!(job.unwrap().unwrap().state, JobState::Cancelled);
        assert!(lock(&slot).cancelled.is_empty());
    }
}
