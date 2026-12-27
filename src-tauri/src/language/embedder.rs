//! Turns texts into vectors that compare by meaning, always on this PC. One thread holds the
//! server, which starts with the first texts and leaves after a minute without any. A search goes
//! ahead of the documents of an indexing run, which come in small batches.

#[cfg(test)]
#[path = "embedder_tests.rs"]
pub(crate) mod tests;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use fermata_core::archive::summary::Device;
use fermata_core::import::Cancel;
use fermata_core::language::Error;
use serde::Serialize;
use specta::Type;

use super::models::{Models, Opened};
use super::{LEAST_FREE, Result, Runtime, Session, catalog, child, pc, turn};
use crate::media::lock;

const CONTEXT_TOKENS: u32 = 2048;
const BATCH: usize = 16;
/// A longer text is cut here, as the server refuses one that does not fit its context.
const LONGEST: usize = 1200;
/// A GPU with less memory of its own is left to the translator and the summaries.
const ROOMY: u64 = 12_000_000_000;
/// Covers a start on the GPU, then one on the CPU, behind another batch.
const PATIENCE: Duration = Duration::from_secs(20 * 60);
/// How long a search waits for its turn behind documents before words alone have to do.
const BUSY: Duration = Duration::from_millis(2_500);
/// How long it waits otherwise, which covers most starts. One that takes longer goes on for the
/// next search.
const COLD: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum EmbeddingModelState {
    NotInstalled {
        /// The size of the download in bytes.
        #[specta(type = u32)]
        size: u64,
    },
    Downloading {
        /// Null before the transfer and while the file is checked.
        percent: Option<u8>,
        /// The last attempt failed. It goes on by itself later.
        retrying: bool,
        #[specta(type = u32)]
        size: u64,
    },
    /// The model loads.
    Preparing,
    Ready,
    /// The runtime failed. Nothing starts it until a retry.
    Failed,
}

pub(crate) struct Embedder(Arc<Shared>);

struct Shared {
    models: Models,
    runtime: Result<Runtime>,
    /// The memory of its own that the GPU of a name has, in bytes.
    own: fn(&str) -> u64,
    /// How long an unused model stays loaded.
    idle: Duration,
    stop: Cancel,
    desk: Mutex<Desk>,
    wake: Condvar,
}

#[derive(Default)]
struct Desk {
    queries: VecDeque<Job>,
    documents: VecDeque<Job>,
    /// The thread works on documents.
    indexing: bool,
    /// Ends the last search.
    search: Cancel,
    /// The person asked for the model in this launch.
    asked: bool,
    loading: bool,
    failed: bool,
    worker: Option<thread::JoinHandle<()>>,
}

struct Job {
    inputs: Vec<String>,
    cancel: Cancel,
    reply: Sender<Result<Vec<Vec<f32>>>>,
}

/// What the thread keeps between jobs.
#[derive(Default)]
struct Held<'a> {
    /// The file is checked once. Its hold also keeps it from being deleted.
    opened: Option<Opened>,
    session: Option<Session<'a>>,
    /// The GPU is too small, which never changes.
    small: bool,
    /// A server failed since the model last unloaded, which keeps the next one off the GPU.
    failed: bool,
}

/// Whether to run on a GPU with `own` memory of its own, `free` of it unused.
fn suits(own: u64, free: u64) -> bool {
    own >= ROOMY && free >= LEAST_FREE
}

impl Embedder {
    pub(crate) fn new(models: &Path) -> Self {
        Self::with(
            Models::new(models, &catalog::EMBEDDING),
            Runtime::bundled(),
            pc::dedicated,
        )
    }

    fn with(models: Models, runtime: Result<Runtime>, own: fn(&str) -> u64) -> Self {
        Self(Arc::new(Shared {
            models,
            runtime: runtime.map(Runtime::embedding),
            own,
            idle: Duration::from_secs(60),
            stop: Cancel::default(),
            desk: Mutex::default(),
            wake: Condvar::new(),
        }))
    }

