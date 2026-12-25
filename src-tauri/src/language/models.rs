//! The models of one purpose on this PC: the person's choice, the download and the installed
//! file. Each model has a folder with its GGUF, or with an unfinished `.part` and its schedule.
#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;

use super::{
    Runtime,
    catalog::{Entry, Purpose},
    pc::{Gpu, Pc},
};
use crate::asset::{self, Result, demand::check_space, hub::Hub, package::Transfer, runtime};
use crate::media::lock;
use fermata_core::import::Cancel;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

/// Holds the chosen model's ID. Without it this PC follows the recommendation.
const CHOICE: &str = "choice";

pub(crate) struct Models {
    shared: Arc<Shared>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
}

struct Shared {
    folder: PathBuf,
    purpose: &'static Purpose,
    hub: Hub,
    space: fn(&Path, u64) -> io::Result<()>,
    probe: Box<dyn Fn() -> Pc + Send + Sync>,
    /// Read once per launch, on first need.
    pc: OnceLock<Pc>,
    transfer: Transfer,
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    choice: Option<&'static Entry>,
    /// What a run opens: the wanted model, else the one it replaces.
    installed: Option<&'static Entry>,
    /// The models that runs hold, one entry per run.
    held: Vec<&'static Entry>,
    /// The worker has something new to look at.
    news: bool,
    /// The model of the running attempt, which can be one that is no longer wanted.
    fetching: Option<&'static Entry>,
    /// The model whose last attempt failed, while the worker waits for the next.
    retrying: Option<&'static Entry>,
    /// The purpose runs through an API. Nothing downloads, and every installed file stays.
    idle: bool,
    stop: bool,
}

/// A verified model. No download deletes its file before this drops.
pub(crate) struct Opened {
    /// The absolute path of the GGUF to pass to [`Runtime::run`].
    pub gguf: PathBuf,
    pub id: &'static str,
    pub version: u32,
    pub sha256: &'static str,
    pub(super) _hold: Option<Hold>,
}

pub(super) struct Hold {
    shared: Arc<Shared>,
    entry: &'static Entry,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut state = lock(&self.shared.state);
        if let Some(at) = state.held.iter().position(|held| *held == self.entry) {
            state.held.swap_remove(at);
        }
        self.shared.notify(&mut state);
    }
}

/// What Settings shows of a purpose.
pub(crate) struct Overview<'a> {
    pub pc: &'a Pc,
    pub models: &'static [Entry],
    /// The models whose files are here already.
    pub installed: Vec<&'static Entry>,
    pub recommended: &'static Entry,
    pub wanted: &'static Entry,
    /// Set while the wanted model is on its way.
    pub download: Option<Download>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Download {
    /// The last attempt failed.
    pub retrying: bool,
    /// The share of a running transfer, `None` while the file is hashed.
    pub percent: Option<u8>,
}

impl Models {
    pub(super) fn new(models: &Path, purpose: &'static Purpose) -> Self {
        let probe = || Pc::read(Runtime::bundled().ok().as_ref());
        Self::with(models, purpose, Hub::public(), check_space, probe)
    }

    pub(super) fn with(
        models: &Path,
        purpose: &'static Purpose,
        hub: Hub,
        space: fn(&Path, u64) -> io::Result<()>,
        probe: impl Fn() -> Pc + Send + Sync + 'static,
    ) -> Self {
        let folder = models.join(purpose.folder);
        let choice =
            (fs::read_to_string(folder.join(CHOICE)).ok()).and_then(|id| purpose.find(id.trim()));
        let shared = Shared {
            folder,
            purpose,
            hub,
            space,
            probe: Box::new(probe),
            pc: OnceLock::new(),
            transfer: Transfer::default(),
            state: Mutex::default(),
            wake: Condvar::new(),
        };
        {
            let mut state = lock(&shared.state);
            state.choice = choice;
            state.installed = shared.find(choice);
        }
        Self {
            shared: Arc::new(shared),
            worker: Mutex::default(),
        }
    }

    /// Continues an unfinished download or cleanup, without asking for a first model. Follows
    /// a new recommendation only once the PC is known, as a launch does not wait for that.
    pub(crate) fn resume(&self) {
        let shared = &self.shared;
        let folders = shared.folders();
        let choice = lock(&shared.state).choice;
        let wanted = choice.or_else(|| shared.pc.get().map(|_| shared.wanted()));
        let settled = folders.len() == 1
            && (lock(&shared.state).installed).is_some_and(|now| wanted.is_none_or(|w| w == now));
        if !folders.is_empty() && !settled {
            self.request();
        }
    }

    /// Leaves the files as they are until the next [`Models::choose`]. A running download stops
    /// and keeps what it has.
    pub(crate) fn rest(&self) {
        let mut state = lock(&self.shared.state);
        state.idle = true;
        state.retrying = None;
        self.shared.notify(&mut state);
    }

