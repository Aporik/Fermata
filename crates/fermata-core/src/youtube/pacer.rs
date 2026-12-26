//! The InnerTube pacer, which the monitor's polls and sweeps share with live probes. The
//! `Monitoring` row of the roadmap holds the spacing. A probe goes [`PROBE_SPACING`] after the
//! last request, and every other request waits the mode's spacing after it.
//!
//! Playlist reads and one-time Posts batches wait here for each page. A request that a person
//! waits for takes its slot at once. The monitor's own Posts
//! polls and sweeps are its tasks. A probe or page that waits goes before the monitor's next
//! task, but after [`IN_A_ROW`] of them the next slot is left to the monitor or a page, in turns.
//! Setlist reads take only slots that no probe or page waits for.
//!
//! The first probe of a stream that airs now takes its slot at once, at most [`BURST`] in a row,
//! and the requests after it keep their spacing.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};

use crate::monitor::Mode;

/// The longest single wait of a probe, so a stop or a mode change is seen soon.
const LONGEST_WAIT: Duration = Duration::from_secs(1);
/// Slots that probes and pages take in a row before they leave one, so many streams due at once
/// stop neither the monitor nor a page.
const IN_A_ROW: u32 = 3;
/// The least time from any request to a probe, in every mode, so the tray keeps the probe cadence.
const PROBE_SPACING: SignedDuration = SignedDuration::from_secs(30);
/// First probes that go without spacing before one waits like any other probe.
const BURST: u32 = 4;

#[derive(Default)]
pub struct Pacer {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    /// When the last InnerTube or signed-in request took its slot.
    last: Option<Timestamp>,
    /// Probes waiting for a slot.
    probes: u32,
    /// Playlist and Posts pages waiting for a slot.
    pages: u32,
    /// Slots that probes and pages took since the last one they left.
    streak: u32,
    /// The next slot that they leave is a waiting page's, because the monitor had one since a
    /// page last did.
    page_next: bool,
    /// First probes that went without spacing since the last spaced request.
    burst: u32,
    /// When the last request that a person waited for went at once.
    asked: Option<Timestamp>,
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Waiter {
    /// The first probe of a stream that airs now.
    First,
    Probe,
    Page,
}

impl State {
    /// When the monitor's InnerTube tasks may run. A waiting probe or page takes the next slot,
    /// unless it is left to the monitor.
    pub(crate) fn for_monitor(&self, now: Timestamp) -> Option<Timestamp> {
        let held = if self.leaves_slot() {
            self.page_next && self.pages > 0
        } else {
            self.probes + self.pages > 0
        };
        self.spaced().max(held.then(|| now + self.mode.spacing()))
    }

    /// The mode's spacing after the last request.
    fn spaced(&self) -> Option<Timestamp> {
        Some(self.last? + self.mode.spacing())
    }

    /// A spaced request goes out now.
    fn spend(&mut self, now: Timestamp) {
        self.last = Some(now);
        self.burst = 0;
    }

    /// The monitor sends a request now.
    pub(crate) fn claim(&mut self, now: Timestamp) {
        self.spend(now);
        self.streak = 0;
        self.page_next = true;
    }

    /// Whether probes and pages took enough slots in a row and leave the next one.
    fn leaves_slot(&self) -> bool {
        self.streak >= IN_A_ROW
    }

    fn for_first(&self) -> Option<Timestamp> {
        self.for_probe().filter(|_| self.burst >= BURST)
    }

    fn for_probe(&self) -> Option<Timestamp> {
        let after = if self.leaves_slot() {
            self.spaced()
        } else {
            self.last
        };
        Some(after? + PROBE_SPACING)
    }

    fn for_page(&self) -> Option<Timestamp> {
        let next = self.spaced()?;
        Some(if self.leaves_slot() && !self.page_next {
            next + self.mode.spacing()
        } else {
            next
        })
    }

    fn waiting(&mut self, waiter: Waiter) -> &mut u32 {
        match waiter {
            Waiter::First | Waiter::Probe => &mut self.probes,
            Waiter::Page => &mut self.pages,
        }
    }

    /// `waiter` sends a request now.
    fn take(&mut self, waiter: Waiter, now: Timestamp) {
        if waiter == Waiter::First && self.burst < BURST {
            self.last = Some(now);
            self.burst += 1;
            return;
        }
        let page = waiter == Waiter::Page;
        self.spend(now);
        if !self.leaves_slot() {
            self.streak += 1;
        } else if page && self.page_next {
            self.streak = 0;
        } else {
            // The monitor let its slot pass, which counts as its turn.
            self.streak = 1;
            self.page_next = true;
        }
        if page {
            self.page_next = false;
        }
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
        self.wait(Waiter::Probe, clock, stopped)
    }