    pub(crate) fn status(&self) -> EmbeddingModelState {
        let Shared { models, desk, .. } = &*self.0;
        let desk = lock(desk);
        if models.ready() {
            return match () {
                () if desk.failed => EmbeddingModelState::Failed,
                () if desk.loading => EmbeddingModelState::Preparing,
                () => EmbeddingModelState::Ready,
            };
        }
        let size = models.wanted().pin.size;
        let Some(download) = models.download().filter(|_| desk.asked) else {
            return EmbeddingModelState::NotInstalled { size };
        };
        EmbeddingModelState::Downloading {
            percent: download.percent,
            retrying: download.retrying,
            size,
        }
    }

    /// Downloads the model if it is missing.
    pub(crate) fn request(&self) {
        lock(&self.0.desk).asked = true;
        if !self.0.models.ready() {
            self.0.models.request();
        }
    }

    /// Tries a failed download or start again now.
    pub(crate) fn retry(&self) -> std::io::Result<()> {
        {
            let mut desk = lock(&self.0.desk);
            desk.asked = true;
            desk.failed = false;
        }
        if self.0.models.ready() {
            return Ok(());
        }
        self.0.models.retry()
    }

    /// The model is here and did not fail.
    pub(crate) fn is_ready(&self) -> bool {
        self.0.models.ready() && !lock(&self.0.desk).failed
    }

    /// The ID of the model, by which its vectors are saved.
    pub(crate) fn model(&self) -> &'static str {
        self.0.models.wanted().id
    }

    /// Ends the search before this one, which nobody waits for any more. The token is for
    /// [`Self::embed_query`].
    pub(crate) fn next_search(&self) -> Cancel {
        let next = Cancel::default();
        std::mem::replace(&mut lock(&self.0.desk).search, next.clone()).cancel();
        next
    }

    /// Fails with [`Error::Timeout`] rather than keep a search waiting for long.
    pub(crate) fn embed_query(&self, text: &str, cancel: &Cancel) -> Result<Vec<f32>> {
        let input = format!("task: search result | query: {}", cut(text));
        let patience = {
            let desk = lock(&self.0.desk);
            let busy = desk.indexing || !desk.documents.is_empty();
            if busy { BUSY } else { COLD }
        };
        let vectors = self.ask(vec![input], cancel, patience, |desk| &mut desk.queries)?;
        vectors.into_iter().next().ok_or(Error::Protocol)
    }

    /// One vector per text, in their order.
    pub(crate) fn embed_documents(
        &self,
        texts: &[impl AsRef<str>],
        cancel: &Cancel,
    ) -> Result<Vec<Vec<f32>>> {
        let mut vectors = Vec::with_capacity(texts.len());
        for batch in texts.chunks(BATCH) {
            let inputs = (batch.iter())
                .map(|text| format!("title: none | text: {}", cut(text.as_ref())))
                .collect();
            vectors.extend(self.ask(inputs, cancel, PATIENCE, |desk| &mut desk.documents)?);
        }
        Ok(vectors)
    }

    /// Returns as soon as `cancel` does. A request under way ends on its own.
    fn ask(
        &self,
        inputs: Vec<String>,
        cancel: &Cancel,
        patience: Duration,
        queue: fn(&mut Desk) -> &mut VecDeque<Job>,
    ) -> Result<Vec<Vec<f32>>> {
        let (reply, answer) = mpsc::channel();
        let job = cancel.child();
        {
            let mut desk = lock(&self.0.desk);
            // Checked under the lock, so nothing starts a thread after `stop` took it.
            super::check(&self.0.stop)?;
            queue(&mut desk).push_back(Job {
                inputs,
                cancel: job.clone(),
                reply,
            });
            if (desk.worker.as_ref()).is_none_or(thread::JoinHandle::is_finished) {
                let shared = self.0.clone();
                let worker = thread::Builder::new().name("embedder".into());
                let worker = worker.spawn(move || shared.run());
                desk.worker = Some(worker.map_err(|_| Error::Unavailable)?);
            }
        }
        self.0.wake.notify_all();
        let result = child::wait(cancel, Instant::now() + patience, answer);
        if result.is_err() {
            // Nobody waits for it, so it must not hold up the next one.
            job.cancel();
        }
        result
    }

    /// Ends the server and waits for it. Every later call fails.
    pub(crate) fn stop(&self) {
        let worker = {
            let mut desk = lock(&self.0.desk);
            self.0.stop.cancel();
            desk.worker.take()
        };
        self.0.wake.notify_all();
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}

