//! What the supervisor does about a `record` job that no recording holds, and how a job ends.

use fermata_core::diagnostics::{LiveVerdict, RecordingEnd};
use fermata_core::live::jobs::Ending;
use fermata_core::live::{self, Airing, Ended, Replay, Status, jobs, watch};
use fermata_core::queue::{Context, Job};
use fermata_core::youtube::catalog::Broadcast;
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;

/// What this run knows about the stream of one waiting job.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Watch {
    /// The last probe that the next one is spaced from. `None` also right after the page that made
    /// probes sign in, so the first signed-in one is due at once.
    pub last: Option<Timestamp>,
    /// What the last probe said.
    pub verdict: Option<LiveVerdict>,
    /// When this run found parts that an earlier one left, which opens a window of probes.
    pub found: Option<Timestamp>,
    /// When this run first saw the Live tab not list the stream, which opens a window too.
    pub left: Option<Timestamp>,
    /// When a save found the stream live, or its recording broke off, which opens a window too,
    /// whatever the listings show.
    pub airs: Option<Timestamp>,
    /// When the person last asked for the stream, which probes one listed as live soon.
    pub asked: Option<Timestamp>,
    /// Probes sign in, after an anonymous one asked for a sign-in.
    pub signed_in: bool,
    /// Nothing is done about the job before this, after its recording broke off, its thread
    /// panicked or its end could not be written, so that one that keeps failing is not tried again
    /// without a pause.
    pub hold: Option<Timestamp>,
    /// The versions saved from this recording before its end could not be written.
    pub saved: u32,
}

impl Watch {
    /// Keeps what the probe at `start` said, which went out as `sent` had it, and whether the next
    /// one signs in. The first one that does is due at once: the page only asked for a sign-in, and
    /// with DVR off a live playlist reaches back only about 30 seconds. Later ones keep the
    /// cadence, since someone without the membership gets the same page signed in.
    pub fn probed(&mut self, sent: &Self, start: Timestamp, verdict: LiveVerdict, signed_in: bool) {
        let turned = signed_in && !sent.signed_in;
        self.last = (!turned).then_some(start);
        self.verdict = Some(verdict);
        self.signed_in = signed_in;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    Probe(Timestamp),
    /// Nothing to probe until a Live tab lists the stream as live.
    Wait,
    /// Finalize the parts that an earlier run left, since the stream never came back.
    Finish,
    /// End the job without a recording, saying why.
    Miss(Miss),
}

/// Why a stream was never recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Miss {
    /// Its wait ran out before it aired.
    NeverAired,
    Ended,
    PostLive,
    Private,
    Deleted,
}

impl Miss {
    fn name(self) -> &'static str {
        match self {
            Self::NeverAired => "never_aired",
            Self::Ended => "ended",
            Self::PostLive => "post_live",
            Self::Private => "private",
            Self::Deleted => "deleted",
        }
    }
}

impl From<Ended> for Miss {
    fn from(ended: Ended) -> Self {
        match ended {
            Ended::Stream(Replay::PostLive) => Self::PostLive,
            Ended::Gone { private: true } => Self::Private,
            Ended::Gone { private: false } => Self::Deleted,
            _ => Self::Ended,
        }
    }
}

/// What YouTube served once the stream that `ended` ended was over. `None` when no page said so.
fn over(ended: Ended) -> Option<Replay> {
    match ended {
        Ended::Stream(replay) => Some(replay),
        Ended::Gone { .. } => Some(Replay::None),
        _ => None,
    }
}

/// How a `record` job ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The stream or its capture ended this way.
    Ended(Ended),
    /// The capture broke, saying why.
    Failed(String),
    /// The stream was never recorded, though no page said that it ended.
    Missed(Miss),
    /// The person ended it.
    Finished,
}

