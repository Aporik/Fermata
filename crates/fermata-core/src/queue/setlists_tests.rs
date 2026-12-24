use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::*;
use crate::archive::music::Setlist;
use crate::archive::{Channel, Item, Published, SourceId};
use crate::discovery::{Listing, Sighting};
use crate::queue::{Origin, enqueue};
use crate::youtube::catalog::Broadcast;
use crate::youtube::download::Quality;

fn end() -> Timestamp {
    "2026-12-17T12:00:00Z".parse().unwrap()
}

fn after(minutes: i64) -> Timestamp {
    end() + SignedDuration::from_mins(minutes)
}

fn item() -> ItemId {
    "00000000-0000-4000-8000-000000000001".parse().unwrap()
}

#[derive(Default)]
struct Fake {
    signed_in: AtomicBool,
    session: AtomicU64,
}

impl Account for Fake {
    fn signed_in(&self) -> bool {
        self.signed_in.load(Ordering::Relaxed)
    }

    fn session(&self) -> u64 {
        self.session.load(Ordering::Relaxed)
    }

    fn sign_in(&self) -> Option<u64> {
        self.signed_in().then(|| self.session())
    }
}

struct Checks {
    workspace: Mutex<Workspace>,
    anonymous: Mutex<Backoff>,
    signed_in: Mutex<Backoff>,
    account: Fake,
    /// Each run's start, first collection, and context.
    ran: Vec<(Timestamp, bool, Context)>,
    _dir: tempfile::TempDir,
}

impl Checks {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            workspace: Mutex::new(Workspace::open(dir.path().join("workspace.db")).unwrap()),
            anonymous: Mutex::default(),
            signed_in: Mutex::default(),
            account: Fake::default(),
            ran: Vec::new(),
            _dir: dir,
        }
    }

    /// The tag is on, and the broadcast `airing` or ended at `ended`, as sync saw it at `now`.
    fn see(&self, airing: bool, ended: Option<Timestamp>, on: bool, now: Timestamp) {
        let mut workspace = lock(&self.workspace);
        let existing = workspace.setlist_check(item()).unwrap();
        let seen = Seen {
            airing,
            recorded: ended,
        };
        let look = |_: &Workspace| Ok(seen);
        let listed_end = |_: &Workspace| unreachable!("the end is known");
        let existing = existing.as_ref();
        observe(&mut workspace, item(), existing, on, look, listed_end, now).unwrap();
    }

    fn check(&self) -> Check {
        lock(&self.workspace)
            .setlist_check(item())
            .unwrap()
            .unwrap()
    }

    fn next(&self) -> Option<Timestamp> {
        self.check().next(true)
    }

    fn run(&mut self, now: Timestamp, automatic: bool, outcome: Outcome) -> Next {
        let mut ran = None;
        let next = run_next(
            &self.workspace,
            &self.anonymous,
            &self.signed_in,
            &self.account,
            automatic,
            || now,
            |_, first, context| {
                ran = Some((now, first, context));
                (outcome, context)
            },
        )
        .unwrap();
        self.ran.extend(ran);
        next
    }
}

const DONE: Outcome = Outcome::Done { high: false };
const HIGH: Outcome = Outcome::Done { high: true };

#[test]
fn checks_follow_the_end_and_combine_after_downtime() {
    let mut checks = Checks::new();
    checks.see(true, None, true, after(-60));
    assert_eq!(checks.next(), None, "nothing runs while it airs");
    checks.see(false, None, true, after(0));
    assert_eq!(
        checks.check().due,
        POINTS.map(|point| end() + point).to_vec()
    );
    // The app was off from +20 minutes to +5 hours.
    assert!(matches!(checks.run(after(10), true, DONE), Next::Ran(_)));
    assert!(matches!(checks.run(after(300), true, DONE), Next::Ran(_)));
    assert_eq!(checks.ran.len(), 2, "one check for every point missed");
    assert_eq!(checks.next(), Some(after(600)));
    assert_eq!(checks.run(after(301), true, DONE), Next::At(after(600)));
}

#[test]
fn a_high_result_ends_the_schedule_only_from_an_hour() {
    let mut checks = Checks::new();
    checks.see(false, Some(end()), true, after(5));
    checks.run(after(10), true, DONE);
    checks.run(after(30), true, HIGH);
    assert_eq!(checks.next(), Some(after(60)));
    checks.run(after(60), true, HIGH);
    assert_eq!(checks.next(), None);
    assert!(checks.check().due.is_empty());
    let firsts: Vec<bool> = checks.ran.iter().map(|(_, first, _)| *first).collect();
    assert_eq!(firsts, [true, false, false]);
}

