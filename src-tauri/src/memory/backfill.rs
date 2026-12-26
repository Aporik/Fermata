//! Fetches captions and top comments of a channel's YouTube items that have no transcript, when the
//! person asks for it. They stay in the Workspace. One thread takes one channel at a time, newest
//! item first, and gives way to every save and recording.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fermata_core::archive::{Archive, ChannelId, ItemId};
use fermata_core::index::Workspace;
use fermata_core::memory::RemoteCacheStatus;
use fermata_core::music::detection::rest;
use serde::Serialize;
use specta::Type;

use super::fetcher::Fetched;
use super::queue::{ChannelQueue, Progress, Run};
use super::sync::sync_item;
use super::tools::Tools;
use crate::media::{error, lock};

/// How often a run that gave way looks whether it may go on.
const LOOK: Duration = Duration::from_millis(500);
/// This many failures in a row are no fault of single videos.
const FAILURES: u32 = 3;
/// `src/ui/error-text.ts` knows these words.
const LIMITED: &str = "YouTube is limiting requests";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryFetchProgress {
    pub running: bool,
    /// It waits for a save or a recording.
    pub paused: bool,
    pub total: u32,
    /// Items that were tried.
    pub done: u32,
    /// Items that got captions.
    pub fetched: u32,
    /// Items that only an account with access can read.
    pub skipped_sign_in: u32,
    /// Why the run ended early, or why the last item that failed did.
    pub error: Option<String>,
}

impl Progress for MemoryFetchProgress {
    fn queued() -> Self {
        Self {
            running: true,
            ..Self::default()
        }
    }

    fn end(&mut self, error: Option<String>) {
        self.running = false;
        self.paused = false;
        self.error = error.or(self.error.take());
    }
}

/// The channel's shown YouTube items to fetch for, newest first. A local channel has none. Without
/// an account, those known to be for members are left out.
pub(super) fn uncached(
    archive: &Archive,
    workspace: &Workspace,
    channel: ChannelId,
    signed_in: bool,
) -> Result<Vec<(ItemId, String)>, String> {
    let catalog = archive.catalog();
    let local = (catalog.channels.get(&channel)).is_none_or(|one| one.record.sources().is_empty());
    if local {
        return Ok(Vec::new());
    }
    workspace
        .unfetched_videos(channel, signed_in, |item| {
            catalog.transcripts.contains_key(&item)
        })
        .map_err(error)
}

#[derive(Default)]
pub(super) struct Backfill {
    queue: Arc<ChannelQueue<(), MemoryFetchProgress>>,
    /// When each item last failed since the app started. A run asks for these after the others, the
    /// longest ago first, so that none of them keeps older items out.
    failed: Mutex<HashMap<ItemId, Instant>>,
}

impl Backfill {
    /// Queues the channel unless it is there already.
    pub fn start(self: &Arc<Self>, tools: &Tools, channel: ChannelId) {
        let (backfill, shared) = (self.clone(), tools.clone());
        (self.queue).start(&tools.library, channel, (), move |run| {
            backfill.fetch(&shared, run)
        });
    }

    /// Ends the channel's run. What was fetched stays.
    pub fn cancel(&self, channel: ChannelId) {
        self.queue.cancel(channel);
    }

    pub fn stop(&self) {
        self.queue.stop();
    }

    pub fn progress(&self, channel: ChannelId) -> MemoryFetchProgress {
        self.queue.progress(channel)
    }

    fn fetch(&self, tools: &Tools, run: &Run<()>) -> Result<(), String> {
        let (library, remotes, cancel) = (&tools.library, &tools.remotes, &run.cancel);
        let update =
            |change: &dyn Fn(&mut MemoryFetchProgress)| self.queue.update(run, |now| change(now));
        let mut videos = {
            let archive = lock(&library.archive);
            let signed_in = (remotes.signed_in)();
            uncached(&archive, &lock(&library.workspace), run.channel, signed_in)?
        };
        {
            let failed = lock(&self.failed);
            videos.sort_by_key(|(item, _)| failed.get(item).copied());
        }
        update(&|progress| progress.total = u32::try_from(videos.len()).unwrap_or(u32::MAX));
        let mut failures = 0;
        // The person who started the run waits for its first request.
        let mut asked = true;
        for (place, (item, video)) in videos.iter().enumerate() {
            let item = *item;
            if place > 0 {
                rest(remotes.spacing, cancel);
            }
            while (remotes.writing)() && !cancel.is_cancelled() {
                update(&|progress| progress.paused = true);
                rest(LOOK, cancel);
            }
            update(&|progress| progress.paused = false);
            if cancel.is_cancelled() {
                return Ok(());
            }
            // One that got its transcript meanwhile needs nothing.
            let transcribed = (lock(&library.archive).catalog().transcripts).contains_key(&item);
            let (mut fetched, mut skipped) = (false, false);
            if !transcribed {
                match remotes.fetcher.fetch(
                    library,
                    item,
                    video,
                    std::mem::take(&mut asked),
                    cancel,
                ) {
                    None => return Ok(()),
                    Some(Fetched::Answer(answer)) => {
                        failures = 0;
                        lock(&self.failed).remove(&item);
                        fetched = answer.status == RemoteCacheStatus::Ok;
                        lock(&library.workspace)
                            .put_remote_caption_cache(&answer)
                            .map_err(error)?;
                        // The next sync tries one that cannot be built again.
                        if fetched && let Err(error) = sync_item(library, item, &*tools.korean) {
                            eprintln!("memory: {error}");
                        }
                    }
                    Some(Fetched::SignInRequired) => {
                        failures = 0;
                        skipped = true;
                    }
                    Some(Fetched::NotReady) => failures = 0,
                    Some(Fetched::RateLimited | Fetched::Refused) => return Err(LIMITED.into()),
                    Some(Fetched::Failed(failure)) => {
                        lock(&self.failed).insert(item, Instant::now());
                        failures += 1;
                        if failures == FAILURES {
                            return Err(failure);
                        }
                        update(&|progress| progress.error = Some(failure.clone()));
                    }
                }
            }
            update(&|progress| {
                progress.done += 1;
                progress.fetched += u32::from(fetched);
                progress.skipped_sign_in += u32::from(skipped);
            });
        }
        Ok(())
    }
}
