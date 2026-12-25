//! Fetches captions and top comments of a channel's YouTube items that have no transcript, when the
//! person asks for it. They stay in the Workspace. One thread takes one channel at a time, newest
//! item first, and gives way to every save and recording.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fermata_core::archive::{Archive, ChannelId, ItemId};
use fermata_core::import::Cancel;
use fermata_core::index::Workspace;
use fermata_core::memory::{MemorySourceKind, RemoteCacheStatus, RemoteCaptionCache};
use fermata_core::music::detection::rest;
use fermata_core::queue::Context;
use fermata_core::youtube::catalog::members::SignedIn;
use fermata_core::youtube::download::{DownloadError, FailureReason, Remote};
use fermata_core::youtube::{Backoff, Pacer};
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;

use super::indexer::Tools;
use super::sync::{digest, sync_item};
use crate::account::Account;
use crate::asset::runtime;
use crate::media::{Library, error, lock};
use crate::tools::YtDlp;
use crate::youtube::download::Noted;

/// The least time between two items.
pub(super) const SPACING: Duration = Duration::from_secs(2);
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
    /// Why the run ended early, or why the last item that failed did.
    pub error: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Fetched {
    /// An answer to keep, whether or not there were captions.
    Answer(RemoteCaptionCache),
    /// The person may sign in later, so nothing is kept.
    SignInRequired,
    /// The video is live or still to come.
    NotReady,
    /// No further request may go out for now.
    RateLimited,
    Failed(String),
}

pub(super) trait RemoteFetcher: Send + Sync {
    /// Waits for its turn at YouTube, then asks for one video. `None` once cancelled.
    fn fetch(
        &self,
        library: &Library,
        item: ItemId,
        video: &str,
        cancel: &Cancel,
    ) -> Option<Fetched>;
}

pub(super) struct YtDlpFetcher {
    pub yt_dlp: Arc<YtDlp>,
    pub account: Arc<Account>,
    pub signed_in: Arc<SignedIn>,
    pub pacer: Arc<Pacer>,
    /// The anonymous context's.
    pub backoff: Arc<Mutex<Backoff>>,
}

impl RemoteFetcher for YtDlpFetcher {
    fn fetch(
        &self,
        library: &Library,
        item: ItemId,
        video: &str,
        cancel: &Cancel,
    ) -> Option<Fetched> {
        let limited = || lock(&self.backoff).until(Timestamp::now()).is_some();
        let stopped = || cancel.is_cancelled() || limited();
        if !self.pacer.take_spare(&Timestamp::now, &stopped) {
            return (!cancel.is_cancelled()).then_some(Fetched::RateLimited);
        }
        let Some(tool) = self.yt_dlp.resolve() else {
            return Some(Fetched::Failed(
                DownloadError::MissingTool("yt-dlp").to_string(),
            ));
        };
        let folder = library.temp.join("memory-fetch");
        let scratch = std::fs::create_dir_all(&folder).and_then(|()| tempfile::tempdir_in(&folder));
        let scratch = match scratch {
            Ok(scratch) => scratch,
            Err(failure) => return Some(Fetched::Failed(failure.to_string())),
        };
        let noted = Noted::new(&self.account, &self.signed_in, false);
        let start = Timestamp::now();
        let result =
            (library.downloader).remote_captions(&tool.path, video, scratch.path(), &noted, cancel);
        let found = match result {
            Ok(None) => return None,
            Ok(Some(remote)) => Ok(remote),
            Err(failure) => Err(failure),
        };
        let read = answer(item, video, found, start);
        let mut backoff = lock(match noted.context() {
            Context::Anonymous => &self.backoff,
            Context::SignedIn => self.signed_in.backoff(),
        });
        match &read {
            Fetched::Answer(one) if one.status != RemoteCacheStatus::Unavailable => {
                backoff.succeeded(start);
            }
            Fetched::RateLimited => {
                backoff.throttled(Timestamp::now());
            }
            _ => {}
        }
        Some(read)
    }
}

