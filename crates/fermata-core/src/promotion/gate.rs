//! When analysis may start on a live item, and the gate that keeps the analysis lane and a
//! promotion's change of representative off the same item at once.
//!
//! A provisional item is ready once its post-live replay is the representative and its
//! promotion has nothing left that could replace it soon. A later VOD may still replace the
//! replay. Transcripts and summaries then stay, as their rows play through the item's maps and
//! excerpts, and song detection runs again on the new representative.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::progress::Progress;
use super::versions::uncompared;
use crate::archive::{Item, ItemId, Live, Origin};
use crate::import::Cancel;

/// How often a promotion waiting for the lane looks at its cancel.
const POLL: Duration = Duration::from_millis(200);

/// Whether automatic analysis may start on `record`, whose promotion is `progress`. An item that
/// was never live or has settled is ready. A provisional one is ready once its post-live replay
/// is the representative and its promotion saves nothing, has no plan to apply and no saved
/// version left to compare. Without a promotion, as in a fresh Workspace, it waits to settle.
pub fn ready(record: &Item, progress: Option<&Progress>) -> bool {
    if record.live != Some(Live::Provisional) {
        return true;
    }
    let Some(progress) = progress else {
        return false;
    };
    let replay = record.representative().map(|version| version.origin) == Some(Origin::PostLive);
    replay && !busy(progress) && uncompared(record, progress).is_none()
}

/// Whether `progress` saves a later version or applies a plan, so the analysis lane starts
/// nothing on its item, a manual run included.
pub fn busy(progress: &Progress) -> bool {
    progress.pending.is_some() || progress.save.is_some()
}

/// Keeps one item from being analyzed while its promotion changes the representative. The lane
/// takes [`Gate::analyze`] around each run and [`super::Promoter`] takes [`Gate::apply`] around
/// a plan that may replace or discard a version, so one of them holds an item at a time. Neither
/// holds an Archive or Workspace lock while it waits, and only the lane's check runs under the
/// gate's own lock.
#[derive(Debug, Default)]
pub struct Gate {
    held: Mutex<Vec<ItemId>>,
    released: Condvar,
}

impl Gate {
    /// Holds `item` for an analysis run until the guard drops, unless a promotion applies a plan
    /// to it or `allowed` refuses. `allowed` runs under the gate, so it sees a plan written
    /// before, and [`Gate::apply`] for a plan written after waits for the guard.
    pub fn analyze(&self, item: ItemId, allowed: impl FnOnce() -> bool) -> Option<Held<'_>> {
        let mut held = self.lock();
        if held.contains(&item) || !allowed() {
            return None;
        }
        held.push(item);
        Some(Held { gate: self, item })
    }

    /// Waits until no analysis runs on `item`, then holds it for the plan until the guard drops.
    /// `None` when `cancel` fires first.
    pub fn apply(&self, item: ItemId, cancel: &Cancel) -> Option<Held<'_>> {
        let mut held = self.lock();
        while held.contains(&item) {
            if cancel.is_cancelled() {
                return None;
            }
            held = (self.released.wait_timeout(held, POLL))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        held.push(item);
        Some(Held { gate: self, item })
    }

    fn lock(&self) -> MutexGuard<'_, Vec<ItemId>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// An item that an analysis run or a plan holds. See [`Gate`].
#[derive(Debug)]
#[must_use = "the item is free again once this drops"]
pub struct Held<'a> {
    gate: &'a Gate,
    item: ItemId,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut held = self.gate.lock();
        if let Some(index) = held.iter().position(|other| *other == self.item) {
            held.swap_remove(index);
        }
        drop(held);
        self.gate.released.notify_all();
    }
}
