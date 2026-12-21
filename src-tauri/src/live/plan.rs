//! What the supervisor does about a `record` job that no recording holds, and how a job ends.

use fermata_core::diagnostics::{LiveVerdict, RecordingEnd};
use fermata_core::live::jobs::Ending;
use fermata_core::live::{self, Airing, Status, jobs, watch};
use fermata_core::queue::{Context, Job};
use fermata_core::youtube::catalog::Broadcast;
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;

/// What this run knows about the stream of one waiting job.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Watch {
    /// The last probe.
    pub last: Option<Timestamp>,
    /// What the last probe said.
    pub verdict: Option<LiveVerdict>,
    /// When this run found parts that an earlier one left, which opens a window of probes.
    pub found: Option<Timestamp>,
    /// When this run first saw the Live tab not list the stream, which opens a window too.
    pub left: Option<Timestamp>,
    /// When a save found the stream live, which opens a window too, whatever the listings show.
    pub airs: Option<Timestamp>,
    /// Probes sign in, after an anonymous one asked for a sign-in.
    pub signed_in: bool,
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

/// How a `record` job ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The capture ended this way.
    Ended(RecordingEnd),
    /// The capture broke, saying why.
    Failed(String),
    /// The stream was never recorded.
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
    let ended = |how: RecordingEnd, failed: bool, detail: String| {
        (Ending::Recorded { detail, failed }, Concluded::Ended(how))
    };
    match outcome {
        Outcome::Failed(why) => ended(RecordingEnd::Failed, true, format!("failed: {why}")),
        Outcome::Ended(how) if recorded => ended(*how, failed, how.name().to_owned()),
        Outcome::Missed(miss) if recorded => {
            ended(RecordingEnd::Ended, failed, miss.name().to_owned())
        }
        Outcome::Finished if recorded => {
            ended(RecordingEnd::Finished, failed, "finished".to_owned())
        }
        Outcome::Finished | Outcome::Ended(RecordingEnd::Finished) => {
            (Ending::Cancelled, Concluded::Cancelled)
        }
        Outcome::Ended(how) => (
            Ending::Missed {
                detail: how.name().to_owned(),
                context,
            },
            Concluded::Missed(Miss::Ended),
        ),
        Outcome::Missed(miss) => (
            Ending::Missed {
                detail: miss.name().to_owned(),
                context,
            },
            Concluded::Missed(*miss),
        ),
    }
}

/// What the window shows for a finished job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Concluded {
    Ended(RecordingEnd),
    Missed(Miss),
    Cancelled,
}

