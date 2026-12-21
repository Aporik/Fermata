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

use std::sync::{Mutex, MutexGuard};

pub use capture::{Capture, Running};
pub use finalize::{Finalized, Saved, finalize};
pub use hls::broadcast_start;
pub use probe::{Airing, BroadcastTime, Probe, Probed, Prober, Replay, Status, Unknown};
pub use recorder::{Config, Control, Ended, Event, PartEnd, Target, record};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