    /// Asks for the wanted model. Repeated requests respect the backoff.
    pub(crate) fn request(&self) {
        if lock(&self.shared.state).idle {
            return;
        }
        let mut worker = lock(&self.worker);
        if worker.is_none() {
            let shared = self.shared.clone();
            *worker = thread::Builder::new()
                .name(self.shared.purpose.folder.into())
                .spawn(move || shared.run())
                .ok();
        }
    }

    /// Tries a failed download again without waiting for its turn.
    pub(crate) fn retry(&self) -> io::Result<()> {
        let wanted = self.shared.wanted();
        asset::skip_wait(&self.shared.folder(wanted))?;
        {
            let mut state = lock(&self.shared.state);
            state.retrying = None;
            self.shared.notify(&mut state);
        }
        self.request();
        Ok(())
    }

    /// Reads the PC before continuing, as it can suit another model than the one an earlier
    /// launch installed.
    pub(crate) fn current(&self) -> Overview<'_> {
        self.shared.pc();
        self.resume();
        self.overview()
    }

    /// Uses `id` on this PC from now on. Downloads it if a model was asked for before.
    pub(crate) fn choose(&self, id: &str) -> Result<()> {
        let shared = &self.shared;
        let entry = shared.purpose.find(id).ok_or("unknown model")?;
        let asked = !shared.folders().is_empty();
        {
            let mut state = lock(&shared.state);
            fs::create_dir_all(&shared.folder)?;
            asset::replace(&shared.folder.join(CHOICE), entry.id)?;
            state.choice = Some(entry);
            state.idle = false;
            state.retrying = None;
            state.installed = shared.find(Some(entry));
            let _ = asset::skip_wait(&shared.folder(entry));
            shared.notify(&mut state);
        }
        if asked {
            self.request();
        }
        Ok(())
    }

    /// The model to use once it is installed.
    pub(crate) fn wanted(&self) -> &'static Entry {
        self.shared.wanted()
    }

    /// Can take as long as the device list on the first call.
    pub(crate) fn overview(&self) -> Overview<'_> {
        let shared = &self.shared;
        let wanted = shared.wanted();
        let coming =
            lock(&self.worker).is_some() && !lock(&shared.state).idle && !shared.has(wanted);
        Overview {
            pc: shared.pc(),
            models: shared.purpose.models,
            installed: (shared.purpose.models.iter())
                .filter(|entry| shared.has(entry))
                .collect(),
            recommended: shared.purpose.recommended(shared.pc()),
            wanted,
            download: coming.then(|| self.download()),
        }
    }

    /// Can take as long as the device list on the first call.
    pub(crate) fn pc(&self) -> Pc {
        *self.shared.pc()
    }

    pub(crate) fn ready(&self) -> bool {
        self.installed().is_some()
    }

    /// The model that [`Models::open`] opens.
    pub(crate) fn installed(&self) -> Option<&'static Entry> {
        lock(&self.shared.state).installed
    }

    /// How the wanted model's download goes. Never waits for the device list.
    pub(crate) fn download(&self) -> Download {
        let state = lock(&self.shared.state);
        // Without a choice, the worker only ever looks at the wanted model.
        let wanted = |entry| state.choice.is_none_or(|choice| choice == entry);
        Download {
            retrying: state.retrying.is_some_and(wanted),
            percent: (state.fetching.is_some_and(wanted))
                .then(|| self.shared.transfer.percent())
                .flatten(),
        }
    }

    /// Hashes the installed model and holds it for a run. A damaged file is deleted and
    /// downloaded again. `None` once cancelled.
    pub(crate) fn open(&self, cancel: &Cancel) -> Result<Option<Opened>> {
        let shared = &self.shared;
        let entry = {
            let mut state = lock(&shared.state);
            let entry = state.installed.ok_or("no installed model")?;
            state.held.push(entry);
            entry
        };
        let hold = Hold {
            shared: shared.clone(),
            entry,
        };
        let gguf = entry.pin.path(&shared.folder(entry));
        let intact = match entry.pin.matches(&gguf, || cancel.is_cancelled()) {
            // Cancellation says nothing about the file.
            _ if cancel.is_cancelled() => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            result => result?,
        };
        if !intact {
            let _ = fs::remove_file(&gguf);
            {
                let mut state = lock(&shared.state);
                state.installed = shared.find(state.choice);
            }
            // The drop wakes the worker.
            drop(hold);
            self.request();
            return Err("damaged model".into());
        }
        Ok(Some(Opened {
            gguf: std::path::absolute(gguf)?,
            id: entry.id,
            version: entry.version,
            sha256: entry.pin.sha256,
            _hold: Some(hold),
        }))
    }

    /// Ends the worker and waits for it, so nothing keeps the folder open or writes to it.
    fn stop(&self) -> thread::Result<()> {
        {
            let mut state = lock(&self.shared.state);
            state.stop = true;
            self.shared.notify(&mut state);
        }
        let worker = lock(&self.worker).take();
        worker.map_or(Ok(()), thread::JoinHandle::join)
    }
}

