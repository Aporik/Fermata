//! Stops a post-live replay's save once a read of the watch page queues the VOD's save in its
//! place, as [`super::observe`] does when the page shows the processed VOD. The saver then
//! discards what it received, and the promotion saves the VOD as if the replay never came.

use std::sync::Mutex;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::progress::Stage;
use super::run::{SaveError, Saver};
use crate::archive::ItemId;
use crate::import::Cancel;
use crate::index::Workspace;
use crate::youtube::download::FailureReason;

/// How often a replay's save looks for a read of the watch page that queued the VOD.
const POLL: Duration = if cfg!(test) {
    Duration::from_millis(10)
} else {
    Duration::from_secs(1)
};

/// Saves `item`'s post-live replay, and stops the save once the stored progress queues the VOD.
pub(super) fn save_replay(
    workspace: &Mutex<Workspace>,
    saver: &dyn Saver,
    item: ItemId,
    cancel: &Cancel,
) -> Result<bool, SaveError> {
    let stop = cancel.child();
    let (saving, ended) = mpsc::channel::<()>();
    thread::scope(|scope| {
        let stopper = &stop;
        scope.spawn(move || {
            while !vod_queued(workspace, item) {
                if ended.recv_timeout(POLL) != Err(RecvTimeoutError::Timeout) {
                    return;
                }
            }
            stopper.cancel();
        });
        let saved = saver.save(item, Stage::PostLive, &stop);
        drop(saving);
        saved
    })
}

/// Whether a replay's save that ended with `saved` gave way to the VOD's save that the stored
/// progress queues. A saved replay stays, a cancelled job stops, and a rate limit or bot check
/// backs off before the VOD's save.
pub(super) fn gave_way(
    workspace: &Mutex<Workspace>,
    item: ItemId,
    saved: &Result<bool, SaveError>,
    cancel: &Cancel,
) -> bool {
    let ended = match saved {
        Ok(saved) => !saved,
        Err(error) => !matches!(
            error.reason,
            FailureReason::Limited | FailureReason::BotCheck
        ),
    };
    ended && !cancel.is_cancelled() && vod_queued(workspace, item)
}

/// A Workspace that cannot be read now is read again at the next poll.
fn vod_queued(workspace: &Mutex<Workspace>, item: ItemId) -> bool {
    let progress = workspace
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .promotion(item);
    progress
        .ok()
        .flatten()
        .is_some_and(|progress| progress.save == Some(Stage::Vod))
}