    /// Takes a slot at once as the first probe of a stream that airs now, even right after another
    /// request. After [`BURST`] of them in a row it waits as [`Self::take`] does.
    pub fn take_first(&self, clock: &dyn Fn() -> Timestamp, stopped: &dyn Fn() -> bool) -> bool {
        self.wait(Waiter::First, clock, stopped)
    }

    /// Takes a slot for a request that a person waits for: at once, even right after another
    /// request, unless another such request went at once within the mode's spacing, and then as
    /// [`Self::take_page`] does. The requests after it keep their spacing from it, and it leaves
    /// the first probes their count.
    pub fn take_asked(&self, clock: &dyn Fn() -> Timestamp, stopped: &dyn Fn() -> bool) -> bool {
        {
            let mut state = self.lock();
            if stopped() {
                return false;
            }
            let now = clock();
            let spacing = state.mode.spacing();
            if state.asked.is_none_or(|at| at + spacing <= now) {
                state.asked = Some(now);
                state.last = Some(now);
                drop(state);
                self.changed.notify_all();
                return true;
            }
        }
        self.wait(Waiter::Page, clock, stopped)
    }

    /// Like [`Self::take`], for a page of a playlist read or a one-time Posts batch.
    pub fn take_page(&self, clock: &dyn Fn() -> Timestamp, stopped: &dyn Fn() -> bool) -> bool {
        self.wait(Waiter::Page, clock, stopped)
    }

    fn wait(
        &self,
        waiter: Waiter,
        clock: &dyn Fn() -> Timestamp,
        stopped: &dyn Fn() -> bool,
    ) -> bool {
        let mut state = self.lock();
        *state.waiting(waiter) += 1;
        let taken = loop {
            if stopped() {
                break false;
            }
            let now = clock();
            let ready = match waiter {
                Waiter::First => state.for_first(),
                Waiter::Probe => state.for_probe(),
                Waiter::Page => state.for_page(),
            };
            match ready {
                Some(ready) if ready > now => {
                    let left = Duration::try_from(now.duration_until(ready)).unwrap_or_default();
                    state = self
                        .changed
                        .wait_timeout(state, left.min(LONGEST_WAIT))
                        .expect("mutex poisoned")
                        .0;
                }
                _ => {
                    state.take(waiter, now);
                    break true;
                }
            }
        };
        *state.waiting(waiter) -= 1;
        taken
    }

