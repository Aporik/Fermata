//! Asks YouTube for one video's captions and top comments.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fermata_core::archive::ItemId;
use fermata_core::import::Cancel;
use fermata_core::memory::{MemorySourceKind, RemoteCacheStatus, RemoteCaptionCache};
use fermata_core::queue::Context;
use fermata_core::youtube::catalog::members::SignedIn;
use fermata_core::youtube::download::{DownloadError, FailureReason, RemoteAnswer};
use fermata_core::youtube::{Backoff, Pacer};
use jiff::Timestamp;

use super::sync::digest;
use crate::account::Account;
use crate::media::{Library, lock};
use crate::tools::YtDlp;
use crate::youtube::download::Noted;

/// The least time between two items.
pub(super) const SPACING: Duration = Duration::from_secs(2);

/// What a run fetches with.
pub(super) struct Remotes {
    pub fetcher: Box<dyn RemoteFetcher>,
    /// Whether a save or a recording writes media.
    pub writing: Box<dyn Fn() -> bool + Send + Sync>,
    pub signed_in: Box<dyn Fn() -> bool + Send + Sync>,
    pub spacing: Duration,
}

#[derive(Debug, PartialEq)]
pub(super) enum Fetched {
    /// An answer to keep, whether or not there were captions.
    Answer(RemoteCaptionCache),
    /// The person may sign in later, so nothing is kept.
    SignInRequired,
    /// The video is live or still to come.
    NotReady,
    /// YouTube limits this context, so no further request may go out for now.
    RateLimited,
    /// YouTube gives out no captions for now, which says nothing about other requests.
    Refused,
    Failed(String),
}

pub(super) trait RemoteFetcher: Send + Sync {
    /// Waits for its turn at YouTube, then asks for one video. `asked` takes the turn at once, for
    /// the first video that a person waits for. `None` once cancelled.
    fn fetch(
        &self,
        library: &Library,
        item: ItemId,
        video: &str,
        asked: bool,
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
        asked: bool,
        cancel: &Cancel,
    ) -> Option<Fetched> {
        let limited = || lock(&self.backoff).until(Timestamp::now()).is_some();
        let stopped = || cancel.is_cancelled() || limited();
        let taken = if asked {
            self.pacer.take_asked(&Timestamp::now, &stopped)
        } else {
            self.pacer.take_spare(&Timestamp::now, &stopped)
        };
        if !taken {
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
        let read = answer(item, found);
        let backoff = match noted.context() {
            Context::Anonymous => &self.backoff,
            Context::SignedIn => self.signed_in.backoff(),
        };
        note(&mut lock(backoff), &read, start);
        Some(read)
    }
}

/// Tells the backoff that every request of the context shares how one that began at `start` went.
fn note(backoff: &mut Backoff, read: &Fetched, start: Timestamp) {
    match read {
        Fetched::Answer(one) if one.status != RemoteCacheStatus::Unavailable => {
            backoff.succeeded(start);
        }
        Fetched::RateLimited => {
            backoff.throttled(Timestamp::now());
        }
        _ => {}
    }
}

fn answer(item: ItemId, result: Result<RemoteAnswer, DownloadError>) -> Fetched {
    let remote = match result {
        Ok(RemoteAnswer::Found(remote)) => Some(remote),
        Ok(RemoteAnswer::Refused) => return Fetched::Refused,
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
        status,
        stamp: digest(&(source_kind, &language, &cues, &comments)),
        source_kind,
        cues,
        comments,
    })
}

#[cfg(test)]
mod tests {
    use fermata_core::archive::Item;
    use fermata_core::youtube::download::{Failure, Remote, RemoteCaptions};

    use super::*;

    #[test]
    fn only_answers_about_the_video_itself_are_kept() {
        let item = Item::new("Video", None).id();
        let read = |result| answer(item, result);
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
        let remote = |captions| {
            RemoteAnswer::Found(Remote {
                captions,
                comments: Vec::new(),
            })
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
        assert_eq!(read(Ok(RemoteAnswer::Refused)), Fetched::Refused);
    }

    #[test]
    fn captions_that_youtube_refuses_hold_back_no_other_request() {
        let item = Item::new("Video", None).id();
        let limits = |result| {
            let mut backoff = Backoff::default();
            note(&mut backoff, &answer(item, result), Timestamp::now());
            backoff.until(Timestamp::now()).is_some()
        };
        assert!(!limits(Ok(RemoteAnswer::Refused)));
        for (failure, expected) in [
            (Failure::RateLimited, true),
            (Failure::BotCheck, true),
            (Failure::Transient, false),
        ] {
            let message = "HTTP Error 403: Forbidden".into();
            let failed = Err(DownloadError::YtDlp { failure, message });
            assert_eq!(limits(failed), expected, "{failure:?}");
        }
    }
}