#[test]
fn a_late_discovery_gets_one_check() {
    let mut checks = Checks::new();
    checks.see(false, Some(end()), true, after(3 * 24 * 60));
    assert_eq!(checks.check().due, [after(3 * 24 * 60)]);
    checks.run(after(3 * 24 * 60), true, DONE);
    assert_eq!(checks.next(), None);
    // Seen again later, it gets nothing more.
    checks.see(false, Some(end()), true, after(4 * 24 * 60));
    assert_eq!(checks.next(), None);
}

#[test]
fn a_tag_change_during_capture_holds_and_resumes_checks() {
    let mut checks = Checks::new();
    checks.see(true, None, true, after(-90));
    checks.see(true, None, false, after(-30));
    checks.see(false, Some(end()), false, after(1));
    assert_eq!(checks.next(), None, "the tag is off");
    assert_eq!(checks.run(after(40), true, DONE), Next::Idle);
    // Turned on again at +2.5 hours, the missed checks run as one.
    checks.see(false, Some(end()), true, after(150));
    checks.run(after(150), true, DONE);
    assert_eq!(checks.ran.len(), 1);
    assert_eq!(checks.next(), Some(after(600)));
}

#[test]
fn a_check_by_hand_runs_now_without_automation_and_consumes_due_checks() {
    let mut checks = Checks::new();
    checks.see(false, Some(end()), true, after(5));
    assert_eq!(checks.run(after(40), false, DONE), Next::Idle);
    refresh(&mut lock(&checks.workspace), item(), after(45)).unwrap();
    assert!(matches!(checks.run(after(45), false, DONE), Next::Ran(_)));
    assert_eq!(checks.check().manual, None);
    assert_eq!(checks.next(), Some(after(60)));
    // A check by hand of a broadcast without a schedule.
    let mut fresh = Checks::new();
    refresh(&mut lock(&fresh.workspace), item(), after(0)).unwrap();
    assert!(matches!(fresh.run(after(0), false, DONE), Next::Ran(_)));
    assert_eq!(fresh.ran, [(after(0), true, Context::Anonymous)]);
    // Tagged later, it follows the end like any other broadcast.
    fresh.see(false, Some(end()), true, after(5));
    assert_eq!(fresh.next(), Some(after(10)));
    // A listing that shows it live again never restarts the schedule.
    fresh.see(true, None, true, after(6));
    fresh.see(false, None, true, after(7));
    assert_eq!(fresh.check().due.len(), POINTS.len());
    assert_eq!(fresh.next(), Some(after(10)));
}

#[test]
fn a_failed_check_by_hand_retries_without_automation() {
    let mut checks = Checks::new();
    checks.see(false, Some(end()), false, after(5));
    refresh(&mut lock(&checks.workspace), item(), after(20)).unwrap();
    let network = Outcome::Failed(Failed::Network("reset".into()));
    checks.run(after(20), false, network);
    let at = checks.check().next(false).unwrap();
    assert!(at > after(20));
    assert_eq!(checks.run(after(21), false, DONE), Next::At(at));
    checks.run(at, false, DONE);
    assert_eq!(checks.check().manual, None);
    assert_eq!(checks.check().next(false), None);
    // A new request runs now instead of waiting for a pending retry.
    refresh(&mut lock(&checks.workspace), item(), at).unwrap();
    checks.run(at, false, Outcome::Failed(Failed::Network("reset".into())));
    let again = at + SignedDuration::from_secs(1);
    assert!(checks.check().next(false).unwrap() > again);
    refresh(&mut lock(&checks.workspace), item(), again).unwrap();
    assert_eq!(checks.check().next(false), Some(again));
}

