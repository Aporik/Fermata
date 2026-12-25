//! One thread that brings channels up to date in the background, one channel at a time, and gives
//! their talk vectors when the person asked for that and the model is here. Such a run ends with the
//! talk after songs. Another thread fetches captions, which `backfill` holds.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fermata_core::archive::{ChannelId, ItemId};
use fermata_core::import::Cancel;
use fermata_core::language::Error;
use fermata_core::memory::MemoryStamp;
use fermata_core::memory::vectors::{ItemVectors, RowVector, VectorStore};
use serde::Serialize;
use specta::Type;

use super::backfill::{Backfill, MemoryFetchProgress};
use super::queue::{ChannelQueue, Progress, Run};
use super::song_talk;
use super::sync::{Depth, sync};
use super::tools::Tools;
use crate::language::embedder::Embedder;
use crate::media::{Library, error, lock};

/// How long an overview waits for new items before the background takes over.
const PATIENCE: Duration = Duration::from_millis(1_500);
/// An overview that is asked for again this soon finds nothing new, as while a page follows a
/// run or a download.
const FRESH: Duration = Duration::from_secs(5);
/// Vectors kept until a save at the most. A save writes the channel's files whole.
const MOST_UNSAVED: usize = 80_000;

/// What a run is at, in this order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MemoryIndexStage {
    /// Reads what the items hold.
    #[default]
    Syncing,
    /// Gives items vectors, which `total` and `done` count.
    Embedding,
    /// Reads the talk after songs.
    SongTalk,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryIndexProgress {
    pub running: bool,
    pub stage: MemoryIndexStage,
    /// Items that this run gives vectors, 0 until it knows.
    pub total: u32,
    pub done: u32,
    /// Items of the channel that have vectors.
    pub embedded: u32,
    /// Why the last run ended early.
    pub error: Option<String>,
}

impl Progress for MemoryIndexProgress {
    fn queued() -> Self {
        Self {
            running: true,
            ..Self::default()
        }
    }

    fn end(&mut self, error: Option<String>) {
        self.running = false;
        self.error = error;
    }
}

/// How much a run does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Effort {
    /// Brings changed items up to date.
    #[default]
    Refresh,
    /// The person asked for it: reads all Korean again, and lets the models that are here work.
    Full,
}

/// The runs under way and those that wait.
#[derive(Default)]
pub(crate) struct MemoryIndexer {
    queue: Arc<ChannelQueue<Effort, MemoryIndexProgress>>,
    /// When each channel was last found up to date.
    synced: Mutex<HashMap<ChannelId, Instant>>,
    backfill: Arc<Backfill>,
}

impl MemoryIndexer {
    /// Queues a run unless one that does as much is there already.
    pub(super) fn start(self: &Arc<Self>, tools: &Tools, channel: ChannelId, effort: Effort) {
        let (indexer, shared) = (self.clone(), tools.clone());
        (self.queue).start(&tools.library, channel, effort, move |run| {
            indexer.index(&shared, run)
        });
    }

    /// Ends the channel's runs. What got vectors keeps them.
    pub(super) fn cancel(&self, channel: ChannelId) {
        self.queue.cancel(channel);
    }

