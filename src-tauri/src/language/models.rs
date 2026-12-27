//! The models of one purpose on this PC: the person's choice, the downloads and the installed
//! files. Each model has a folder with its GGUF, or with an unfinished `.part` and its schedule. A
//! folder without its GGUF is a download that was asked for.
#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;

use super::{
    Runtime,
    catalog::{Entry, Purpose},
    pc::Pc,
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

/// Holds the chosen model's ID, once a model is here.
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
    /// What a run opens: the choice, else another model that is here.
    installed: Option<&'static Entry>,
    /// The models that runs hold, one entry per run.
    held: Vec<&'static Entry>,
    /// What the person removed and [`Shared::sweep`] has yet to delete. Counts as gone.
    dropping: Vec<&'static Entry>,
    demand: Demand,
    /// The worker has something new to look at.
    news: bool,
    /// The model of the running attempt.
    fetching: Option<&'static Entry>,
    /// The models whose last attempt failed and that wait for the next.
    retrying: Vec<&'static Entry>,
    stop: bool,
}

/// Whether runs may bring the first model here.
#[derive(Default, PartialEq)]
enum Demand {
    #[default]
    None,
    Asked,
    /// The person removed the last model, so runs wait until the person asks again.
    Declined,
}

/// A verified model, whose file stays until this drops.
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
        self.shared.sweep(&mut state);
        self.shared.notify(&mut state);
    }
}

