//! Records live streams into their item folders while they air. The `Recording` row of the
//! roadmap holds the decisions, and [`assume`] how the P17 study measured YouTube's live stream.
//!
//! A `record` job of the queue asks for a recording. Its runner probes the stream's watch page
//! through the InnerTube pacer on the [`watch`] cadence, and starts [`record`] only after a probe
//! that says live. [`record`] writes parts into `recording/` in the item folder as they arrive,
//! and reconnects after an outage. Once it ends, [`finalize`] turns each part into a `recording`
//! version with its map, and [`jobs::end`] queues the `promote` job that compares it with the
//! replay and the VOD, or the media save that waits for the replay of a missed stream.

mod assume;
pub mod capture;
mod finalize;
pub mod hls;
pub mod jobs;
pub mod part;
pub mod probe;
mod recorder;
#[cfg(test)]
mod tests;
pub mod watch;

use std::sync::Mutex;

use jiff::Timestamp;

use crate::archive::{Archive, ItemId};
use crate::index::Workspace;
use crate::lock;
use crate::youtube::catalog::Error;

pub use capture::{Capture, Running};
pub use finalize::{Finalized, Saved, finalize};
pub use hls::broadcast_start;
pub use probe::{Airing, BroadcastTime, Pace, Probe, Probed, Prober, Replay, Status, Unknown};
pub use recorder::{Config, Control, Ended, Event, PartEnd, Target, record};

/// Keeps a start that a watch page gave `item`'s broadcast: a schedule in the Workspace, and the
/// actual start in the item's record, where the first one stays. Returns whether the item's date
/// may have changed. Locks `archive` before `workspace`.
pub fn note_broadcast(
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    item: ItemId,
    time: BroadcastTime,
) -> Result<bool, Error> {
    match time {
        BroadcastTime::Scheduled(at) => Ok(lock(workspace).note_schedule(item, at)?),
        BroadcastTime::Started(at) => {
            let mut archive = lock(archive);
            let known = (archive.catalog().items.get(&item))
                .is_some_and(|entry| entry.record.started().is_some());
            if !known {
                let _: Timestamp = archive.keep_started(item, at, &mut lock(workspace))?;
            }
            Ok(!known)
        }
    }
}
