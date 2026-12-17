//! The InnerTube pacer, which the monitor's polls and sweeps share with live probes. The
//! `Monitoring` row of the roadmap holds the spacing. A probe that waits for a slot goes before
//! the monitor's next task.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use jiff::Timestamp;

use crate::monitor::Mode;

/// The longest single wait of a probe, so a stop or a mode change is seen soon.
const LONGEST_WAIT: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Pacer {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    /// No InnerTube or signed-in request starts before this time.
    ready: Option<Timestamp>,
    /// Probes waiting for a slot.
    probes: u32,
    mode: Mode,
}

impl State {
    /// When the monitor's InnerTube tasks may run. A waiting probe takes the next slot.
    pub(crate) fn for_monitor(&self, now: Timestamp) -> Option<Timestamp> {
        let held = (self.probes > 0).then(|| now + self.mode.spacing());
        self.ready.max(held)
    }

    /// The monitor sends a request now.
    pub(crate) fn claim(&mut self, now: Timestamp) {
        self.ready = Some(now + self.mode.spacing());
    }

    pub(crate) fn ready(&self) -> Option<Timestamp> {
        self.ready
    }

    /// What the monitor's schedule decided once its task ended.
    pub(crate) fn set_ready(&mut self, ready: Option<Timestamp>) {
        self.ready = ready;
    }
}

impl Pacer {
    pub fn new(mode: Mode) -> Self {
        Self {
            state: Mutex::new(State {
                mode,
                ..State::default()
            }),
            changed: Condvar::new(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.lock().mode
    }

    pub fn set_mode(&self, mode: Mode) {
        self.lock().mode = mode;
        self.changed.notify_all();
    }

    /// Waits for the next slot as a probe and takes it. Returns `false` without taking one once
    /// `stopped` returns `true`. `clock` gives the time.
    pub fn take(&self, clock: &dyn Fn() -> Timestamp, stopped: &dyn Fn() -> bool) -> bool {
        let mut state = self.lock();
        state.probes += 1;
        let taken = loop {
            if stopped() {
                break false;
            }
            let now = clock();
            match state.ready {
                Some(ready) if ready > now => {
                    let left = Duration::try_from(now.duration_until(ready)).unwrap_or_default();
                    state = self
                        .changed
                        .wait_timeout(state, left.min(LONGEST_WAIT))
                        .expect("mutex poisoned")
                        .0;
                }
                _ => {
                    state.claim(now);
                    break true;
                }
            }
        };
        state.probes -= 1;
        taken
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("mutex poisoned")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds).unwrap()
    }

    #[test]
    fn a_waiting_probe_holds_back_the_monitor_and_spaces_requests() {
        let pacer = Arc::new(Pacer::new(Mode::Foreground));
        pacer.lock().claim(at(0));
        assert_eq!(pacer.lock().for_monitor(at(10)), Some(at(30)));
        // A probe that finds the slot free takes it at once.
        let probe = pacer.take(&|| at(30), &|| false);
        assert!(probe);
        assert_eq!(pacer.lock().for_monitor(at(30)), Some(at(60)));
        // While a probe waits, the monitor waits a whole spacing after now.
        pacer.lock().set_ready(None);
        pacer.lock().probes = 1;
        assert_eq!(pacer.lock().for_monitor(at(40)), Some(at(70)));
    }

    #[test]
    fn a_stopped_probe_takes_no_slot() {
        let pacer = Arc::new(Pacer::new(Mode::Tray));
        pacer.lock().claim(Timestamp::now());
        let waiting = Arc::clone(&pacer);
        let probe = thread::spawn(move || waiting.take(&Timestamp::now, &|| true));
        assert!(!probe.join().unwrap());
        assert_eq!(pacer.lock().probes, 0);
    }
}