#[test]
fn failures_retry_under_the_retries_row_and_a_success_clears_them() {
    let mut checks = Checks::new();
    checks.see(false, Some(end()), true, after(5));
    let network = Outcome::Failed(Failed::Network("reset".into()));
    checks.run(after(10), true, network.clone());
    let retry = checks.check().retry;
    let at = retry.at.unwrap();
    assert!(at >= after(14) && at <= after(16), "{at}");
    assert_eq!(retry.attempts, 1);
    // The due point at +30 minutes waits behind the retry.
    checks.run(at, true, DONE);
    let check = checks.check();
    assert_eq!((check.retry.attempts, check.retry.at), (0, None));
    assert_eq!(check.due[0], after(30));
    // Unavailable retries at 1, 24 and 72 hours, then the schedule ends.
    checks.run(after(30), true, Outcome::Failed(Failed::Unavailable));
    assert_eq!(checks.next(), Some(after(90)));
    checks.run(after(90), true, Outcome::Failed(Failed::Unavailable));
    checks.run(
        after(30 + 24 * 60),
        true,
        Outcome::Failed(Failed::Unavailable),
    );
    checks.run(
        after(30 + 72 * 60),
        true,
        Outcome::Failed(Failed::Unavailable),
    );
    let check = checks.check();
    assert!(check.retry.ended && check.due.is_empty());
    assert_eq!(checks.next(), None);
    // A check by hand starts a new round.
    refresh(&mut lock(&checks.workspace), item(), after(5000)).unwrap();
    assert!(!checks.check().retry.ended);
    assert_eq!(checks.next(), Some(after(5000)));
}

#[test]
fn a_limit_spends_nothing_and_waits_for_its_backoff() {
    let mut checks = Checks::new();
    checks.see(false, Some(end()), true, after(5));
    checks.run(after(10), true, Outcome::Failed(Failed::Limited(Some(429))));
    // The pacer backed the context off as the request failed.
    lock(&checks.anonymous).throttled(after(10));
    assert_eq!(checks.check().retry.attempts, 0);
    assert_eq!(checks.run(after(11), true, DONE), Next::At(after(25)));
    assert!(matches!(checks.run(after(25), true, DONE), Next::Ran(_)));
}

#[test]
fn a_sign_in_blocks_until_the_account_changes_then_starts_signed_in() {
    let mut checks = Checks::new();
    checks.see(false, Some(end()), true, after(5));
    checks.run(after(10), true, Outcome::Failed(Failed::SignInRequired));
    assert_eq!(checks.next(), None);
    assert_eq!(checks.check().retry.attempts, 0);
    checks.account.signed_in.store(true, Ordering::Relaxed);
    checks.account.session.store(1, Ordering::Relaxed);
    account_changed(&mut lock(&checks.workspace), &checks.account, after(20)).unwrap();
    assert_eq!(checks.next(), Some(after(20)));
    // The check found the account was needed and ended signed in.
    run_next(
        &checks.workspace,
        &checks.anonymous,
        &checks.signed_in,
        &checks.account,
        true,
        || after(20),
        |_, _, _| (DONE, Context::SignedIn),
    )
    .unwrap();
    checks.run(after(30), true, DONE);
    assert_eq!(checks.ran.last().unwrap().2, Context::SignedIn);
}

#[test]
fn a_check_by_hand_reports_where_it_stands() {
    let mut checks = Checks::new();
    refresh(&mut lock(&checks.workspace), item(), after(20)).unwrap();
    assert_eq!(checks.check().manual_state(), Manual::Waiting);
    checks.run(
        after(20),
        false,
        Outcome::Failed(Failed::Network("reset".into())),
    );
    let failed = Manual::Failed {
        failure: Failure::Other,
        retrying: true,
    };
    assert_eq!(checks.check().manual_state(), failed);
    // Asked again, it waits without the earlier failure, and a success leaves nothing to show.
    refresh(&mut lock(&checks.workspace), item(), after(21)).unwrap();
    assert_eq!(checks.check().manual_state(), Manual::Waiting);
    checks.run(after(21), false, DONE);
    assert_eq!(checks.check().manual_state(), Manual::Idle);
    // A round that cannot go on shows its failure until the next request.
    refresh(&mut lock(&checks.workspace), item(), after(22)).unwrap();
    checks.run(after(22), false, Outcome::Unsupported);
    let ended = Manual::Failed {
        failure: Failure::Unsupported,
        retrying: false,
    };
    assert_eq!(checks.check().manual_state(), ended);
    refresh(&mut lock(&checks.workspace), item(), after(23)).unwrap();
    assert_eq!(checks.check().manual_state(), Manual::Waiting);
    // A check waiting for a sign-in keeps saying so.
    checks.run(after(23), false, Outcome::Failed(Failed::SignInRequired));
    refresh(&mut lock(&checks.workspace), item(), after(24)).unwrap();
    let blocked = Manual::Failed {
        failure: Failure::SignInRequired,
        retrying: true,
    };
    assert_eq!(checks.check().manual_state(), blocked);
}

