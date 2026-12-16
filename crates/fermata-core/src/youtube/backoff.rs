//! Holds back every background request of one YouTube context, anonymous or signed in, after
//! YouTube limits one. Polls and saves of the same context share one [`Backoff`].

use jiff::{SignedDuration, Timestamp};

const STEPS: [SignedDuration; 6] = [
    SignedDuration::from_mins(15),
    SignedDuration::from_mins(30),
    SignedDuration::from_hours(1),
    SignedDuration::from_hours(2),
    SignedDuration::from_hours(4),
    SignedDuration::from_hours(6),
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backoff {
    level: usize,
    /// When the last limit arrived.
    since: Option<Timestamp>,
    until: Option<Timestamp>,
}

impl Backoff {
    /// The end of the current backoff, if it has not ended by `now`.
    pub fn until(&self, now: Timestamp) -> Option<Timestamp> {
        self.until.filter(|until| *until > now)
    }

    /// Backs off for 15 minutes, doubling each time up to 6 hours, and returns the end.
    pub fn throttled(&mut self, now: Timestamp) -> Timestamp {
        let until = now + STEPS[self.level.min(STEPS.len() - 1)];
        self.level += 1;
        self.since = Some(now);
        self.until = Some(until);
        until
    }

    /// Resets the backoff after a request that `started` after the last limit succeeded. A
    /// request that was already running when the limit arrived proves nothing.
    pub fn succeeded(&mut self, started: Timestamp) {
        if self.since.is_none_or(|since| started >= since) {
            *self = Self::default();
        }
    }
}