    /// Ends every run, as quitting does. What they finished stays.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub(crate) fn stop(&self) {
        self.backfill.stop();
        self.queue.stop();
    }

    /// Fetches captions for the channel's items without a transcript.
    pub(super) fn fetch(&self, tools: &Tools, channel: ChannelId) {
        self.backfill.start(tools, channel);
    }

    pub(super) fn cancel_fetch(&self, channel: ChannelId) {
        self.backfill.cancel(channel);
    }

    pub(super) fn fetching(&self, channel: ChannelId) -> MemoryFetchProgress {
        self.backfill.progress(channel)
    }

    pub(super) fn progress(&self, channel: ChannelId) -> MemoryIndexProgress {
        self.queue.progress(channel)
    }

    /// Brings the channel up to date before its overview is read. What takes longer goes on in the
    /// background.
    pub(super) fn refresh(
        self: &Arc<Self>,
        tools: &Tools,
        channel: ChannelId,
    ) -> Result<(), String> {
        let fresh = (lock(&self.synced).get(&channel)).is_some_and(|at| at.elapsed() < FRESH);
        if fresh || self.progress(channel).running {
            return Ok(());
        }
        // Another channel's run holds this until it is through.
        let free = tools.library.remembering.try_lock().is_ok();
        let until = Instant::now() + PATIENCE;
        if free && self.sync(tools, channel, Depth::Changed, || Instant::now() < until)? {
            return Ok(());
        }
        self.start(tools, channel, Effort::Refresh);
        Ok(())
    }

    fn sync(
        &self,
        tools: &Tools,
        channel: ChannelId,
        depth: Depth,
        goes_on: impl Fn() -> bool,
    ) -> Result<bool, String> {
        let library = &tools.library;
        let done = sync(library, channel, &*tools.korean, depth, goes_on)?;
        if done {
            if !VectorStore::new(&library.memory_dir).exists(channel) {
                lock(&library.workspace)
                    .forget_memory_vectors(channel)
                    .map_err(error)?;
            }
            lock(&self.synced).insert(channel, Instant::now());
        }
        Ok(done)
    }

    fn index(&self, tools: &Tools, run: &Run<Effort>) -> Result<(), String> {
        let depth = match run.work {
            Effort::Refresh => Depth::Changed,
            Effort::Full => Depth::Korean,
        };
        let synced = self.sync(tools, run.channel, depth, || !run.cancel.is_cancelled())?;
        if !synced || run.work == Effort::Refresh {
            return Ok(());
        }
        let embedded = if tools.embedder.is_ready() {
            self.enter(run, MemoryIndexStage::Embedding);
            self.embed(tools, run)
        } else {
            Ok(())
        };
        self.enter(run, MemoryIndexStage::SongTalk);
        let talked = song_talk::run(&tools.library, &*tools.talker, run.channel, &run.cancel);
        // Neither model needs the other.
        embedded.and(talked)
    }

    fn enter(&self, run: &Run<Effort>, stage: MemoryIndexStage) {
        self.queue.update(run, |progress| progress.stage = stage);
    }

    /// Gives vectors to every item without those of the current model.
    fn embed(&self, tools: &Tools, run: &Run<Effort>) -> Result<(), String> {
        let (library, channel) = (&tools.library, run.channel);
        let model = tools.embedder.model();
        let mut unsaved = Unsaved {
            library,
            channel,
            model,
            store: VectorStore::new(&library.memory_dir),
            items: Vec::new(),
            vectors: 0,
            saved: 0,
        };
        let held = unsaved.store.open(channel).map_err(error)?;
        let usable = held.is_some_and(|held| held.model() == model);
        let items = {
            let mut workspace = lock(&library.workspace);
            if !usable {
                workspace.forget_memory_vectors(channel).map_err(error)?;
            }
            workspace.memory_embedding_state(channel).map_err(error)?
        };
        let (done, pending): (Vec<_>, Vec<_>) =
            (items.into_iter()).partition(|state| state.embedded_model.as_deref() == Some(model));
        unsaved.saved = (done.iter())
            .map(|state| (state.line_count + state.chunk_count) as usize)
            .sum();
        self.queue.update(run, |progress| {
            progress.total = u32::try_from(pending.len()).unwrap_or(u32::MAX);
        });
        let mut result = Ok(());
        for state in pending {
            match unsaved.add(&tools.embedder, state.item, &run.cancel) {
                Ok(()) => {}
                Err(Failure::Embedder(Error::Cancelled)) => break,
                Err(Failure::Embedder(failure)) => {
                    result = Err(format!("the embedding model failed: {failure:?}"));
                    break;
                }
                Err(Failure::Other(failure)) => {
                    result = Err(failure);
                    break;
                }
            }
            self.queue.update(run, |progress| progress.done += 1);
        }
        // What finished is kept whatever ended the run.
        result.and(unsaved.save())
    }
}

enum Failure {
    Embedder(Error),
    Other(String),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Embedder(error)
    }
}

/// The vectors made since the last save.
struct Unsaved<'a> {
    library: &'a Library,
    channel: ChannelId,
    model: &'static str,
    store: VectorStore,
    /// Each with the stamp of the texts it was made of.
    items: Vec<(MemoryStamp, ItemVectors)>,
    vectors: usize,
    /// About how many vectors the files hold.
    saved: usize,
}

impl Unsaved<'_> {
    fn add(&mut self, embedder: &Embedder, item: ItemId, cancel: &Cancel) -> Result<(), Failure> {
        let texts = (lock(&self.library.workspace).memory_texts(item))
            .map_err(|e| Failure::Other(error(e)))?;
        let Some(texts) = texts else {
            return Ok(());
        };
        let embed = |rows: &[(u32, String)]| -> Result<Vec<RowVector>, Error> {
            let texts: Vec<&str> = rows.iter().map(|(_, text)| text.as_str()).collect();
            let vectors = embedder.embed_documents(&texts, cancel)?;
            Ok((rows.iter().zip(vectors))
                .map(|((row, _), vector)| RowVector::new(*row, &vector))
                .collect())
        };
        let vectors = ItemVectors {
            item,
            chunks: embed(&texts.chunks)?,
            lines: embed(&texts.lines)?,
        };
        self.vectors += vectors.chunks.len() + vectors.lines.len();
        self.items.push((texts.stamp, vectors));
        // Saves grow with the files, so all of them together stay a small multiple of the last.
        if self.vectors * 8 >= self.saved || self.vectors >= MOST_UNSAVED {
            self.save().map_err(Failure::Other)?;
        }
        Ok(())
    }

    fn save(&mut self) -> Result<(), String> {
        if self.items.is_empty() {
            return Ok(());
        }
        let (stamps, items): (Vec<_>, Vec<_>) = std::mem::take(&mut self.items).into_iter().unzip();
        let keep: BTreeSet<ItemId> = (lock(&self.library.workspace).memory_stamps(self.channel))
            .map_err(error)?
            .into_keys()
            .collect();
        (self.store)
            .save(self.channel, self.model, &items, &keep)
            .map_err(error)?;
        self.saved += std::mem::take(&mut self.vectors);
        let mut workspace = lock(&self.library.workspace);
        for (stamp, vectors) in stamps.iter().zip(&items) {
            workspace
                .mark_memory_embedded(vectors.item, stamp, self.model)
                .map_err(error)?;
        }
        Ok(())
    }
}