#[test]
fn a_check_by_hand_asked_during_an_attempt_runs_next_whatever_it_left() {
    for outcome in [
        Outcome::Failed(Failed::Network("reset".into())),
        Outcome::Interrupted,
        DONE,
    ] {
        let checks = Checks::new();
        checks.see(false, Some(end()), true, after(5));
        // The attempt at +10 spent the round, so its failure would end it.
        let spent = Check {
            retry: Retry {
                attempts: 100,
                first_failure: Some(after(-1000)),
                ..Retry::default()
            },
            ..checks.check()
        };
        lock(&checks.workspace).put_setlist_check(&spent).unwrap();
        run_next(
            &checks.workspace,
            &checks.anonymous,
            &checks.signed_in,
            &checks.account,
            true,
            || after(10),
            |_, _, context| {
                refresh(&mut lock(&checks.workspace), item(), after(11)).unwrap();
                (outcome.clone(), context)
            },
        )
        .unwrap();
        let check = checks.check();
        assert_eq!(check.manual_state(), Manual::Waiting, "{outcome:?}");
        assert_eq!(check.next(false), Some(after(11)), "{outcome:?}");
        assert!(!check.retry.ended, "{outcome:?}");
    }
}

/// An Archive with one channel whose Live tab lists `video`.
struct Library {
    archive: Archive,
    workspace: Workspace,
    channel: Channel,
    _dir: tempfile::TempDir,
}

impl Library {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let channel = Channel::new("Channel", vec![SourceId::youtube("UCchannel")]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            archive,
            workspace,
            channel,
            _dir: dir,
        }
    }

    fn add(&mut self, title: &str, video: &str, live: bool) -> ItemId {
        let mut item = Item::new(title, Some(SourceId::youtube(video)));
        item.published = Some(Published::Exact { at: after(-120) });
        item.duration = Some(3600);
        let _ = self
            .archive
            .create_item(self.channel.id(), &item, None, &[], &mut self.workspace)
            .unwrap();
        if live {
            let _ = self
                .archive
                .update_channel(self.channel.id(), &mut self.workspace, |channel| {
                    let mut videos: Vec<String> = channel
                        .orders()
                        .iter()
                        .flat_map(|order| order.videos.clone())
                        .collect();
                    videos.push(video.into());
                    channel.set_order(SourceId::youtube("UCchannel"), Tab::Live, videos);
                })
                .unwrap();
        }
        item.id()
    }

    fn sight(&mut self, item: ItemId, scanned: bool, broadcast: Option<Broadcast>) {
        let listing = Listing {
            channel: self.channel.id(),
            subscribed: after(-24 * 60),
            scanned,
        };
        let sighting = Sighting {
            published: None,
            broadcast: Some(broadcast),
            seen: after(0),
        };
        self.workspace
            .record_discovery(&listing, item, &sighting)
            .unwrap();
    }

    fn sync(&mut self, now: Timestamp) -> HashMap<ItemId, Check> {
        sync(&self.archive, &mut self.workspace, now).unwrap();
        (self.workspace.setlist_checks().unwrap().into_iter())
            .map(|check| (check.item, check))
            .collect()
    }
}

#[test]
fn sync_checks_new_tagged_broadcasts_only() {
    let mut library = Library::new();
    let live = library.add("【歌枠】Live", "live0000001", true);
    let upload = library.add("【歌枠】Upload", "upload00001", false);
    let baseline = library.add("Karaoke", "baseline001", true);
    let chat = library.add("Chatting", "chatting001", true);
    library.sight(live, true, Some(Broadcast::Live));
    library.sight(upload, true, None);
    library.sight(baseline, false, None);
    library.sight(chat, true, Some(Broadcast::Live));
    let checks = library.sync(after(-30));
    assert_eq!(checks.keys().copied().collect::<Vec<_>>(), [live]);
    assert!(checks[&live].airing && checks[&live].due.is_empty());
    // The stream leaves Live, and the person turns the tag on for the baseline broadcast.
    library.sight(live, true, None);
    let mut draft = Setlist::new(baseline);
    draft.singing = Some(true);
    let _ = library
        .archive
        .save_setlist(draft, after(1), &mut library.workspace)
        .unwrap();
    let checks = library.sync(after(2));
    assert_eq!(checks[&live].due[0], after(12));
    assert!(checks[&live].on);
    // Its listing implies an end at -60 minutes, so the missed points run as one.
    assert_eq!(checks[&baseline].ended, Some(after(-60)));
    assert_eq!(checks[&baseline].due[..2], [after(2), after(60)]);
    assert!(!checks.contains_key(&upload) && !checks.contains_key(&chat));
    // Turning the tag off holds automatic checks and keeps the record.
    let mut draft = library.archive.catalog().music.setlists[&baseline].clone();
    draft.singing = Some(false);
    let _ = library
        .archive
        .save_setlist(draft, after(3), &mut library.workspace)
        .unwrap();
    let checks = library.sync(after(4));
    assert!(!checks[&baseline].on);
    assert_eq!(checks[&baseline].next(true), None);
}