/// When to probe the stream of `job`, given what its channel's Live tab shows and whether
/// parts of an earlier run wait in its item folder.
pub fn plan(
    job: &Job,
    broadcast: Option<&Broadcast>,
    parts: bool,
    watch: &Watch,
    now: Timestamp,
) -> Plan {
    if parts {
        let opens = watch.found.unwrap_or(now);
        return watch::next(opens, watch.last).map_or(Plan::Finish, Plan::Probe);
    }
    if let Some(at) = watch.airs.and_then(|airs| watch::next(airs, watch.last)) {
        return Plan::Probe(at);
    }
    let scheduled = match broadcast {
        Some(Broadcast::Upcoming { scheduled }) => *scheduled,
        _ => None,
    };
    let from = job.ready_from.max(scheduled).unwrap_or(now);
    if from + jobs::WAIT <= now {
        return Plan::Miss(Miss::NeverAired);
    }
    match broadcast {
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
    Finish,
    Miss(Miss),
    /// Probe again on the cadence.
    Again,
}

/// What a probe of a waiting job's stream leads to. `before` is what the previous probe said.
/// An ended stream counts only once two probes in a row say so, since YouTube has shown an
/// ended page for a stream that went on.
pub fn after(status: &Status, before: Option<LiveVerdict>, parts: bool) -> After {
    let ended_before = matches!(before, Some(LiveVerdict::Ended | LiveVerdict::PostLive));
    match status {
        Status::Live(airing) => After::Record(airing.clone()),
        Status::Gone { .. } if parts => After::Finish,
        Status::Ended { .. } if parts && ended_before => After::Finish,
        Status::Gone { private: true } => After::Miss(Miss::Private),
        Status::Gone { private: false } => After::Miss(Miss::Deleted),
        Status::Ended { post_live } if ended_before => After::Miss(if *post_live {
            Miss::PostLive
        } else {
            Miss::Ended
        }),
        Status::Ended { .. } | Status::Upcoming { .. } | Status::Unknown(_) => After::Again,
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
            plan(&job, Some(&upcoming), false, &watch, at(0)),
            Plan::Probe(at(58))
        );
        let probed = Watch {
            last: Some(at(58)),
            ..Watch::default()
        };
        assert_eq!(
            plan(&job, Some(&upcoming), false, &probed, at(58)),
            Plan::Probe(at(58) + SignedDuration::from_secs(30))
        );
        // An hour past its start, only the Live tab can tell.
        let late = Watch {
            last: Some(at(122)),
            ..Watch::default()
        };
        assert_eq!(
            plan(&job, Some(&upcoming), false, &late, at(122)),
            Plan::Wait
        );
        assert_eq!(
            plan(&job, Some(&Broadcast::Live), false, &late, at(123)),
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
            plan(&job, Some(&upcoming), false, &watch, at(9 * 24 * 60)),
            Plan::Probe(at(10 * 24 * 60 - 2))
        );
        let gone = Broadcast::Upcoming { scheduled: None };
        assert_eq!(
            plan(&job, Some(&gone), false, &watch, at(7 * 24 * 60)),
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
            plan(&job, None, true, &found, at(100)),
            Plan::Probe(at(100))
        );
        let closed = Watch {
            last: Some(at(162)),
            ..found
        };
        assert_eq!(plan(&job, None, true, &closed, at(162)), Plan::Finish);
    }

    #[test]
    fn a_stream_that_left_the_live_tab_is_probed_until_its_window_closes() {
        let job = job(Some(at(0)));
        let left = Watch {
            left: Some(at(5)),
            ..Watch::default()
        };
        assert_eq!(plan(&job, None, false, &left, at(5)), Plan::Probe(at(5)));
        // A probe that could not tell leaves the next one on the cadence.
        let unknown = Watch {
            last: Some(at(5)),
            verdict: Some(LiveVerdict::Network),
            ..left
        };
        assert_eq!(
            plan(&job, None, false, &unknown, at(5)),
            Plan::Probe(at(5) + SignedDuration::from_secs(30))
        );
        let closed = Watch {
            last: Some(at(66)),
            ..unknown
        };
        assert_eq!(
            plan(&job, None, false, &closed, at(66)),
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
                plan(&job, broadcast.as_ref(), false, &airs, at(week)),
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
            plan(&job, None, false, &closed, at(week + 62)),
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
                    failed: true
                },
                Concluded::Ended(RecordingEnd::Failed)
            )
        );
        let ended = concluded(&Outcome::Ended(RecordingEnd::Private), 2, 1);
        assert_eq!(
            ended,
            (
                Ending::Recorded {
                    detail: "private".into(),
                    failed: true
                },
                Concluded::Ended(RecordingEnd::Private)
            )
        );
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
                },
                Concluded::Missed(Miss::NeverAired)
            )
        );
    }

    #[test]
    fn a_recording_that_the_person_ended_with_nothing_received_is_cancelled_however_it_ended() {
        for outcome in [
            Outcome::Ended(RecordingEnd::Finished),
            Outcome::Ended(RecordingEnd::Quiet),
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
            &Outcome::Ended(RecordingEnd::Quiet),
            true,
            1,
            0,
            Context::Anonymous,
        );
        assert!(matches!(ending, Ending::Recorded { failed: false, .. }));
        // The person asked for it, even before the recorder took the ask.
        assert_eq!(
            concluded(&Outcome::Ended(RecordingEnd::Finished), 0, 0),
            (Ending::Cancelled, Concluded::Cancelled)
        );
    }

    #[test]
    fn only_a_live_probe_starts_a_recording_and_an_end_needs_two_probes() {
        let airing = Airing::default();
        assert_eq!(
            after(&Status::Live(airing.clone()), None, false),
            After::Record(airing)
        );
        let ended = Status::Ended { post_live: true };
        assert_eq!(after(&ended, None, false), After::Again);
        assert_eq!(
            after(&ended, Some(LiveVerdict::PostLive), false),
            After::Miss(Miss::PostLive)
        );
        assert_eq!(after(&ended, Some(LiveVerdict::Ended), true), After::Finish);
        assert_eq!(
            after(&Status::Gone { private: true }, None, false),
            After::Miss(Miss::Private)
        );
        assert_eq!(
            after(&Status::Gone { private: true }, None, true),
            After::Finish
        );
        let sign_in = Status::Unknown(live::Unknown::SignIn);
        assert_eq!(after(&sign_in, None, false), After::Again);
        assert!(signs_in(&sign_in, false, true));
        assert!(!signs_in(&sign_in, false, false));
    }
}
