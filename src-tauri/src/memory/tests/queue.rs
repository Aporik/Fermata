//! Runs of one channel that follow each other closely.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use super::super::backfill::MemoryFetchProgress;
use super::super::queue::ChannelQueue;
use super::*;

struct Held {
    f: Fixture,
    queue: Arc<ChannelQueue<bool, MemoryFetchProgress>>,
    /// Told what each run does as it starts.
    started: Receiver<bool>,
    begun: Sender<bool>,
    /// Lets the run at work end with a result.
    end: Sender<Result<(), String>>,
    ends: Arc<Mutex<Receiver<Result<(), String>>>>,
}

impl Held {
    fn new() -> Self {
        let (begun, started) = channel();
        let (end, ends) = channel();
        Self {
            f: fixture(),
            queue: Arc::default(),
            started,
            begun,
            end,
            ends: Arc::new(Mutex::new(ends)),
        }
    }

    /// Each run counts one of one item done after it is let go, as a run that notices late that it
    /// was cancelled does.
    fn start(&self, work: bool) {
        let (queue, begun, ends) = (self.queue.clone(), self.begun.clone(), self.ends.clone());
        (self.queue).start(&self.f.library, self.f.channel, work, move |run| {
            queue.update(run, |progress| progress.total = 1);
            begun.send(run.work).unwrap();
            let result = lock(&ends).recv().unwrap();
            queue.update(run, |progress| {
                progress.done += 1;
                progress.fetched += 1;
            });
            result
        });
    }

    fn began(&self) -> bool {
        self.started.recv_timeout(Duration::from_secs(60)).unwrap()
    }

    fn progress(&self) -> MemoryFetchProgress {
        self.queue.progress(self.f.channel)
    }

    fn ended(&self) -> MemoryFetchProgress {
        let start = Instant::now();
        while self.progress().running {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::park_timeout(Duration::from_millis(5));
        }
        self.progress()
    }
}

fn running(total: u32) -> MemoryFetchProgress {
    MemoryFetchProgress {
        running: true,
        total,
        ..Default::default()
    }
}

#[test]
fn a_cancelled_run_leaves_the_progress_of_the_next_one_alone() {
    let held = Held::new();
    held.start(false);
    held.began();
    held.queue.cancel(held.f.channel);
    held.start(false);
    assert_eq!(held.progress(), running(0));
    held.end.send(Err("old".into())).unwrap();
    held.began();
    assert_eq!(held.progress(), running(1));
    held.end.send(Ok(())).unwrap();
    let progress = held.ended();
    assert_eq!((progress.total, progress.done), (1, 1));
    assert_eq!((progress.fetched, progress.error), (1, None));
}

#[test]
fn a_run_cancelled_while_an_older_one_winds_down_counts_as_ended() {
    let held = Held::new();
    held.start(false);
    held.began();
    held.queue.cancel(held.f.channel);
    held.start(false);
    held.queue.cancel(held.f.channel);
    assert_eq!(held.progress(), MemoryFetchProgress::default());
    held.end.send(Err("old".into())).unwrap();
    held.start(false);
    held.began();
    held.end.send(Err("new".into())).unwrap();
    assert_eq!(held.ended().error.as_deref(), Some("new"));
}

#[test]
fn a_run_that_does_more_follows_and_one_that_does_as_much_is_not_queued_twice() {
    let held = Held::new();
    held.start(false);
    assert!(!held.began());
    held.start(false);
    assert_eq!(held.progress(), running(1));
    held.start(true);
    held.start(false);
    held.end.send(Ok(())).unwrap();
    assert!(held.began());
    held.start(true);
    held.end.send(Ok(())).unwrap();
    assert_eq!(held.ended().done, 1);
    assert!(held.started.try_recv().is_err());
}