#[test]
fn a_broadcast_found_after_its_end_goes_by_its_scheduled_start() {
    let mut library = Library::new();
    // Published at -120 minutes, and an hour long.
    let live = library.add("【歌枠】Live", "live0000001", true);
    library.sight(live, true, Some(Broadcast::Live));
    library.sight(live, true, None);
    library.workspace.note_schedule(live, after(-90)).unwrap();
    assert_eq!(library.sync(after(2))[&live].ended, Some(after(-30)));
}

#[test]
fn a_sync_that_fails_records_no_check() {
    let mut library = Library::new();
    let items = ["live0000001", "live0000002", "live0000003"]
        .map(|video| library.add("【歌枠】Live", video, true));
    for item in items {
        library.sight(item, true, Some(Broadcast::Live));
    }
    // Items sync in the order of their IDs, so the others get their checks first.
    let last = items.iter().max().unwrap();
    let db = rusqlite::Connection::open(library._dir.path().join("workspace.db")).unwrap();
    let damage = "UPDATE discoveries SET broadcast = ?2 WHERE item = ?1";
    db.execute(damage, [&last.to_string(), "damaged"]).unwrap();
    sync(&library.archive, &mut library.workspace, after(0)).unwrap_err();
    assert_eq!(library.workspace.setlist_checks().unwrap(), []);

    db.execute(damage, rusqlite::params![last.to_string(), None::<String>])
        .unwrap();
    assert_eq!(library.sync(after(0)).len(), 3);
}

#[test]
fn a_running_recording_holds_checks_after_the_stream_leaves_live() {
    use crate::live::jobs;
    let mut library = Library::new();
    let live = library.add("【歌枠】Live", "live0000001", true);
    library.sight(live, true, Some(Broadcast::Live));
    let (quality, origin) = (Quality::Best, Origin::User);
    let workspace = &mut library.workspace;
    enqueue(
        workspace,
        live,
        Purpose::Record,
        quality,
        origin,
        after(-60),
    )
    .unwrap();
    jobs::running(workspace, live).unwrap();
    library.sync(after(-30));
    library.sight(live, true, None);
    assert!(library.sync(after(0))[&live].airing);
    // It received nothing, so no promotion follows and the checks go by its end.
    let missed = jobs::Ending::Missed {
        detail: "ended".into(),
        context: Context::Anonymous,
        over: None,
    };
    jobs::end(
        &library.archive,
        &mut library.workspace,
        live,
        missed,
        after(2),
    )
    .unwrap();
    assert_eq!(library.sync(after(2))[&live].due[0], after(12));
}

#[test]
fn the_tag_edit_starts_and_stops_automatic_checks() {
    let mut library = Library::new();
    let plain = library.add("Chatting", "chatting001", true);
    let titled = library.add("【歌枠】Live", "titled00001", true);
    library.sight(plain, true, Some(Broadcast::Live));
    library.sight(titled, true, Some(Broadcast::Live));
    let checks = library.sync(after(-30));
    assert!(!checks.contains_key(&plain) && checks[&titled].on);
    // Both streams leave Live, and the person tags them against their titles.
    library.sight(plain, true, None);
    library.sight(titled, true, None);
    let users = crate::music::UserSongs::new([]);
    for (item, on) in [(plain, true), (titled, false)] {
        let catalog = library.archive.catalog();
        let record = &catalog.items[&item].record;
        let draft = crate::music::apply(
            record,
            None,
            catalog.music.setlists.get(&item),
            &users,
            crate::music::Edit::Singing { on },
            &crate::music::tracks::Bar::clock(crate::music::On::Item),
        )
        .unwrap();
        let _ = library
            .archive
            .save_setlist(draft, after(1), &mut library.workspace)
            .unwrap();
    }
    let checks = library.sync(after(2));
    assert!(checks[&plain].on && checks[&plain].scheduled);
    assert_eq!(checks[&plain].next(true), Some(after(2)));
    assert!(!checks[&titled].on);
    assert_eq!(checks[&titled].next(true), None);
}