impl Drop for Models {
    /// Quitting the app exits the process without this, so it never waits for a slow read.
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl Shared {
    fn folder(&self, entry: &Entry) -> PathBuf {
        self.folder.join(entry.folder())
    }

    fn has(&self, entry: &Entry) -> bool {
        entry.pin.is_in(&self.folder(entry))
    }

    /// The installed model to use now, preferably `wanted`.
    fn find(&self, wanted: Option<&'static Entry>) -> Option<&'static Entry> {
        let models = self.purpose.models.iter();
        wanted
            .into_iter()
            .chain(models)
            .find(|entry| self.has(entry))
    }

    /// The folder of each model that was ever asked for.
    fn folders(&self) -> Vec<PathBuf> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        entries
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .collect()
    }

    fn pc(&self) -> &Pc {
        self.pc.get_or_init(|| (self.probe)())
    }

    fn wanted(&self) -> &'static Entry {
        let choice = lock(&self.state).choice;
        choice.or(self.purpose.everywhere()).unwrap_or_else(|| {
            let pc = self.pc();
            let installed = lock(&self.state).installed;
            match pc.gpu {
                // One failed device list is no reason to replace a model that works.
                Gpu::Unknown => installed,
                _ => None,
            }
            .unwrap_or_else(|| self.purpose.recommended(pc))
        })
    }

    fn notify(&self, state: &mut State) {
        state.news = true;
        self.wake.notify_all();
    }

    fn run(&self) {
        runtime::lower_priority();
        loop {
            let due = self.step().map(|wait| (SystemTime::now() + wait, wait));
            let mut state = lock(&self.state);
            while !state.news && !state.stop {
                // Recheck the wall clock after sleep, as timers can pause.
                let left = match due {
                    None => asset::DAY,
                    Some((at, wait)) => match at.duration_since(SystemTime::now()) {
                        Ok(left) if left <= wait => left.min(asset::RETRY),
                        _ => break,
                    },
                };
                let woken = self.wake.wait_timeout(state, left);
                state = woken.unwrap_or_else(PoisonError::into_inner).0;
            }
            if state.stop {
                return;
            }
            state.news = false;
        }
    }

    /// One look at the wanted model. Returns the wait before the next attempt, or `None` with
    /// nothing left to do.
    fn step(&self) -> Option<Duration> {
        if lock(&self.state).idle {
            return None;
        }
        let wanted = self.wanted();
        let mut wait = None;
        if !self.has(wanted) {
            {
                let mut state = lock(&self.state);
                state.fetching = Some(wanted);
                state.retrying = None;
            }
            wait = self.fetch(wanted);
        }
        let mut state = lock(&self.state);
        state.fetching = None;
        state.retrying = wait.map(|_| wanted);
        // Another choice can arrive at any time, and its files must stay.
        if self.has(wanted) && !state.idle && state.choice.is_none_or(|choice| choice == wanted) {
            state.installed = Some(wanted);
            self.tidy(&state, wanted);
        }
        wait
    }

    /// `None` once it is installed or no longer wanted.
    fn fetch(&self, wanted: &'static Entry) -> Option<Duration> {
        let folder = self.folder(wanted);
        let stopped = || {
            let state = lock(&self.state);
            state.stop || state.idle || state.choice.is_some_and(|choice| choice != wanted)
        };
        let result = asset::next_writer(&self.folder).and_then(|_lock| {
            // The process before this one can have finished it.
            if self.has(wanted) {
                return Ok(Duration::ZERO);
            }
            fs::create_dir_all(&folder)?;
            asset::attempt(&folder, self.purpose.asset, None, || {
                let done = (self.hub).install(
                    &wanted.pin,
                    &folder,
                    &self.transfer,
                    self.space,
                    &stopped,
                )?;
                Ok(done.then_some((i64::from(wanted.version), wanted.pin.size)))
            })
        });
        match result {
            Ok(_) if self.has(wanted) || stopped() => None,
            Ok(left) => Some(left),
            Err(error) => {
                let asset = self.purpose.asset;
                Some(asset::failed_download(
                    asset,
                    &folder,
                    false,
                    error.as_ref(),
                ))
            }
        }
    }

    /// Deletes every other model that no run holds. What a run holds goes when it ends.
    fn tidy(&self, state: &State, keep: &Entry) {
        let kept: Vec<_> = (state.held.iter().copied())
            .chain([keep])
            .map(|entry| self.folder(entry))
            .collect();
        for folder in self.folders() {
            if !kept.contains(&folder) {
                let _ = fs::remove_dir_all(folder);
            }
        }
    }
}
