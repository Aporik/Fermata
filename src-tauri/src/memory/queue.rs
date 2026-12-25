//! One background thread that takes one channel at a time, and how each channel's newest run goes.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use fermata_core::archive::ChannelId;
use fermata_core::import::Cancel;

use crate::asset::runtime;
use crate::media::{Library, lock};

/// What a page follows of a run.
pub(super) trait Progress: Clone + Default + Send + 'static {
    /// Of a run that waits for its turn.
    fn queued() -> Self;
    /// The run is over. `error` tells why it ended early.
    fn end(&mut self, error: Option<String>);
}

/// A run of one channel. `W` tells what it does, and a greater one does all that a lesser one does.
#[derive(Clone)]
pub(super) struct Run<W> {
    id: u64,
    pub channel: ChannelId,
    pub work: W,
    pub cancel: Cancel,
}

#[derive(Default)]
pub(super) struct ChannelQueue<W, P>(Mutex<Desk<W, P>>);

#[derive(Default)]
struct Desk<W, P> {
    /// The thread runs.
    working: bool,
    active: Option<Run<W>>,
    waiting: VecDeque<Run<W>>,
    /// Of each channel's newest run, which its ID names. An older one that has yet to end must not
    /// change it.
    progress: HashMap<ChannelId, (u64, P)>,
    last_id: u64,
}

impl<W, P> Desk<W, P> {
    fn update(&mut self, run: &Run<W>, change: impl FnOnce(&mut P)) {
        if let Some((id, progress)) = self.progress.get_mut(&run.channel)
            && *id == run.id
        {
            change(progress);
        }
    }
}

impl<W: Copy + Ord + Send + 'static, P: Progress> ChannelQueue<W, P> {
    /// Queues a run unless one that does as much is there already. `perform` does the work of every
    /// run until none waits.
    pub fn start(
        self: &Arc<Self>,
        library: &Library,
        channel: ChannelId,
        work: W,
        perform: impl Fn(&Run<W>) -> Result<(), String> + Send + 'static,
    ) {
        let mut desk = lock(&self.0);
        if let Some(run) = desk.waiting.iter_mut().find(|run| run.channel == channel) {
            run.work = run.work.max(work);
            return;
        }
        let covers =
            |run: &Run<W>| run.channel == channel && !run.cancel.is_cancelled() && run.work >= work;
        if desk.active.as_ref().is_some_and(covers) {
            return;
        }
        desk.last_id += 1;
        let id = desk.last_id;
        desk.progress.insert(channel, (id, P::queued()));
        desk.waiting.push_back(Run {
            id,
            channel,
            work,
            cancel: Cancel::default(),
        });
        if desk.working {
            return;
        }
        let stop = Cancel::default();
        let (queue, quits) = (self.clone(), stop.clone());
        desk.working = (library.jobs).spawn(stop, move || {
            runtime::lower_priority();
            queue.run(&perform, &quits);
        });
        if !desk.working {
            // The app quits.
            desk.waiting.clear();
            desk.progress.remove(&channel);
        }
    }

    /// Ends the channel's runs. What they finished stays.
    pub fn cancel(&self, channel: ChannelId) {
        let mut desk = lock(&self.0);
        if let Some(at) = desk.waiting.iter().position(|run| run.channel == channel)
            && let Some(run) = desk.waiting.remove(at)
        {
            desk.update(&run, |progress| progress.end(None));
        }
        // It reports its own end.
        if let Some(run) = desk.active.as_ref().filter(|run| run.channel == channel) {
            run.cancel.cancel();
        }
    }

    /// Ends every run, as quitting does.
    pub fn stop(&self) {
        let mut desk = lock(&self.0);
        for run in std::mem::take(&mut desk.waiting) {
            desk.progress.remove(&run.channel);
        }
        if let Some(run) = &desk.active {
            run.cancel.cancel();
        }
    }

    pub fn progress(&self, channel: ChannelId) -> P {
        let desk = lock(&self.0);
        let progress = desk.progress.get(&channel);
        progress.map_or_else(P::default, |(_, progress)| progress.clone())
    }

    /// Changes the progress of `run`, unless a newer run of its channel took its place.
    pub fn update(&self, run: &Run<W>, change: impl FnOnce(&mut P)) {
        lock(&self.0).update(run, change);
    }

    /// Works until nothing waits or the app quits.
    fn run(&self, perform: &impl Fn(&Run<W>) -> Result<(), String>, stop: &Cancel) {
        loop {
            let run = {
                let mut desk = lock(&self.0);
                let next = desk.waiting.pop_front();
                let Some(mut run) = next.filter(|_| !stop.is_cancelled()) else {
                    desk.working = false;
                    return;
                };
                run.cancel = stop.child();
                desk.active = Some(run.clone());
                run
            };
            let result = perform(&run);
            let mut desk = lock(&self.0);
            desk.active = None;
            desk.update(&run, |progress| progress.end(result.err()));
        }
    }
}