impl Drop for Embedder {
    /// Quitting the app calls [`Embedder::stop`] itself.
    fn drop(&mut self) {
        self.stop();
    }
}

fn cut(text: &str) -> &str {
    let end = text.char_indices().nth(LONGEST);
    end.map_or(text, |(end, _)| &text[..end])
}

impl Shared {
    fn run(&self) {
        let mut held = Held::default();
        while let Some(job) = self.next(&mut held) {
            if job.cancel.is_cancelled() {
                continue;
            }
            let result = self.serve(&mut held, &job.inputs);
            // Texts that the server refuses say nothing about the next ones.
            if let Err(error) = &result
                && !matches!(error, Error::Cancelled | Error::InvalidInput)
                && self.models.ready()
            {
                lock(&self.desk).failed = true;
            }
            let _ = job.reply.send(result);
        }
        // Whoever still waits learns of the end by the dropped replies.
        let mut desk = lock(&self.desk);
        desk.queries.clear();
        desk.documents.clear();
    }

    /// Waits for the next job and unloads the model meanwhile. `None` once stopped.
    fn next(&self, held: &mut Held) -> Option<Job> {
        let mut desk = lock(&self.desk);
        loop {
            if self.stop.is_cancelled() {
                return None;
            }
            let queued = desk.queries.pop_front();
            desk.indexing = queued.is_none() && !desk.documents.is_empty();
            if let Some(job) = queued.or_else(|| desk.documents.pop_front()) {
                return Some(job);
            }
            if held.session.is_none() {
                desk = (self.wake.wait(desk)).unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            let idle = |desk: &mut Desk| {
                desk.queries.is_empty() && desk.documents.is_empty() && !self.stop.is_cancelled()
            };
            let (waited, timeout) = (self.wake.wait_timeout_while(desk, self.idle, idle))
                .unwrap_or_else(PoisonError::into_inner);
            desk = waited;
            if timeout.timed_out() {
                drop(desk);
                held.session = None;
                held.failed = false;
                desk = lock(&self.desk);
            }
        }
    }

    /// A server that failed is replaced once, by one on the CPU.
    fn serve<'a>(&'a self, held: &mut Held<'a>, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        let first = self.embed(held, inputs);
        if !matches!(first, Err(Error::Backend | Error::Timeout)) {
            return first;
        }
        held.failed = true;
        self.embed(held, inputs)
    }

    fn embed<'a>(&'a self, held: &mut Held<'a>, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        if held.session.is_none() {
            lock(&self.desk).loading = true;
            let loaded = self.load(held);
            lock(&self.desk).loading = false;
            held.session = Some(loaded?);
        }
        let Some(session) = &mut held.session else {
            return Err(Error::Backend);
        };
        let result = session.embed(inputs);
        if !matches!(result, Ok(_) | Err(Error::InvalidInput)) {
            held.session = None;
        }
        result
    }

    fn load<'a>(&'a self, held: &mut Held<'a>) -> Result<Session<'a>> {
        let stop = &self.stop;
        let runtime = self.runtime.as_ref().map_err(|error| *error)?;
        if held.opened.is_none() {
            held.opened = self.models.open(stop).map_err(|_| {
                // A damaged file is on its way again.
                lock(&self.desk).asked = true;
                Error::Unavailable
            })?;
        }
        let model = &held.opened.as_ref().ok_or(Error::Cancelled)?.gguf;
        let start = |device| runtime.load(model, CONTEXT_TOKENS, stop, device);
        if !held.small && !held.failed {
            let _turn = turn(stop)?;
            match runtime.vulkan(stop) {
                Ok(Some(card)) => {
                    let own = (self.own)(&card.name);
                    held.small = own < ROOMY;
                    if suits(own, card.free) {
                        return start(Device::Vulkan);
                    }
                }
                Ok(None) => held.small = true,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                // A driver can crash or hang even during enumeration.
                Err(_) => {}
            }
        }
        start(Device::Cpu)
    }
}