fn answer(
    item: ItemId,
    video: &str,
    result: Result<Remote, DownloadError>,
    at: Timestamp,
) -> Fetched {
    let remote = match result {
        Ok(remote) => Some(remote),
        Err(failure) => match failure.reason() {
            FailureReason::Unavailable => None,
            // Only signed-in requests are held back, which this one would be.
            _ if matches!(failure, DownloadError::HeldBack(_)) => return Fetched::SignInRequired,
            FailureReason::SignInRequired | FailureReason::Expired => {
                return Fetched::SignInRequired;
            }
            FailureReason::Limited | FailureReason::BotCheck => return Fetched::RateLimited,
            FailureReason::NotReady => return Fetched::NotReady,
            _ => return Fetched::Failed(failure.to_string()),
        },
    };
    let (status, captions, comments) = match remote {
        None => (RemoteCacheStatus::Unavailable, None, Vec::new()),
        Some(remote) => {
            let status = if remote.captions.is_some() {
                RemoteCacheStatus::Ok
            } else {
                RemoteCacheStatus::NoCaptions
            };
            (status, remote.captions, remote.comments)
        }
    };
    let (source_kind, language, cues) = match captions {
        None => (None, None, Vec::new()),
        Some(captions) => {
            let kind = if captions.automatic {
                MemorySourceKind::AutoCaption
            } else {
                MemorySourceKind::PublisherCaption
            };
            (Some(kind), Some(captions.language), captions.cues)
        }
    };
    Fetched::Answer(RemoteCaptionCache {
        item,
        video_id: video.to_owned(),
        fetched_at: at.to_string(),
        status,
        stamp: digest(&(source_kind, &language, &cues, &comments)),
        source_kind,
        language,
        cues,
        comments,
    })
}

/// The channel's shown YouTube items to fetch for, newest first. A local channel has none.
pub(super) fn uncached(
    archive: &Archive,
    workspace: &Workspace,
    channel: ChannelId,
) -> Result<Vec<(ItemId, String)>, String> {
    let catalog = archive.catalog();
    let local = (catalog.channels.get(&channel)).is_none_or(|one| one.record.sources().is_empty());
    if local {
        return Ok(Vec::new());
    }
    workspace
        .unfetched_videos(channel, |item| catalog.transcripts.contains_key(&item))
        .map_err(error)
}

/// What a run fetches with.
pub(super) struct Remotes {
    pub fetcher: Box<dyn RemoteFetcher>,
    /// Whether a save or a recording writes media.
    pub writing: Box<dyn Fn() -> bool + Send + Sync>,
    pub spacing: Duration,
}

/// The runs under way and those that wait.
#[derive(Default)]
pub(super) struct Backfill(Mutex<Desk>);

#[derive(Default)]
struct Desk {
    /// The thread runs.
    working: bool,
    active: Option<(ChannelId, Cancel)>,
    waiting: VecDeque<ChannelId>,
    progress: HashMap<ChannelId, MemoryFetchProgress>,
}

impl Backfill {
    /// Queues the channel unless it is there already.
    pub fn start(self: &Arc<Self>, tools: &Tools, channel: ChannelId) {
        let mut desk = lock(&self.0);
        let runs =
            |(active, cancel): &(ChannelId, Cancel)| *active == channel && !cancel.is_cancelled();
        if desk.waiting.contains(&channel) || desk.active.as_ref().is_some_and(runs) {
            return;
        }
        desk.waiting.push_back(channel);
        desk.progress.insert(
            channel,
            MemoryFetchProgress {
                running: true,
                ..MemoryFetchProgress::default()
            },
        );
        if desk.working {
            return;
        }
        let stop = Cancel::default();
        let (backfill, shared, quits) = (self.clone(), tools.clone(), stop.clone());
        desk.working = (tools.library.jobs).spawn(stop, move || {
            runtime::lower_priority();
            backfill.run(&shared, &quits);
        });
        if !desk.working {
            // The app quits.
            desk.waiting.clear();
            desk.progress.remove(&channel);
        }
    }

    /// Ends the channel's run. What was fetched stays.
    pub fn cancel(&self, channel: ChannelId) {
        let mut desk = lock(&self.0);
        desk.waiting.retain(|waiting| *waiting != channel);
        match &desk.active {
            // It reports its own end.
            Some((active, cancel)) if *active == channel => cancel.cancel(),
            _ => {
                if let Some(progress) = desk.progress.get_mut(&channel) {
                    progress.running = false;
                }
            }
        }
    }

    pub fn stop(&self) {
        let mut desk = lock(&self.0);
        for channel in std::mem::take(&mut desk.waiting) {
            desk.progress.remove(&channel);
        }
        if let Some((_, cancel)) = &desk.active {
            cancel.cancel();
        }
    }

    pub fn progress(&self, channel: ChannelId) -> MemoryFetchProgress {
        let desk = lock(&self.0);
        desk.progress.get(&channel).cloned().unwrap_or_default()
    }

