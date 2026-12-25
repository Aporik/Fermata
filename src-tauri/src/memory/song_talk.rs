//! Has the summary model read the talk after songs, where that model is good and fast enough for
//! it. Only a run that the person asked for does this, after everything else in it.

use std::sync::Arc;
use std::time::Duration;

use fermata_core::archive::{ChannelId, ItemId};
use fermata_core::import::Cancel;
use fermata_core::language::{Error, Model};
use fermata_core::memory::song_talk::{SongTalkWindow, classify, extract_windows};
use fermata_core::memory::{MemoryMoment, MemoryStamp};
use fermata_core::music::detection::rest;

use super::songs;
use crate::language::choice::{Halt, ModelChoice, SummaryTier};
use crate::language::translator::Translator;
use crate::media::{Library, error, lock};
use crate::youtube::download::Downloads;

/// Holds the longest window with its instructions and the answer.
const CONTEXT_TOKENS: u32 = 2048;
/// How often a run that gave way looks whether it may go on.
const LOOK: Duration = Duration::from_millis(500);

/// What a run does with the loaded model. It adds the time it gave way.
pub(super) type Job<'a> = dyn FnMut(&mut dyn Model, &mut Duration) -> Result<(), Error> + 'a;

pub(super) trait Talker: Send + Sync {
    /// What would read now, or `None` where nothing suits.
    fn tier(&self) -> Option<SummaryTier>;
    /// Something that the person waits for needs the PC.
    fn busy(&self) -> bool;
    /// Loads the model of `tier` once for all of `job`.
    fn run(&self, tier: &SummaryTier, cancel: &Cancel, job: &mut Job<'_>) -> Result<(), Halt>;
}

pub(super) struct SummaryTalker {
    pub summary: Arc<ModelChoice>,
    pub downloads: Arc<Downloads>,
    pub translator: Arc<Translator>,
}

impl Talker for SummaryTalker {
    fn tier(&self) -> Option<SummaryTier> {
        self.summary.song_talk()
    }

    fn busy(&self) -> bool {
        self.downloads.writing() || self.translator.on_screen()
    }

    fn run(&self, tier: &SummaryTier, cancel: &Cancel, job: &mut Job<'_>) -> Result<(), Halt> {
        self.summary.run(tier, CONTEXT_TOKENS, cancel, job)
    }
}

/// Names the model in what it read.
fn key(tier: &SummaryTier) -> String {
    match tier {
        SummaryTier::Api { model } => format!("api:{model}"),
        SummaryTier::Local { id, .. } => (*id).into(),
    }
}

/// An item with talk to read, as it was when the run began.
struct Pending {
    item: ItemId,
    stamp: MemoryStamp,
    windows: Vec<SongTalkWindow>,
}

/// Reads every item of the channel that the current model has not. Each is saved once it is read,
/// so what ends the run costs one item at most.
pub(super) fn run(
    library: &Library,
    talker: &dyn Talker,
    channel: ChannelId,
    cancel: &Cancel,
) -> Result<(), String> {
    if cancel.is_cancelled() {
        return Ok(());
    }
    let Some(tier) = talker.tier() else {
        return Ok(());
    };
    let key = key(&tier);
    let pending = pending(library, &key, channel, cancel)?;
    if pending.is_empty() || cancel.is_cancelled() {
        return Ok(());
    }
    let mut unsaved = None;
    let ran = talker.run(&tier, cancel, &mut |model, paused| {
        for one in &pending {
            let moments = read(model, &one.windows, talker, cancel, paused)?;
            let saved = lock(&library.workspace)
                .save_memory_song_talks(one.item, &one.stamp, &key, &moments);
            // An item that changed meanwhile stays unread for the next run.
            if let Err(failure) = saved {
                unsaved = Some(error(failure));
                break;
            }
        }
        Ok(())
    });
    match ran {
        // The next run reads with the model that is chosen by then, or once a game or the like
        // leaves enough video memory.
        Ok(()) | Err(Halt::Cancelled | Halt::Switched | Halt::LowVram) => {}
        Err(Halt::Api(problem)) => return Err(format!("the summary model failed: {problem:?}")),
        Err(Halt::Failed(failure)) => return Err(failure),
    }
    unsaved.map_or(Ok(()), Err)
}

/// The items that `key` has yet to read. Those without a window are done without a model.
fn pending(
    library: &Library,
    key: &str,
    channel: ChannelId,
    cancel: &Cancel,
) -> Result<Vec<Pending>, String> {
    let states = lock(&library.workspace)
        .memory_song_talk_state(channel)
        .map_err(error)?;
    let mut pending = Vec::new();
    for state in states {
        if cancel.is_cancelled() {
            break;
        }
        if state.song_talk_model.as_deref() == Some(key) {
            continue;
        }
        let item = state.item;
        let mut workspace = lock(&library.workspace);
        let inputs = workspace.memory_song_talk_inputs(item).map_err(error)?;
        let Some((stamp, lines, read_aloud)) = inputs else {
            continue;
        };
        let titles = (songs::of(&workspace, item)?.into_iter())
            .map(|song| (song.key, (song.title, song.artist)))
            .collect();
        let windows = extract_windows(&lines, &read_aloud, &titles);
        if windows.is_empty() {
            workspace
                .save_memory_song_talks(item, &stamp, key, &[])
                .map_err(error)?;
        } else {
            pending.push(Pending {
                item,
                stamp,
                windows,
            });
        }
    }
    Ok(pending)
}

fn read(
    model: &mut dyn Model,
    windows: &[SongTalkWindow],
    talker: &dyn Talker,
    cancel: &Cancel,
    paused: &mut Duration,
) -> Result<Vec<MemoryMoment>, Error> {
    let mut moments = Vec::new();
    for window in windows {
        while talker.busy() && !cancel.is_cancelled() {
            *paused += rest(LOOK, cancel);
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        match classify(model, window) {
            Ok(found) => moments.extend(found),
            // Asked again, it would answer the same. A window can also be too long for the model.
            Err(Error::Rejected | Error::OutputLimit | Error::InvalidInput | Error::Protocol) => {}
            Err(failure) => return Err(failure),
        }
    }
    Ok(moments)
}
