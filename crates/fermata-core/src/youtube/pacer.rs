//! The InnerTube pacer, which the monitor's polls and sweeps share with live probes. The
//! `Monitoring` row of the roadmap holds the spacing. A probe that waits for a slot goes before
//! the monitor's next task, except that after [`PROBES_IN_A_ROW`] probes the monitor may take
//! the next slot. Setlist reads take only slots that no probe waits for.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use jiff::Timestamp;

use crate::monitor::Mode;

/// The longest single wait of a probe, so a stop or a mode change is seen soon.
const LONGEST_WAIT: Duration = Duration::from_secs(1);
/// Slots that probes take in a row before the monitor may take one, so many streams due at once
/// do not stop the monitor.
const PROBES_IN_A_ROW: u32 = 3;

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
    /// Slots that probes took since the monitor last took one.
    streak: u32,
    mode: Mode,
}

impl State {
    /// When the monitor's InnerTube tasks may run. A waiting probe takes the next slot.
    pub(crate) fn for_monitor(&self, now: Timestamp) -> Option<Timestamp> {
        let held =
            (self.probes > 0 && self.streak < PROBES_IN_A_ROW).then(|| now + self.mode.spacing());
        self.ready.max(held)
    }

    /// The monitor sends a request now.
    pub(crate) fn claim(&mut self, now: Timestamp) {
        self.ready = Some(now + self.mode.spacing());
        self.streak = 0;
    }

    /// When a probe may take a slot: one slot later once probes took enough in a row, which
    /// leaves the monitor the slot in between.
    fn for_probe(&self) -> Option<Timestamp> {
        let ready = self.ready?;
        Some(if self.streak >= PROBES_IN_A_ROW {
            ready + self.mode.spacing()
        } else {
            ready
        })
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
            match state.for_probe() {
                Some(ready) if ready > now => {
                    let left = Duration::try_from(now.duration_until(ready)).unwrap_or_default();
                    state = self
                        .changed
                        .wait_timeout(state, left.min(LONGEST_WAIT))
                        .expect("mutex poisoned")
                        .0;
                }
                _ => {
                    // The monitor let its slot pass, so the count starts again.
                    let streak = if state.streak >= PROBES_IN_A_ROW {
                        0
                    } else {
                        state.streak
                    };
                    state.claim(now);
                    state.streak = streak + 1;
                    break true;
                }
            }
        };
        state.probes -= 1;
        taken
    }

    /// Waits for a slot that no probe waits for and takes it, without holding back the monitor,
    /// as setlist reads do. Returns `false` without taking one once `stopped` returns `true`.
    pub fn take_spare(&self, clock: &dyn Fn() -> Timestamp, stopped: &dyn Fn() -> bool) -> bool {
        let mut state = self.lock();
        loop {
            if stopped() {
                return false;
            }
            let now = clock();
            let wait = match state.ready {
                Some(ready) if ready > now => now.duration_until(ready),
                _ if state.probes > 0 => state.mode.spacing(),
                _ => {
                    state.ready = Some(now + state.mode.spacing());
                    return true;
                }
            };
            let left = Duration::try_from(wait).unwrap_or_default();
            state = self
                .changed
                .wait_timeout(state, left.min(LONGEST_WAIT))
                .expect("mutex poisoned")
                .0;
        }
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

    use jiff::SignedDuration;

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds).unwrap()
    }

    /// Waits as a probe that comes a millisecond before `slot`, and takes its slot at `slot`.
    fn probe_at(pacer: &Pacer, slot: i64) {
        let looks = std::cell::Cell::new(0);
        let clock = || {
            looks.set(looks.get() + 1);
            if looks.get() == 1 {
                at(slot) - SignedDuration::from_millis(1)
            } else {
                at(slot)
            }
        };
        assert!(
            pacer.take(&clock, &|| looks.get() > 1),
            "the slot is later than {slot} s"
        );
        assert_eq!(looks.get(), 2, "the slot is earlier than {slot} s");
    }

    #[test]
    fn a_probe_due_30_seconds_after_the_last_one_takes_its_slot_on_time_in_the_tray() {
        let pacer = Pacer::new(Mode::Tray);
        assert!(pacer.take(&|| at(-16), &|| false));
        probe_at(&pacer, 14);
    }

    #[test]
    fn in_the_tray_a_probe_goes_30_seconds_after_the_monitor_and_the_monitor_60_after_a_probe() {
        let pacer = Pacer::new(Mode::Tray);
        pacer.lock().claim(at(0));
        assert_eq!(pacer.lock().for_monitor(at(0)), Some(at(60)));
        probe_at(&pacer, 30);
        assert_eq!(pacer.lock().for_monitor(at(30)), Some(at(90)));
    }

    #[test]
    fn in_the_tray_a_probe_leaves_the_monitor_a_slot_after_three_in_a_row() {
        let three_probes = || {
            let pacer = Pacer::new(Mode::Tray);
            assert!(pacer.take(&|| at(0), &|| false));
            probe_at(&pacer, 30);
            probe_at(&pacer, 60);
            assert_eq!(pacer.lock().for_monitor(at(60)), Some(at(120)));
            pacer
        };
        probe_at(&three_probes(), 150);

        let pacer = three_probes();
        pacer.lock().claim(at(120));
        probe_at(&pacer, 150);
        probe_at(&pacer, 180);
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
    fn the_monitor_may_take_a_slot_after_three_probes_in_a_row() {
        let pacer = Pacer::new(Mode::Foreground);
        for slot in 0..3 {
            assert!(pacer.take(&|| at(slot * 30), &|| false));
        }
        let mut state = pacer.lock();
        state.probes = 1;
        // The monitor is not held back for the waiting probe, which waits one slot more.
        assert_eq!(state.for_monitor(at(70)), Some(at(90)));
        assert_eq!(state.for_probe(), Some(at(120)));
        state.claim(at(90));
        assert_eq!(state.for_probe(), Some(at(120)));
        assert_eq!(state.for_monitor(at(100)), Some(at(130)));
        state.probes = 0;
        drop(state);
        // A monitor that lets its slot pass leaves the probes another three.
        let pacer = Pacer::new(Mode::Foreground);
        for slot in 0..3 {
            assert!(pacer.take(&|| at(slot * 30), &|| false));
        }
        assert!(pacer.take(&|| at(120), &|| false));
        assert_eq!(pacer.lock().streak, 1);
    }

    #[test]
    fn a_spare_slot_waits_for_probes_and_leaves_the_probe_streak() {
        let pacer = Pacer::new(Mode::Foreground);
        assert!(pacer.take(&|| at(0), &|| false));
        pacer.lock().probes = 1;
        // A waiting probe keeps the free slot until the wait is stopped.
        let looked = std::cell::Cell::new(0);
        let stopped = || {
            looked.set(looked.get() + 1);
            looked.get() > 1
        };
        assert!(!pacer.take_spare(&|| at(30), &stopped));
        pacer.lock().probes = 0;
        assert!(pacer.take_spare(&|| at(30), &|| false));
        let state = pacer.lock();
        assert_eq!((state.ready, state.streak), (Some(at(60)), 1));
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