    /// Works until nothing waits or the app quits.
    fn run(&self, tools: &Tools, stop: &Cancel) {
        loop {
            let (channel, cancel) = {
                let mut desk = lock(&self.0);
                let next = desk.waiting.pop_front();
                let Some(channel) = next.filter(|_| !stop.is_cancelled()) else {
                    desk.working = false;
                    return;
                };
                let active = (channel, stop.child());
                desk.active = Some(active.clone());
                active
            };
            let result = self.fetch(tools, channel, &cancel);
            let mut desk = lock(&self.0);
            desk.active = None;
            let waits = desk.waiting.contains(&channel);
            let progress = desk.progress.entry(channel).or_default();
            progress.running = waits;
            progress.paused = false;
            if let Err(failure) = result {
                progress.error = Some(failure);
            }
        }
    }

    fn update(&self, channel: ChannelId, change: impl FnOnce(&mut MemoryFetchProgress)) {
        change(lock(&self.0).progress.entry(channel).or_default());
    }

    fn fetch(&self, tools: &Tools, channel: ChannelId, cancel: &Cancel) -> Result<(), String> {
        let (library, remotes) = (&tools.library, &tools.remotes);
        let videos = {
            let archive = lock(&library.archive);
            uncached(&archive, &lock(&library.workspace), channel)?
        };
        self.update(channel, |progress| {
            progress.total = u32::try_from(videos.len()).unwrap_or(u32::MAX);
        });
        let mut failures = 0;
        for (place, (item, video)) in videos.into_iter().enumerate() {
            if place > 0 {
                rest(remotes.spacing, cancel);
            }
            while (remotes.writing)() && !cancel.is_cancelled() {
                self.update(channel, |progress| progress.paused = true);
                rest(LOOK, cancel);
            }
            self.update(channel, |progress| progress.paused = false);
            if cancel.is_cancelled() {
                return Ok(());
            }
            // One that got its transcript meanwhile needs nothing.
            let transcribed = (lock(&library.archive).catalog().transcripts).contains_key(&item);
            let mut fetched = false;
            if !transcribed {
                match remotes.fetcher.fetch(library, item, &video, cancel) {
                    None => return Ok(()),
                    Some(Fetched::Answer(answer)) => {
                        failures = 0;
                        fetched = answer.status == RemoteCacheStatus::Ok;
                        lock(&library.workspace)
                            .put_remote_caption_cache(&answer)
                            .map_err(error)?;
                        if fetched {
                            sync_item(library, channel, item, &*tools.korean)?;
                        }
                    }
                    Some(Fetched::SignInRequired | Fetched::NotReady) => failures = 0,
                    Some(Fetched::RateLimited) => return Err(LIMITED.into()),
                    Some(Fetched::Failed(failure)) => {
                        failures += 1;
                        if failures == FAILURES {
                            return Err(failure);
                        }
                        self.update(channel, |progress| progress.error = Some(failure));
                    }
                }
            }
            self.update(channel, |progress| {
                progress.done += 1;
                progress.fetched += u32::from(fetched);
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use fermata_core::archive::Item;
    use fermata_core::youtube::download::{Failure, RemoteCaptions};

    use super::*;

    #[test]
    fn only_answers_about_the_video_itself_are_kept() {
        let item = Item::new("Video", None).id();
        let read = |result| answer(item, "video", result, Timestamp::UNIX_EPOCH);
        let failed = |failure| {
            read(Err(DownloadError::YtDlp {
                failure,
                message: "why".into(),
            }))
        };
        let status = |fetched| match fetched {
            Fetched::Answer(answer) => (answer.status, answer.source_kind),
            other => panic!("{other:?}"),
        };
        let remote = |captions| Remote {
            captions,
            comments: Vec::new(),
        };
        let captions = RemoteCaptions {
            automatic: true,
            language: "ja".into(),
            cues: Vec::new(),
        };
        assert_eq!(
            status(read(Ok(remote(Some(captions))))),
            (RemoteCacheStatus::Ok, Some(MemorySourceKind::AutoCaption))
        );
        assert_eq!(
            status(read(Ok(remote(None)))),
            (RemoteCacheStatus::NoCaptions, None)
        );
        assert_eq!(
            status(failed(Failure::Unavailable)),
            (RemoteCacheStatus::Unavailable, None)
        );
        assert_eq!(failed(Failure::SignInRequired), Fetched::SignInRequired);
        assert_eq!(failed(Failure::Expired), Fetched::SignInRequired);
        let held = DownloadError::HeldBack(Timestamp::UNIX_EPOCH);
        assert_eq!(read(Err(held)), Fetched::SignInRequired);
        assert_eq!(failed(Failure::RateLimited), Fetched::RateLimited);
        assert_eq!(failed(Failure::BotCheck), Fetched::RateLimited);
        assert_eq!(failed(Failure::Live), Fetched::NotReady);
        assert!(matches!(failed(Failure::Transient), Fetched::Failed(_)));
    }
}
