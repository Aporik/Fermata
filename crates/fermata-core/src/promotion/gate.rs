//! When analysis may start on a live item, and the gate that keeps analyses and a promotion's
//! change of representative off the same item at once.
//!
//! A provisional item is ready once its post-live replay is the representative and its
//! promotion has nothing left that could replace it soon. A later VOD may still replace the
//! replay. Song detection then runs again on the new representative.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::progress::Progress;
use super::versions::uncompared;
use crate::archive::{Item, ItemId, Live, Origin};
use crate::import::Cancel;

/// How often a promotion waiting for an analysis looks at its cancel.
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

/// Keeps one item from being read by an analysis while its promotion changes the representative.
/// Song detection takes [`Gate::analyze`] around each run and speech recognition around each
/// decode. [`super::Promoter`] takes [`Gate::apply`] around a plan that may replace or discard a
/// version. Several analyses may hold an item at a time, and a promotion has the right of way:
/// once it waits for an item, no new analysis gets it. Neither side holds an Archive or Workspace
/// lock while it waits, and only the check of [`Gate::analyze`] runs under the gate's own lock.
#[derive(Debug, Default)]
pub struct Gate {
    items: Mutex<Items>,
    released: Condvar,
}

/// An item is in a list once for each guard.
#[derive(Debug, Default)]
struct Items {
    analyzed: Vec<ItemId>,
    /// Those that a plan waits for or holds.
    claimed: Vec<ItemId>,
    applied: Vec<ItemId>,
}

impl Gate {
    /// Holds `item` for an analysis until the guard drops, unless a promotion waits for it or
    /// applies a plan to it, or `allowed` refuses. `allowed` runs under the gate, so it sees a
    /// plan written before, and [`Gate::apply`] for a plan written after waits for the guard.
    pub fn analyze(&self, item: ItemId, allowed: impl FnOnce() -> bool) -> Option<Held<'_>> {
        let mut items = self.lock();
        if items.claimed.contains(&item) || !allowed() {
            return None;
        }
        items.analyzed.push(item);
        Some(self.held(item, Holder::Analysis))
    }

    /// Keeps new analyses from `item`, waits until none runs on it, then holds it for the plan
    /// until the guard drops. `None` when `cancel` fires first.
    pub fn apply(&self, item: ItemId, cancel: &Cancel) -> Option<Held<'_>> {
        let mut items = self.lock();
        items.claimed.push(item);
        while items.analyzed.contains(&item) || items.applied.contains(&item) {
            if cancel.is_cancelled() {
                remove(&mut items.claimed, item);
                return None;
            }
            items = (self.released.wait_timeout(items, POLL))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        items.applied.push(item);
        Some(self.held(item, Holder::Plan))
    }

    fn held(&self, item: ItemId, holder: Holder) -> Held<'_> {
        Held {
            gate: self,
            item,
            holder,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Items> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn remove(items: &mut Vec<ItemId>, item: ItemId) {
    if let Some(index) = items.iter().position(|other| *other == item) {
        items.swap_remove(index);
    }
}

#[derive(Debug)]
enum Holder {
    Analysis,
    Plan,
}

/// An item that an analysis or a plan holds. See [`Gate`].
#[derive(Debug)]
#[must_use = "the item is free again once this drops"]
pub struct Held<'a> {
    gate: &'a Gate,
    item: ItemId,
    holder: Holder,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut items = self.gate.lock();
        match self.holder {
            Holder::Analysis => remove(&mut items.analyzed, self.item),
            Holder::Plan => {
                remove(&mut items.applied, self.item);
                remove(&mut items.claimed, self.item);
            }
        }
        drop(items);
        self.gate.released.notify_all();
    }
}