    /// Waits for a slot that no probe or page waits for and takes it, without holding back the
    /// monitor, as setlist reads do. Returns `false` without taking one once `stopped` returns
    /// `true`.
    pub fn take_spare(&self, clock: &dyn Fn() -> Timestamp, stopped: &dyn Fn() -> bool) -> bool {
        let mut state = self.lock();
        loop {
            if stopped() {
                return false;
            }
            let now = clock();
            let wait = match state.spaced() {
                Some(ready) if ready > now => now.duration_until(ready),
                _ if state.probes + state.pages > 0 => state.mode.spacing(),
                _ => {
                    state.spend(now);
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
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::thread;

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
    fn a_request_that_a_person_waits_for_goes_at_once_once_per_spacing() {
        // Shows `early` until it was asked `looks` times, then `ready`, and counts the looks.
        let clock = |looks: &std::cell::Cell<u32>, early: i64, ready: i64, after: u32| {
            looks.set(looks.get() + 1);
            at(if looks.get() <= after { early } else { ready })
        };
        let pacer = Pacer::new(Mode::Foreground);
        pacer.lock().claim(at(0));
        pacer.lock().burst = 2;
        assert!(pacer.take_asked(&|| at(1), &|| false));
        assert_eq!(pacer.lock().burst, 2, "first probes keep their count");
        assert_eq!(pacer.lock().for_monitor(at(1)), Some(at(31)));

        // Another one within the spacing waits as a page.
        let looks = std::cell::Cell::new(0);
        assert!(pacer.take_asked(&|| clock(&looks, 30, 31, 2), &|| false));
        assert_eq!(looks.get(), 3, "it waits until 31 s");

        assert!(pacer.take_asked(&|| at(61), &|| false));
        let looks = std::cell::Cell::new(0);
        assert!(pacer.take_page(&|| clock(&looks, 90, 91, 1), &|| false));
        assert_eq!(looks.get(), 2, "a page waits the spacing after it");
        assert!(!pacer.take_asked(&|| at(200), &|| true));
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
    fn in_the_tray_pages_and_spare_reads_keep_60_seconds_after_a_probe() {
        for take in [Pacer::take_page, Pacer::take_spare] {
            let pacer = Pacer::new(Mode::Tray);
            assert!(pacer.take(&|| at(0), &|| false));
            let looked = std::cell::Cell::new(false);
            assert!(!take(&pacer, &|| at(59), &|| looked.replace(true)));
            assert!(take(&pacer, &|| at(60), &|| false));
        }
    }

    /// Who takes each slot in the tray over `seconds` after a monitor request, while a probe and a
    /// page each wait again as soon as they took one, and so does the monitor if `monitor`.
    fn tray_slots(seconds: i64, monitor: bool) -> Vec<(i64, &'static str)> {
        let pacer = Pacer::new(Mode::Tray);
        pacer.lock().claim(at(0));
        let (now, done) = (AtomicI64::new(0), AtomicBool::new(false));
        let looked = [AtomicI64::new(-1), AtomicI64::new(-1)];
        let slots = Mutex::new(Vec::new());
        thread::scope(|scope| {
            for (name, take, looked) in [
                ("probe", Pacer::take as fn(&_, &_, &_) -> _, &looked[0]),
                ("page", Pacer::take_page, &looked[1]),
            ] {
                let (pacer, now, done, slots) = (&pacer, &now, &done, &slots);
                scope.spawn(move || {
                    let clock = || {
                        let second = now.load(Ordering::SeqCst);
                        looked.store(second, Ordering::SeqCst);
                        at(second)
                    };
                    while take(pacer, &clock, &|| done.load(Ordering::SeqCst)) {
                        let second = looked.load(Ordering::SeqCst);
                        slots.lock().unwrap().push((second, name));
                    }
                });
            }
            let mut wake = at(0);
            for second in (0..=seconds).step_by(10) {
                now.store(second, Ordering::SeqCst);
                while looked.iter().any(|at| at.load(Ordering::SeqCst) < second) {
                    // Wakes the waiting threads.
                    pacer.set_mode(Mode::Tray);
                    thread::yield_now();
                }
                if monitor && wake <= at(second) {
                    let mut state = pacer.lock();
                    wake = state.for_monitor(at(second)).unwrap();
                    if wake <= at(second) {
                        state.claim(at(second));
                        slots.lock().unwrap().push((second, "monitor"));
                    }
                }
            }
            done.store(true, Ordering::SeqCst);
            pacer.set_mode(Mode::Tray);
        });
        let mut slots = slots.into_inner().unwrap();
        slots.sort_unstable();
        slots
    }

    #[test]
    fn in_the_tray_a_page_and_the_monitor_each_get_a_slot_every_300_seconds_beside_probes() {
        let expected = [
            (30, "probe"),
            (60, "probe"),
            (90, "probe"),
            (150, "page"),
            (180, "probe"),
            (210, "probe"),
            (240, "probe"),
            (300, "monitor"),
            (330, "probe"),
            (360, "probe"),
            (390, "probe"),
            (450, "page"),
            (480, "probe"),
            (510, "probe"),
            (540, "probe"),
            (600, "monitor"),
        ];
        assert_eq!(tray_slots(600, true), expected);
        // Slots that the monitor lets pass cost a page nothing.
        let pages: Vec<_> = (tray_slots(750, false).into_iter())
            .filter(|(_, name)| *name == "page")
            .collect();
        assert_eq!(pages, [(150, "page"), (450, "page"), (750, "page")]);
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
        assert_eq!((state.for_monitor(at(30)), state.streak), (Some(at(60)), 1));
    }

    #[test]
    fn a_first_probe_goes_at_once_after_the_monitor_which_keeps_its_spacing_after_it() {
        let pacer = Pacer::new(Mode::Tray);
        pacer.lock().claim(at(0));
        assert!(pacer.take_first(&|| at(1), &|| false));
        assert_eq!(pacer.lock().for_monitor(at(1)), Some(at(61)));
        probe_at(&pacer, 31);
        assert!(!pacer.take_first(&|| at(32), &|| true));
        assert_eq!(pacer.lock().for_monitor(at(32)), Some(at(91)));
    }

    #[test]
    fn the_fifth_first_probe_in_a_row_waits_and_a_spaced_request_allows_four_more() {
        let first_at_once = |pacer: &Pacer, now: Timestamp| {
            let looked = std::cell::Cell::new(false);
            pacer.take_first(&|| now, &|| looked.replace(true))
        };
        let just_before = |second| at(second) - SignedDuration::from_millis(1);
        let spaced: [fn(&Pacer); 4] = [
            |pacer| assert!(pacer.take(&|| at(60), &|| false)),
            |pacer| assert!(pacer.take_page(&|| at(60), &|| false)),
            |pacer| assert!(pacer.take_spare(&|| at(60), &|| false)),
            |pacer| pacer.lock().claim(at(60)),
        ];
        for request in spaced {
            let pacer = Pacer::new(Mode::Foreground);
            pacer.lock().claim(at(0));
            for second in 1..=4 {
                assert!(first_at_once(&pacer, at(second)));
            }
            assert!(!first_at_once(&pacer, just_before(34)));
            request(&pacer);
            for second in 61..=64 {
                assert!(first_at_once(&pacer, at(second)));
            }
            assert!(!first_at_once(&pacer, just_before(94)));
            assert!(first_at_once(&pacer, at(94)));
        }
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
