//! When to probe a stream that no recording holds yet.

use jiff::{SignedDuration, Timestamp};

/// Probes start this long before a scheduled start.
pub const EARLY: SignedDuration = SignedDuration::from_mins(2);
/// Probes run every [`CLOSE_EVERY`] until this long after their window opens, 10 minutes after
/// a scheduled start.
const CLOSE: SignedDuration = SignedDuration::from_mins(12);
const CLOSE_EVERY: SignedDuration = SignedDuration::from_secs(30);
/// Then every [`LATER_EVERY`] until this long after it opens, 60 minutes after a scheduled
/// start. After that, the Live tab poll is left to find the stream live.
const LATER: SignedDuration = SignedDuration::from_mins(62);
const LATER_EVERY: SignedDuration = SignedDuration::from_mins(2);
/// While the Live tab lists a stream as live and no probe agreed yet, probes repeat this often.
pub const LIVE_TAB_EVERY: SignedDuration = SignedDuration::from_mins(2);

/// When to probe next in a window that opens at `opens`, after the last probe at `last`. `None`
/// once the window has closed.
///
/// A scheduled stream's window opens [`EARLY`] before its start. A recording whose parts an
/// earlier run left opens one when the app finds them, and finalizes them once it closes
/// without a probe that says live.
pub fn next(opens: Timestamp, last: Option<Timestamp>) -> Option<Timestamp> {
    let next = match last {
        Some(last) if last >= opens => {
            let every = if last < opens + CLOSE {
                CLOSE_EVERY
            } else {
                LATER_EVERY
            };
            last + every
        }
        _ => opens,
    };
    (next <= opens + LATER).then_some(next)
}

/// When to probe a stream again that a page said ended without settling it, or that the person
/// just asked for, after the last probe at `last`.
pub fn soon(last: Option<Timestamp>) -> Timestamp {
    last.map_or(Timestamp::UNIX_EPOCH, |last| last + CLOSE_EVERY)
}

/// When to probe a stream that the Live tab lists as live, after the last probe at `last`.
pub fn live_tab(last: Option<Timestamp>) -> Timestamp {
    last.map_or(Timestamp::UNIX_EPOCH, |last| last + LIVE_TAB_EVERY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: i64, seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + minutes * 60 + seconds).unwrap()
    }

    #[test]
    fn scheduled_streams_probe_every_30_seconds_then_every_2_minutes_then_stop() {
        // Scheduled at minute 0, so the window opens 2 minutes early.
        let opens = at(0, 0) - EARLY;
        assert_eq!(next(opens, None), Some(at(-2, 0)));
        assert_eq!(next(opens, Some(at(-2, 0))), Some(at(-2, 30)));
        assert_eq!(next(opens, Some(at(9, 50))), Some(at(10, 20)));
        assert_eq!(next(opens, Some(at(10, 20))), Some(at(12, 20)));
        assert_eq!(next(opens, Some(at(58, 0))), Some(at(60, 0)));
        assert_eq!(next(opens, Some(at(60, 0))), None);
        // A probe before the window opened does not count.
        assert_eq!(next(opens, Some(at(-30, 0))), Some(at(-2, 0)));
    }

    #[test]
    fn a_live_tab_listing_probes_at_once_then_every_2_minutes() {
        assert!(live_tab(None) < at(0, 0));
        assert_eq!(live_tab(Some(at(0, 0))), at(2, 0));
    }
}