/// What a finished job says: its ending in the queue, and what the window shows. `finished` when
/// the person ended it, whatever else ended it meanwhile. `versions` and `unfinalized` count the
/// parts that finalizing saved and kept. `context` is where its probes went.
pub fn conclusion(
    outcome: &Outcome,
    finished: bool,
    versions: u32,
    unfinalized: u32,
    context: Context,
) -> (Ending, Concluded) {
    let recorded = versions + unfinalized > 0;
    if finished && !recorded {
        return (Ending::Cancelled, Concluded::Cancelled);
    }
    let failed = unfinalized > 0;
    let ended = |how: RecordingEnd, failed: bool, detail: &str, over: Option<Replay>| {
        let detail = detail.to_owned();
        let ending = Ending::Recorded {
            detail,
            failed,
            over,
        };
        (ending, Concluded::Ended(how))
    };
    let missed = |miss: Miss, detail: &str, over: Option<Replay>| {
        let detail = detail.to_owned();
        let ending = Ending::Missed {
            detail,
            context,
            over,
        };
        (ending, Concluded::Missed(miss))
    };
    match outcome {
        Outcome::Failed(why) => ended(RecordingEnd::Failed, true, &format!("failed: {why}"), None),
        Outcome::Ended(how) if recorded => {
            let end = RecordingEnd::from(*how);
            ended(end, failed, end.name(), over(*how))
        }
        Outcome::Missed(miss) if recorded => ended(RecordingEnd::Ended, failed, miss.name(), None),
        Outcome::Finished if recorded => ended(RecordingEnd::Finished, failed, "finished", None),
        Outcome::Finished | Outcome::Ended(Ended::Finished) => {
            (Ending::Cancelled, Concluded::Cancelled)
        }
        Outcome::Ended(Ended::Station) => (Ending::Station, Concluded::Cancelled),
        Outcome::Ended(how) => {
            let detail = RecordingEnd::from(*how).name();
            missed(Miss::from(*how), detail, over(*how))
        }
        Outcome::Missed(miss) => missed(*miss, miss.name(), None),
    }
}

/// What the window shows for a finished job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Concluded {
    Ended(RecordingEnd),
    Missed(Miss),
    Cancelled,
}