/// What Settings shows of a purpose.
pub(crate) struct Overview<'a> {
    pub pc: &'a Pc,
    pub models: Vec<(&'static Entry, Presence)>,
    pub recommended: &'static Entry,
    /// The model that runs use.
    pub installed: Option<&'static Entry>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Presence {
    Absent,
    Downloading(Download),
    Installed,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Download {
    /// The last attempt failed, or nothing downloads until the person asks again.
    pub retrying: bool,
    /// The share of a running transfer, `None` before it and while the file is hashed.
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
            state.installed = shared.find(&state);
        }
        Self {
            shared: Arc::new(shared),
            worker: Mutex::default(),
        }
    }

    /// Continues unfinished downloads, without asking for a first model.
    pub(crate) fn resume(&self) {
        let pending = self.shared.pending(&lock(&self.shared.state)).is_some();
        if pending {
            self.work();
        }
    }

    /// Asks for a first model for a run. Repeated requests respect the backoff.
    pub(crate) fn request(&self) {
        self.demand(|demand| *demand == Demand::None);
    }

    /// Asks for a first model for the person, also after they removed the last one.
    pub(crate) fn ask(&self) {
        self.demand(|demand| *demand != Demand::Asked);
    }

    /// The worker picks the model, as that can wait for the device list.
    fn demand(&self, rises: impl FnOnce(&Demand) -> bool) {
        {
            let mut state = lock(&self.shared.state);
            if state.installed.is_none() && rises(&state.demand) {
                state.demand = Demand::Asked;
                self.shared.notify(&mut state);
            }
        }
        self.work();
    }

    fn work(&self) {
        let mut worker = lock(&self.worker);
        if worker.is_none() {
            let shared = self.shared.clone();
            *worker = thread::Builder::new()
                .name(self.shared.purpose.folder.into())
                .spawn(move || shared.run())
                .ok();
        }
    }

    /// Tries failed downloads again without waiting for their turn.
    pub(crate) fn retry(&self) -> io::Result<()> {
        let shared = &self.shared;
        {
            let mut state = lock(&shared.state);
            for entry in shared.purpose.models {
                if shared.is_pending(&state, entry) {
                    asset::skip_wait(&shared.folder(entry))?;
                }
            }
            state.retrying.clear();
            shared.notify(&mut state);
        }
        self.ask();
        Ok(())
    }

    /// Downloads `id`, or tries again without waiting for its turn.
    pub(crate) fn fetch(&self, id: &str) -> Result<()> {
        let shared = &self.shared;
        let entry = shared.purpose.find(id).ok_or("unknown model")?;
        {
            let mut state = lock(&shared.state);
            shared.want(&mut state, entry)?;
            asset::skip_wait(&shared.folder(entry))?;
            state.retrying.retain(|other| *other != entry);
            // A run can still hold the file that the person removed.
            if shared.has(entry) {
                shared.land(&mut state, entry);
            }
            shared.notify(&mut state);
        }
        self.work();
        Ok(())
    }

    /// Cancels the download of `id` or deletes its file. What a run holds goes when the run ends.
    pub(crate) fn remove(&self, id: &str) -> Result<()> {
        let shared = &self.shared;
        let entry = shared.purpose.find(id).ok_or("unknown model")?;
        {
            let mut state = lock(&shared.state);
            if state.choice == Some(entry) {
                let mut models = shared.purpose.models.iter();
                let next = models.find(|other| *other != entry && shared.is_here(&state, other));
                shared.save_choice(next)?;
                state.choice = next;
            }
            if shared.folder(entry).is_dir() && !state.dropping.contains(&entry) {
                state.dropping.push(entry);
            }
            state.retrying.retain(|other| *other != entry);
            state.installed = shared.find(&state);
            if state.installed.is_none() {
                state.demand = Demand::Declined;
            }
            shared.sweep(&mut state);
            shared.notify(&mut state);
        }
        // Tries again what could not be deleted.
        self.work();
        Ok(())
    }

    /// Uses `id`, which has to be installed, from now on.
    pub(crate) fn choose(&self, id: &str) -> Result<()> {
        let shared = &self.shared;
        let entry = shared.purpose.find(id).ok_or("unknown model")?;
        let mut state = lock(&shared.state);
        if !shared.is_here(&state, entry) {
            return Err("not installed".into());
        }
        shared.save_choice(Some(entry))?;
        state.choice = Some(entry);
        state.installed = Some(entry);
        Ok(())
    }

    /// The model that runs use once one is installed.
    pub(crate) fn wanted(&self) -> &'static Entry {
        self.shared.wanted()
    }

    /// Continues what it shows as a download. Can take as long as the device list on the first
    /// call.
    pub(crate) fn overview(&self) -> Overview<'_> {
        self.resume();
        let shared = &self.shared;
        let pc = shared.pc();
        let state = lock(&shared.state);
        let presence = |entry| {
            if shared.is_here(&state, entry) {
                Presence::Installed
            } else if shared.is_pending(&state, entry) {
                Presence::Downloading(shared.download(&state, entry))
            } else {
                Presence::Absent
            }
        };
        Overview {
            pc,
            models: (shared.purpose.models.iter())
                .map(|entry| (entry, presence(entry)))
                .collect(),
            recommended: shared.purpose.recommended(pc),
            installed: state.installed,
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

    /// How the download that runs wait for goes. Never waits for the device list.
    pub(crate) fn download(&self) -> Download {
        let state = lock(&self.shared.state);
        match self.shared.coming(&state) {
            Some(entry) => self.shared.download(&state, entry),
            None => Download {
                retrying: state.demand == Demand::Declined,
                percent: None,
            },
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
                state.installed = shared.find(&state);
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

    fn is_here(&self, state: &State, entry: &Entry) -> bool {
        !state.dropping.contains(&entry) && self.has(entry)
    }

    /// Whether its download was asked for and is not done.
    fn is_pending(&self, state: &State, entry: &Entry) -> bool {
        !state.dropping.contains(&entry) && self.folder(entry).is_dir() && !self.has(entry)
    }

    fn pending(&self, state: &State) -> Option<&'static Entry> {
        let mut models = self.purpose.models.iter();
        models.find(|entry| self.is_pending(state, entry))
    }

    /// The installed model to use now, preferably the choice.
    fn find(&self, state: &State) -> Option<&'static Entry> {
        let models = self.purpose.models.iter();
        (state.choice.into_iter())
            .chain(models)
            .find(|entry| self.is_here(state, entry))
    }

    /// The model that is first to be used, as far as the person or a run settled it.
    fn coming(&self, state: &State) -> Option<&'static Entry> {
        state.choice.or_else(|| self.pending(state))
    }

    fn download(&self, state: &State, entry: &Entry) -> Download {
        Download {
            retrying: state.retrying.contains(&entry),
            percent: (state.fetching.is_some_and(|fetching| fetching == entry))
                .then(|| self.transfer.percent())
                .flatten(),
        }
    }

    fn pc(&self) -> &Pc {
        self.pc.get_or_init(|| (self.probe)())
    }

    fn wanted(&self) -> &'static Entry {
        let coming = self.coming(&lock(&self.state));
        coming
            .or(self.purpose.everywhere())
            .unwrap_or_else(|| self.purpose.recommended(self.pc()))
    }

    fn save_choice(&self, choice: Option<&Entry>) -> io::Result<()> {
        let path = self.folder.join(CHOICE);
        match choice {
            Some(entry) => asset::replace(&path, entry.id),
            None => gone(fs::remove_file(path)),
        }
    }

    /// Makes `entry` a download, or takes back its removal.
    fn want(&self, state: &mut State, entry: &Entry) -> io::Result<()> {
        fs::create_dir_all(self.folder(entry))?;
        state.dropping.retain(|other| *other != entry);
        Ok(())
    }

    /// Uses the first model that is here at once. A later one changes nothing in use.
    fn land(&self, state: &mut State, entry: &'static Entry) {
        if state.choice.is_none() || state.installed.is_none() {
            let used = state.installed.unwrap_or(entry);
            // An unsaved choice still holds in this launch.
            let _ = self.save_choice(Some(used));
            state.choice = Some(used);
        }
        state.installed = self.find(state);
    }

    /// Deletes what the person removed, except what a run holds or the running attempt writes.
    fn sweep(&self, state: &mut State) {
        let (held, fetching) = (&state.held, state.fetching);
        state.dropping.retain(|entry| {
            held.contains(entry)
                || fetching == Some(entry)
                || gone(fs::remove_dir_all(self.folder(entry))).is_err()
        });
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

    /// One look at every download, one after the other. Returns the wait before the next attempt,
    /// or `None` with nothing left to do.
    fn step(&self) -> Option<Duration> {
        let mut waits: Vec<_> = self.supply().into_iter().collect();
        for entry in self.purpose.models {
            let pending = {
                let mut state = lock(&self.state);
                if state.stop {
                    return None;
                }
                let pending = self.is_pending(&state, entry);
                if pending {
                    state.fetching = Some(entry);
                    state.retrying.retain(|other| *other != entry);
                }
                pending
            };
            let wait = pending.then(|| self.attempt(entry)).flatten();
            let mut state = lock(&self.state);
            state.fetching = None;
            if self.is_here(&state, entry) {
                self.land(&mut state, entry);
            } else if self.is_pending(&state, entry)
                && let Some(wait) = wait
            {
                state.retrying.push(entry);
                waits.push(wait);
            }
            self.sweep(&mut state);
            if !state.dropping.is_empty() {
                waits.push(asset::RETRY);
            }
        }
        waits.into_iter().min()
    }

    /// Makes the wanted model a download if runs ask for one and none is here or on its way.
    fn supply(&self) -> Option<Duration> {
        let lacks = |state: &State| {
            state.demand == Demand::Asked
                && state.installed.is_none()
                && self.pending(state).is_none()
        };
        if !lacks(&lock(&self.state)) {
            return None;
        }
        let wanted = self.wanted();
        let mut state = lock(&self.state);
        // The device list takes long enough for the person to change it.
        if !lacks(&state) {
            return None;
        }
        let error = self.want(&mut state, wanted).err()?;
        drop(state);
        let asset = self.purpose.asset;
        Some(asset::failed_download(
            asset,
            &self.folder(wanted),
            false,
            &error,
        ))
    }

    /// `None` once it is installed or no longer wanted.
    fn attempt(&self, entry: &'static Entry) -> Option<Duration> {
        let folder = self.folder(entry);
        let stopped = || {
            let state = lock(&self.state);
            state.stop || state.dropping.contains(&entry)
        };
        let result = asset::next_writer(&self.folder).and_then(|_lock| {
            // The process before this one can have finished it.
            if self.has(entry) {
                return Ok(Duration::ZERO);
            }
            asset::attempt(&folder, self.purpose.asset, None, || {
                let done = (self.hub).install(
                    &entry.pin,
                    &folder,
                    &self.transfer,
                    self.space,
                    &stopped,
                )?;
                Ok(done.then_some((i64::from(entry.version), entry.pin.size)))
            })
        });
        match result {
            Ok(_) if self.has(entry) || stopped() => None,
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
}

/// Counts what is not there as deleted.
fn gone(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