/// When to probe the stream of `job`, given what its channel's Live tab shows, the start last
/// `scheduled` for it, and whether parts of an earlier run wait in its item folder. A held job says
/// to probe when its hold ends, and is planned again then.
pub fn plan(
    job: &Job,
    broadcast: Option<&Broadcast>,
    scheduled: Option<Timestamp>,
    parts: bool,
    watch: &Watch,
    now: Timestamp,
) -> Plan {
    if let Some(at) = watch.hold.filter(|at| *at > now) {
        return Plan::Probe(at);
    }
    if parts {
        let opens = watch.found.unwrap_or(now);
        return watch::next(opens, watch.last).map_or(Plan::Finish, Plan::Probe);
    }
    if let Some(at) = watch.airs.and_then(|airs| watch::next(airs, watch.last)) {
        return Plan::Probe(at);
    }
    // A stream listed as live no longer shows the schedule that its wait counts from.
    let from = job.ready_from.max(scheduled).unwrap_or(now);
    if from + jobs::WAIT <= now {
        return Plan::Miss(Miss::NeverAired);
    }
    match broadcast {
        Some(Broadcast::Live)
            if watch.verdict == Some(LiveVerdict::Ended) || watch.asked > watch.last =>
        {
            Plan::Probe(watch::soon(watch.last))
        }
        Some(Broadcast::Live) => Plan::Probe(watch::live_tab(watch.last)),
        Some(Broadcast::Upcoming {
            scheduled: Some(at),
        }) => watch::next(*at - watch::EARLY, watch.last).map_or(Plan::Wait, Plan::Probe),
        Some(Broadcast::Upcoming { scheduled: None }) => Plan::Wait,
        // The Live tab does not list it as live or upcoming. Probes tell whether it airs, until
        // two say it ended or the window closes.
        None if watch.verdict == Some(LiveVerdict::Upcoming) => Plan::Wait,
        None => watch::next(watch.left.unwrap_or(now), watch.last)
            .map_or(Plan::Miss(Miss::Ended), Plan::Probe),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum After {
    Record(Airing),
    /// End the job, since the stream ended this way.
    End(Ended),
    /// Probe again on the cadence.
    Again,
}

/// What a probe of a waiting job's stream leads to. `before` is what the previous probe said.
/// A page that settles the end counts at once, and another ended page only once two probes in a
/// row say so, since YouTube has shown one for a stream that went on.
pub fn after(status: &Status, before: Option<LiveVerdict>) -> After {
    let ended_before = matches!(before, Some(LiveVerdict::Ended | LiveVerdict::PostLive));
    match status {
        Status::Live(airing) => After::Record(airing.clone()),
        _ => (status.ended(ended_before)).map_or(After::Again, After::End),
    }
}

/// Whether the next probe signs in: once an anonymous one asked for a sign-in and someone is
/// signed in, as for a members-only stream.
pub fn signs_in(status: &Status, signed_in: bool, session: bool) -> bool {
    signed_in || (session && *status == Status::Unknown(live::Unknown::SignIn))
}

#[cfg(test)]
mod tests {
    use fermata_core::queue::{JobId, Origin, Purpose, State};
    use fermata_core::youtube::download::Quality;
    use jiff::SignedDuration;

    use super::*;

    fn at(minutes: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + minutes * 60).unwrap()
    }

    fn job(ready_from: Option<Timestamp>) -> Job {
        Job {
            id: JobId(1),
            item: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            purpose: Purpose::Record,
            quality: Quality::Best,
            origin: Origin::User,
            state: State::Waiting,
            at: None,
            round: 1,
            attempts: 0,
            first_failure: None,
            ready_from,
            failure: None,
            reason: None,
            detail: None,
            session: None,
            context: Context::Anonymous,
            sign_in: None,
            extra: false,
        }
    }

    #[test]
    fn scheduled_streams_probe_from_two_minutes_early_and_live_ones_every_two_minutes() {
        let upcoming = Broadcast::Upcoming {
            scheduled: Some(at(60)),
        };
        let watch = Watch::default();
        let job = job(Some(at(0)));
        assert_eq!(
            plan(&job, Some(&upcoming), None, false, &watch, at(0)),
            Plan::Probe(at(58))
        );
        let probed = Watch {
            last: Some(at(58)),
            ..Watch::default()
        };
        assert_eq!(
            plan(&job, Some(&upcoming), None, false, &probed, at(58)),
            Plan::Probe(at(58) + SignedDuration::from_secs(30))
        );
        // An hour past its start, only the Live tab can tell.
        let late = Watch {
            last: Some(at(122)),
            ..Watch::default()
        };
        assert_eq!(
            plan(&job, Some(&upcoming), None, false, &late, at(122)),
            Plan::Wait
        );
        assert_eq!(
            plan(&job, Some(&Broadcast::Live), None, false, &late, at(123)),
            Plan::Probe(at(124))
        );
    }

    #[test]
    fn a_wait_runs_out_a_week_after_the_later_of_watching_and_the_schedule() {
        let upcoming = Broadcast::Upcoming {
            scheduled: Some(at(10 * 24 * 60)),
        };
        let job = job(Some(at(0)));
        let watch = Watch::default();
        assert_eq!(
            plan(
                &job,
                Some(&upcoming),
                Some(at(10 * 24 * 60)),
                false,
                &watch,
                at(9 * 24 * 60)
            ),
            Plan::Probe(at(10 * 24 * 60 - 2))
        );
        assert_eq!(
            plan(
                &job,
                Some(&Broadcast::Live),
                Some(at(9 * 24 * 60 - 60)),
                false,
                &watch,
                at(9 * 24 * 60)
            ),
            Plan::Probe(Timestamp::UNIX_EPOCH)
        );
        assert_eq!(
            plan(
                &job,
                Some(&Broadcast::Live),
                None,
                false,
                &watch,
                at(9 * 24 * 60)
            ),
            Plan::Miss(Miss::NeverAired)
        );
        let gone = Broadcast::Upcoming { scheduled: None };
        assert_eq!(
            plan(&job, Some(&gone), None, false, &watch, at(7 * 24 * 60)),
            Plan::Miss(Miss::NeverAired)
        );
    }

    #[test]
    fn parts_of_an_earlier_run_open_a_window_and_finish_once_it_closes() {
        let job = job(Some(at(0)));
        let found = Watch {
            found: Some(at(100)),
            ..Watch::default()
        };
        assert_eq!(
            plan(&job, None, None, true, &found, at(100)),
            Plan::Probe(at(100))
        );
        let closed = Watch {
            last: Some(at(162)),
            ..found
        };
        assert_eq!(plan(&job, None, None, true, &closed, at(162)), Plan::Finish);
    }

    #[test]
    fn a_held_job_is_left_alone_until_its_hold_ends() {
        let job = job(Some(at(0)));
        let week = 7 * 24 * 60;
        let held = Watch {
            hold: Some(at(week + 1)),
            ..Watch::default()
        };
        let next = |parts, now| plan(&job, Some(&Broadcast::Live), None, parts, &held, now);
        for parts in [false, true] {
            assert_eq!(next(parts, at(week)), Plan::Probe(at(week + 1)));
        }
        assert_eq!(next(false, at(week + 1)), Plan::Miss(Miss::NeverAired));
        assert_eq!(next(true, at(week + 1)), Plan::Probe(at(week + 1)));
    }

    #[test]
    fn a_stream_that_left_the_live_tab_is_probed_until_its_window_closes() {
        let job = job(Some(at(0)));
        let left = Watch {
            left: Some(at(5)),
            ..Watch::default()
        };
        assert_eq!(
            plan(&job, None, None, false, &left, at(5)),
            Plan::Probe(at(5))
        );
        // A probe that could not tell leaves the next one on the cadence.
        let unknown = Watch {
            last: Some(at(5)),
            verdict: Some(LiveVerdict::Network),
            ..left
        };
        assert_eq!(
            plan(&job, None, None, false, &unknown, at(5)),
            Plan::Probe(at(5) + SignedDuration::from_secs(30))
        );
        let closed = Watch {
            last: Some(at(66)),
            ..unknown
        };
        assert_eq!(
            plan(&job, None, None, false, &closed, at(66)),
            Plan::Miss(Miss::Ended)
        );
    }

    #[test]
    fn a_stream_that_a_save_found_live_is_probed_at_once_whatever_the_listings_show() {
        let week = 7 * 24 * 60;
        let job = job(Some(at(0)));
        let airs = Watch {
            last: Some(at(week - 1)),
            airs: Some(at(week)),
            ..Watch::default()
        };
        // The last probe came before the save, and the job's wait just ran out.
        for broadcast in [
            None,
            Some(Broadcast::Upcoming { scheduled: None }),
            Some(Broadcast::Upcoming {
                scheduled: Some(at(week + 60)),
            }),
        ] {
            assert_eq!(
                plan(&job, broadcast.as_ref(), None, false, &airs, at(week)),
                Plan::Probe(at(week)),
                "{broadcast:?}"
            );
        }
        // Without a probe that says live, the listings decide again after the window.
        let closed = Watch {
            last: Some(at(week + 62)),
            ..airs
        };
        assert_eq!(
            plan(&job, None, None, false, &closed, at(week + 62)),
            Plan::Miss(Miss::NeverAired)
        );
    }

    /// The conclusion of a signed-in recording that the person did not end.
    fn concluded(outcome: &Outcome, versions: u32, unfinalized: u32) -> (Ending, Concluded) {
        conclusion(outcome, false, versions, unfinalized, Context::SignedIn)
    }

    #[test]
    fn a_broken_recording_ends_failed_and_one_that_received_nothing_is_missed_or_cancelled() {
        let failed = concluded(&Outcome::Failed("yt-dlp is missing".into()), 1, 0);
        assert_eq!(
            failed,
            (
                Ending::Recorded {
                    detail: "failed: yt-dlp is missing".into(),
                    failed: true,
                    over: None,
                },
                Concluded::Ended(RecordingEnd::Failed)
            )
        );
        let ended = concluded(&Outcome::Ended(Ended::Gone { private: true }), 2, 1);
        assert_eq!(
            ended,
            (
                Ending::Recorded {
                    detail: "private".into(),
                    failed: true,
                    over: Some(Replay::None),
                },
                Concluded::Ended(RecordingEnd::Private)
            )
        );
        // The promotion of what it received starts with the replay that its last page served.
        let ended = concluded(&Outcome::Ended(Ended::Stream(Replay::PostLive)), 1, 0);
        assert!(matches!(
            ended.0,
            Ending::Recorded {
                failed: false,
                over: Some(Replay::PostLive),
                ..
            }
        ));
        assert_eq!(
            concluded(&Outcome::Finished, 0, 0),
            (Ending::Cancelled, Concluded::Cancelled)
        );
        assert_eq!(
            concluded(&Outcome::Finished, 1, 0).1,
            Concluded::Ended(RecordingEnd::Finished)
        );
        assert_eq!(
            concluded(&Outcome::Missed(Miss::NeverAired), 0, 0),
            (
                Ending::Missed {
                    detail: "never_aired".into(),
                    context: Context::SignedIn,
                    over: None,
                },
                Concluded::Missed(Miss::NeverAired)
            )
        );
    }

    #[test]
    fn a_recording_that_the_person_ended_with_nothing_received_is_cancelled_however_it_ended() {
        for outcome in [
            Outcome::Ended(Ended::Finished),
            Outcome::Ended(Ended::Quiet),
            Outcome::Missed(Miss::Ended),
            Outcome::Failed("yt-dlp is missing".into()),
        ] {
            assert_eq!(
                conclusion(&outcome, true, 0, 0, Context::Anonymous),
                (Ending::Cancelled, Concluded::Cancelled),
                "{outcome:?}"
            );
        }
        let (ending, _) = conclusion(
            &Outcome::Ended(Ended::Quiet),
            true,
            1,
            0,
            Context::Anonymous,
        );
        assert!(matches!(ending, Ending::Recorded { failed: false, .. }));
        // The person asked for it, even before the recorder took the ask.
        assert_eq!(
            concluded(&Outcome::Ended(Ended::Finished), 0, 0),
            (Ending::Cancelled, Concluded::Cancelled)
        );
    }

    #[test]
    fn a_stream_listed_live_is_probed_soon_after_an_unsettled_end_or_a_press() {
        let job = job(Some(at(0)));
        let next = |verdict, asked| {
            let watch = Watch {
                last: Some(at(5)),
                verdict: Some(verdict),
                asked,
                ..Watch::default()
            };
            plan(&job, Some(&Broadcast::Live), None, false, &watch, at(5))
        };
        let soon = Plan::Probe(at(5) + SignedDuration::from_secs(30));
        assert_eq!(next(LiveVerdict::Ended, None), soon);
        assert_eq!(next(LiveVerdict::Network, Some(at(6))), soon);
        assert_eq!(next(LiveVerdict::Network, Some(at(4))), Plan::Probe(at(7)));
    }

    #[test]
    fn the_first_signed_in_probe_follows_the_sign_in_page_at_once_and_later_ones_the_cadence() {
        let job = job(Some(at(0)));
        // What the recorder knows once a probe at minute 5, sent as `sent` had it, got the page.
        let asked_to_sign_in = |sent: &Watch, session| {
            let page = Status::Unknown(live::Unknown::SignIn);
            let signed_in = signs_in(&page, sent.signed_in, session);
            let mut watch = sent.clone();
            watch.probed(sent, at(5), LiveVerdict::from(&page), signed_in);
            watch
        };
        let next = |watch: &Watch| plan(&job, Some(&Broadcast::Live), None, false, watch, at(5));
        let cadence = Plan::Probe(at(7));
        for last in [None, Some(at(3))] {
            let anonymous = Watch {
                last,
                ..Watch::default()
            };
            let signs_in = asked_to_sign_in(&anonymous, true);
            assert!(signs_in.signed_in);
            let due = next(&signs_in);
            assert!(matches!(due, Plan::Probe(due) if due <= at(5)), "{due:?}");
            // Signed in without the membership.
            assert_eq!(next(&asked_to_sign_in(&signs_in, true)), cadence);
            // Nobody is signed in.
            assert_eq!(next(&asked_to_sign_in(&anonymous, false)), cadence);
        }
    }

    #[test]
    fn only_a_live_probe_starts_a_recording_and_an_unsettled_end_needs_two_probes() {
        let airing = Airing::default();
        assert_eq!(
            after(&Status::Live(airing.clone()), None),
            After::Record(airing)
        );
        let ended = Status::Ended {
            replay: Replay::None,
            started: None,
        };
        assert_eq!(after(&ended, None), After::Again);
        for before in [LiveVerdict::Ended, LiveVerdict::PostLive] {
            assert_eq!(
                after(&ended, Some(before)),
                After::End(Ended::Stream(Replay::None))
            );
        }
        // A replay settles it, and so does a page that went away.
        for replay in [Replay::PostLive, Replay::Processed] {
            let ended = Status::Ended {
                replay,
                started: None,
            };
            assert_eq!(after(&ended, None), After::End(Ended::Stream(replay)));
        }
        assert_eq!(
            after(&Status::Gone { private: true }, None),
            After::End(Ended::Gone { private: true })
        );
        assert_eq!(after(&Status::Station, None), After::End(Ended::Station));
        let sign_in = Status::Unknown(live::Unknown::SignIn);
        assert_eq!(after(&sign_in, None), After::Again);
        assert!(signs_in(&sign_in, false, true));
        assert!(!signs_in(&sign_in, false, false));
    }

    #[test]
    fn a_station_shows_no_missed_recording_and_keeps_what_was_received() {
        let station = Outcome::Ended(Ended::Station);
        assert_eq!(
            concluded(&station, 0, 0),
            (Ending::Station, Concluded::Cancelled)
        );
        let (ending, shown) = concluded(&station, 1, 0);
        assert!(matches!(ending, Ending::Recorded { failed: false, .. }));
        assert_eq!(shown, Concluded::Ended(RecordingEnd::Station));
    }

    #[test]
    fn a_stream_that_ended_with_nothing_received_says_why() {
        for (ended, miss, detail) in [
            (Ended::Stream(Replay::PostLive), Miss::PostLive, "post_live"),
            (Ended::Stream(Replay::Processed), Miss::Ended, "ended"),
            (Ended::Gone { private: true }, Miss::Private, "private"),
            (Ended::Quiet, Miss::Ended, "quiet"),
        ] {
            let (ending, said) = concluded(&Outcome::Ended(ended), 0, 0);
            assert_eq!(said, Concluded::Missed(miss));
            let Ending::Missed {
                detail: why, over, ..
            } = ending
            else {
                panic!("{ending:?}");
            };
            assert_eq!(why, detail);
            // Only a page that says so outranks an older listing.
            assert_eq!(over.is_none(), ended == Ended::Quiet);
        }
    }
}
