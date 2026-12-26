use std::sync::{Mutex, MutexGuard};

use jiff::SignedDuration;

use super::*;
use crate::archive::{Published, UserWork};
use crate::channels;
use crate::discovery::{Listing, Sighting};
use crate::queue::{Next, NoAccount, Outcome};
use crate::youtube::Backoff;
use crate::youtube::catalog::Broadcast;

const SOURCE: &str = "UCfakefakefakefakefake00";

fn start() -> Timestamp {
    "2030-01-01T00:00:00Z".parse().unwrap()
}

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    channel: ChannelId,
    /// Last, so the files inside close before it goes.
    dir: tempfile::TempDir,
}

impl Fixture {
    /// A channel subscribed at [`start`] with automation on.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = channels::register_youtube_channel(
            &mut archive,
            &mut workspace,
            SourceId::youtube(SOURCE),
            "Fake",
            start(),
        )
        .unwrap();
        workspace.set_automation(true).unwrap();
        Self {
            archive,
            workspace,
            channel,
            dir,
        }
    }

    /// An item of the channel titled `title`, listed under `tab` when it has one.
    fn item(&mut self, title: &str, tab: Option<Tab>) -> ItemId {
        let video = SourceId::youtube(title.replace(' ', "-"));
        let item = Item::new(title, Some(video.clone()));
        let _saved = self
            .archive
            .create_item(self.channel, &item, None, &[], &mut self.workspace)
            .unwrap();
        if let Some(tab) = tab {
            let _saved = self
                .archive
                .update_channel(self.channel, &mut self.workspace, |channel| {
                    let mut videos = channel.order(&SourceId::youtube(SOURCE), tab).to_vec();
                    videos.push(video.id.clone());
                    channel.set_order(SourceId::youtube(SOURCE), tab, videos);
                })
                .unwrap();
        }
        item.id()
    }

    /// Records a sighting that proves `item` new.
    fn discover(&mut self, item: ItemId) {
        let listing = Listing {
            channel: self.channel,
            subscribed: start(),
            scanned: true,
        };
        let sighting = Sighting {
            published: Some(Published::Exact {
                at: start() + SignedDuration::from_mins(1),
            }),
            broadcast: None,
            seen: start() + SignedDuration::from_mins(2),
        };
        self.workspace
            .record_discovery(&listing, item, &sighting)
            .unwrap();
    }

    fn rules(&mut self, rules: Vec<(Condition, Action)>) -> Vec<Rule> {
        let mut rules: Vec<Rule> = rules
            .into_iter()
            .map(|(condition, action)| Rule {
                id: RuleId(0),
                condition,
                action,
            })
            .collect();
        self.workspace.set_rules(self.channel, &mut rules).unwrap();
        rules
    }

    fn apply(&mut self) -> Vec<Job> {
        apply(&self.archive, &mut self.workspace, start()).unwrap()
    }

    /// Gives `item` a job for `purpose` that got to `state`.
    fn queue(&mut self, item: ItemId, purpose: Purpose, state: State) {
        let workspace = &mut self.workspace;
        let queued = queue::enqueue(
            workspace,
            item,
            purpose,
            Quality::Best,
            Origin::User,
            start(),
        );
        let mut job = queued.unwrap();
        job.state = state;
        workspace.put_job(&mut job).unwrap();
    }

    fn job(&self, item: ItemId) -> Option<Job> {
        self.workspace.job(item, Purpose::Media).unwrap()
    }
}

fn kinds(kinds: &[Tab]) -> Condition {
    Condition {
        kinds: kinds.iter().copied().map(Kind::from).collect(),
        ..Condition::default()
    }
}

fn words(words: &[&str]) -> Condition {
    Condition {
        words: words.iter().map(|word| (*word).to_owned()).collect(),
        ..Condition::default()
    }
}

#[test]
fn the_first_matching_rule_decides_each_new_item_once() {
    let mut fixture = Fixture::new();
    let rules = fixture.rules(vec![
        (kinds(&[Tab::Shorts]), Action::Skip),
        // Folding matches katakana and full-width text against hiragana.
        (words(&["うたわく"]), Action::Save(Quality::Audio)),
        (Condition::default(), Action::Save(Quality::Height(720))),
    ]);
    let short = fixture.item("ウタワク short", Some(Tab::Shorts));
    let karaoke = fixture.item("ＵＴＡ ウタワク", Some(Tab::Live));
    let talk = fixture.item("talk", Some(Tab::Videos));
    let unlisted = fixture.item("feed only", None);
    let old = fixture.item("old", Some(Tab::Videos));
    for item in [short, karaoke, talk, unlisted] {
        fixture.discover(item);
    }

    let queued = fixture.apply();
    assert_eq!(queued.len(), 2);
    assert_eq!(fixture.job(short), None);
    let karaoke_job = fixture.job(karaoke).unwrap();
    assert_eq!(
        (karaoke_job.origin, karaoke_job.quality),
        (Origin::Rule(rules[1].id), Quality::Audio)
    );
    let talk_job = fixture.job(talk).unwrap();
    assert_eq!(
        (talk_job.origin, talk_job.quality),
        (Origin::Rule(rules[2].id), Quality::Height(720))
    );
    // An item that no rule saw as new stays out.
    assert_eq!(fixture.job(old), None);
    // The first rule names a kind, and only the feed has listed this item.
    assert_eq!(fixture.job(unlisted), None);
    assert_eq!(fixture.workspace.pending_discoveries().unwrap(), [unlisted]);

    // A tab lists it as a Short later, and the first rule skips it.
    let _saved = fixture
        .archive
        .update_channel(fixture.channel, &mut fixture.workspace, |channel| {
            channel.set_order(
                SourceId::youtube(SOURCE),
                Tab::Shorts,
                vec!["ウタワク-short".into(), "feed-only".into()],
            );
        })
        .unwrap();
    assert_eq!(fixture.apply(), []);
    assert_eq!(fixture.job(unlisted), None);
    assert_eq!(fixture.workspace.pending_discoveries().unwrap(), []);

    // A decided item never runs again, even when the rules change.
    fixture.rules(vec![(Condition::default(), Action::Save(Quality::Best))]);
    fixture.discover(short);
    assert_eq!(fixture.apply(), []);
    assert_eq!(fixture.job(short), None);
}

#[test]
fn items_found_new_while_automation_is_off_never_queue() {
    let mut fixture = Fixture::new();
    fixture.rules(vec![(Condition::default(), Action::Save(Quality::Best))]);
    let waiting = fixture.item("waiting", None);
    fixture.discover(waiting);
    fixture.workspace.set_automation(false).unwrap();
    let off = fixture.item("off", None);
    fixture.discover(off);
    fixture.workspace.set_automation(true).unwrap();
    assert_eq!(fixture.apply(), []);
}

#[test]
fn a_restart_mid_batch_runs_each_remaining_item_once() {
    let mut fixture = Fixture::new();
    let items: Vec<ItemId> = (0..3)
        .map(|n| fixture.item(&format!("archive {n}"), Some(Tab::Videos)))
        .collect();
    let other = fixture.item("talk", Some(Tab::Videos));
    let earlier = fixture.item("archive earlier", Some(Tab::Videos));
    queue::enqueue(
        &mut fixture.workspace,
        earlier,
        Purpose::Media,
        Quality::Best,
        Origin::User,
        start(),
    )
    .unwrap();

    let condition = words(&["archive"]);
    let shown = preview(
        &fixture.archive,
        &fixture.workspace,
        fixture.channel,
        &condition,
    )
    .unwrap();
    assert_eq!(shown.matched.len(), 4);
    let (batch, _) = start_batch(
        &fixture.archive,
        &mut fixture.workspace,
        fixture.channel,
        condition.clone(),
        Quality::Audio,
        None,
        start(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(batch.items, shown.queueable);
    let mut queued = batch.items.clone();
    queued.sort();
    let mut expected = items.clone();
    expected.sort();
    assert_eq!(queued, expected);
    assert_eq!(fixture.job(other), None);

    let path = fixture.dir.path().join("workspace.db");
    let workspace = Mutex::new(fixture.workspace);
    let backoff = Mutex::new(Backoff::default());
    let mut ran = Vec::new();
    let mut run = |workspace: &Mutex<Workspace>, finish: bool| {
        let next = queue::run_next(
            workspace,
            &backoff,
            &backoff,
            &NoAccount,
            &[],
            start,
            |job| {
                ran.push(job.item);
                finish.then_some((Outcome::Done, queue::Context::Anonymous))
            },
        );
        match next.unwrap() {
            Next::Ran(job) | Next::Abandoned(job) => Some(job),
            Next::Recording { .. } | Next::At(_) | Next::Idle => None,
        }
    };
    // Saves by hand go first, even one queued after the batch.
    queue::enqueue(
        &mut lock(&workspace),
        other,
        Purpose::Media,
        Quality::Best,
        Origin::User,
        start(),
    )
    .unwrap();
    assert_eq!(run(&workspace, true).unwrap().item, earlier);
    assert_eq!(run(&workspace, true).unwrap().item, other);
    let first = run(&workspace, true).unwrap();
    assert_eq!(first.origin, Origin::Batch(batch.id));
    // The app quits during the second save.
    let interrupted = run(&workspace, false).unwrap();
    drop(workspace);

    let mut reopened = Workspace::open(&path).unwrap();
    queue::recover(&mut reopened, start()).unwrap();
    let workspace = Mutex::new(reopened);
    while run(&workspace, true).is_some() {}
    let workspace = workspace.into_inner().unwrap();
    let batch_runs: Vec<_> = ran
        .iter()
        .filter(|item| items.contains(item))
        .copied()
        .collect();
    assert_eq!(batch_runs.len(), 4, "{batch_runs:?}");
    assert_eq!(
        batch_runs
            .iter()
            .filter(|item| **item == interrupted.item)
            .count(),
        2
    );
    let progress = progress(&workspace, &workspace.batch(batch.id).unwrap().unwrap()).unwrap();
    assert_eq!(
        progress,
        Progress {
            done: 3,
            failed: 0,
            open: 0
        }
    );
    // The same batch again finds nothing left to queue.
    let again = preview(&fixture.archive, &workspace, fixture.channel, &condition).unwrap();
    assert_eq!(again.queueable, []);
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap()
}

#[test]
fn a_waiting_save_becomes_a_recording_once_a_live_tab_lists_it_airing() {
    let mut fixture = Fixture::new();
    let rules = fixture.rules(vec![(Condition::default(), Action::Save(Quality::Audio))]);
    // The feed lists the stream first, so nothing says it airs.
    let stream = fixture.item("surprise stream", None);
    let premiere = fixture.item("premiere", Some(Tab::Videos));
    for item in [stream, premiere] {
        fixture.discover(item);
    }
    fixture.apply();
    assert_eq!(fixture.job(stream).unwrap().state, State::Waiting);
    // A batch keeps its saves, so its progress and its stop button still find them.
    let batched = fixture.item("batched stream", None);
    queue::enqueue(
        &mut fixture.workspace,
        batched,
        Purpose::Media,
        Quality::Best,
        Origin::Batch(BatchId(1)),
        start(),
    )
    .unwrap();

    // The Live tab then lists it as upcoming, and a Videos tab lists the premiere the same way.
    let listing = Listing {
        channel: fixture.channel,
        subscribed: start(),
        scanned: true,
    };
    let upcoming = Sighting {
        published: None,
        broadcast: Some(Some(Broadcast::Upcoming { scheduled: None })),
        seen: start() + SignedDuration::from_mins(3),
    };
    // Automation was off when the batch's item was found, so no rule decides it.
    fixture.workspace.set_automation(false).unwrap();
    for item in [stream, premiere, batched] {
        fixture
            .workspace
            .record_discovery(&listing, item, &upcoming)
            .unwrap();
    }
    fixture.workspace.set_automation(true).unwrap();
    let _saved = fixture
        .archive
        .update_channel(fixture.channel, &mut fixture.workspace, |channel| {
            channel.set_order(
                SourceId::youtube(SOURCE),
                Tab::Live,
                vec!["surprise-stream".to_owned(), "batched-stream".to_owned()],
            );
        })
        .unwrap();
    let queued = fixture.apply();
    assert_eq!(fixture.job(stream), None);
    let record = fixture
        .workspace
        .job(stream, Purpose::Record)
        .unwrap()
        .unwrap();
    assert_eq!(
        (record.state, record.quality, record.origin),
        (State::Waiting, Quality::Audio, Origin::Rule(rules[0].id))
    );
    assert_eq!(queued, vec![record]);
    assert_eq!(fixture.job(premiere).unwrap().state, State::Waiting);
    assert_eq!(
        fixture.workspace.job(premiere, Purpose::Record).unwrap(),
        None
    );
    assert_eq!(fixture.job(batched).unwrap().state, State::Waiting);
}

#[test]
fn a_missed_recording_of_a_rule_stays_a_save_while_a_live_tab_still_lists_it() {
    let mut fixture = Fixture::new();
    let rules = fixture.rules(vec![(Condition::default(), Action::Save(Quality::Audio))]);
    let stream = fixture.item("missed stream", Some(Tab::Live));
    let listing = Listing {
        channel: fixture.channel,
        subscribed: start(),
        scanned: true,
    };
    let live = Sighting {
        published: None,
        broadcast: Some(Some(Broadcast::Live)),
        seen: start() + SignedDuration::from_mins(3),
    };
    (fixture.workspace)
        .record_discovery(&listing, stream, &live)
        .unwrap();
    assert_eq!(fixture.apply()[0].purpose, Purpose::Record);
    let ended = crate::live::jobs::Ending::Missed {
        detail: "ended".into(),
        context: queue::Context::Anonymous,
        over: None,
    };
    let (archive, workspace) = (&fixture.archive, &mut fixture.workspace);
    crate::live::jobs::end(archive, workspace, stream, ended, start()).unwrap();

    for automation in [true, false] {
        fixture.workspace.set_automation(automation).unwrap();
        assert_eq!(fixture.apply(), []);
        let open = queue::open_jobs(&fixture.workspace).unwrap();
        let open: Vec<_> = (open.iter())
            .map(|job| (job.purpose, job.state, job.quality, job.origin))
            .collect();
        let origin = Origin::Rule(rules[0].id);
        let save = (Purpose::Media, State::Waiting, Quality::Audio, origin);
        assert_eq!(open, [save]);
    }
}

#[test]
fn a_cancel_finds_the_save_whichever_side_of_its_turn_into_a_recording() {
    let mut fixture = Fixture::new();
    fixture.rules(vec![(Condition::default(), Action::Save(Quality::Best))]);
    let early = fixture.item("cancelled early", None);
    let late = fixture.item("cancelled late", None);
    for item in [early, late] {
        fixture.discover(item);
    }
    fixture.apply();
    let listing = Listing {
        channel: fixture.channel,
        subscribed: start(),
        scanned: true,
    };
    let live = Sighting {
        published: None,
        broadcast: Some(Some(Broadcast::Live)),
        seen: start() + SignedDuration::from_mins(3),
    };
    for item in [early, late] {
        fixture
            .workspace
            .record_discovery(&listing, item, &live)
            .unwrap();
    }
    let _saved = fixture
        .archive
        .update_channel(fixture.channel, &mut fixture.workspace, |channel| {
            channel.set_order(
                SourceId::youtube(SOURCE),
                Tab::Live,
                vec!["cancelled-early".to_owned(), "cancelled-late".to_owned()],
            );
        })
        .unwrap();

    // A cancel before the turn leaves no waiting save to turn.
    let cancelled = queue::cancel_save(&mut fixture.workspace, early, Purpose::Media).unwrap();
    assert_eq!(cancelled.map(|job| job.state), Some(State::Cancelled));
    let queued = fixture.apply();
    assert_eq!(
        queued.iter().map(|job| job.item).collect::<Vec<_>>(),
        [late]
    );
    assert_eq!(fixture.workspace.job(early, Purpose::Record).unwrap(), None);

    // A cancel after it finds the open recording, for the recorder to end.
    let found = queue::cancel_save(&mut fixture.workspace, late, Purpose::Media)
        .unwrap()
        .unwrap();
    assert_eq!(
        (found.purpose, found.state),
        (Purpose::Record, State::Waiting)
    );
    assert_eq!(
        queue::cancel_save(&mut fixture.workspace, late, Purpose::Chat).unwrap(),
        None
    );
}

#[test]
fn posts_condition_opts_in_without_matching_or_delaying_video_items() {
    let mut fixture = Fixture::new();
    let source = SourceId::youtube(SOURCE);
    let other = SourceId::youtube("UCother00000000000000000");

    // Empty kinds takes all video tabs, never posts.
    let rules = fixture.rules(vec![(Condition::default(), Action::Save(Quality::Best))]);
    assert!(!collects_posts(&rules, &source));

    // A posts-only rule turns on post collection, never matches videos, and never delays
    // unlisted items from reaching later video rules.
    let rules = fixture.rules(vec![
        (
            Condition {
                kinds: vec![Kind::Posts],
                ..Condition::default()
            },
            Action::Save(Quality::Best),
        ),
        (Condition::default(), Action::Save(Quality::Audio)),
    ]);
    assert!(collects_posts(&rules, &source));
    let unlisted = fixture.item("unlisted", None);
    let video = fixture.item("video", Some(Tab::Videos));
    fixture.discover(unlisted);
    fixture.discover(video);
    let queued = fixture.apply();
    assert_eq!(queued.len(), 2);
    assert_eq!(
        fixture.job(unlisted).unwrap().origin,
        Origin::Rule(rules[1].id)
    );
    assert_eq!(
        fixture.job(video).unwrap().origin,
        Origin::Rule(rules[1].id)
    );

    // A higher-priority skip rule for Posts suppresses a lower-priority save rule for that source.
    let rules = fixture.rules(vec![
        (
            Condition {
                sources: Some(vec![source.clone()]),
                kinds: vec![Kind::Posts],
                ..Condition::default()
            },
            Action::Skip,
        ),
        (
            Condition {
                kinds: vec![Kind::Posts],
                ..Condition::default()
            },
            Action::Save(Quality::Best),
        ),
    ]);
    assert!(!collects_posts(&rules, &source));
    assert!(collects_posts(&rules, &other));

    // One-time batch with Kind::Posts queues a one-time full posts sweep and queues no videos.
    let (batch, jobs) = start_batch(
        &fixture.archive,
        &mut fixture.workspace,
        fixture.channel,
        Condition {
            kinds: vec![Kind::Posts],
            ..Condition::default()
        },
        Quality::Best,
        None,
        start(),
    )
    .unwrap()
    .unwrap();
    assert!(batch.items.is_empty());
    assert!(jobs.is_empty());
    assert_eq!(
        fixture.workspace.pending_posts_one_time().unwrap(),
        vec![source]
    );
}

#[test]
fn a_batch_of_recent_items_never_reaches_past_the_newest_matches() {
    let mut fixture = Fixture::new();
    let ids = ["newest0000a", "second0000b", "third00000c", "oldest0000d"]
        .map(|video| fixture.item(video, Some(Tab::Live)));
    let condition = kinds(&[Tab::Live]);
    let shown = preview(
        &fixture.archive,
        &fixture.workspace,
        fixture.channel,
        &condition,
    )
    .unwrap();
    assert_eq!(shown.matched, ids);
    let mut batch = |recent| {
        start_batch(
            &fixture.archive,
            &mut fixture.workspace,
            fixture.channel,
            condition.clone(),
            Quality::Best,
            recent,
            start(),
        )
        .unwrap()
        .map(|(batch, _)| batch.items)
    };
    assert_eq!(batch(Some(2)).unwrap(), ids[..2]);
    // The two newest were queued, so asking again never takes older ones in their place.
    assert_eq!(batch(Some(2)), None);
    assert_eq!(batch(Some(3)).unwrap(), ids[2..3]);
    assert_eq!(batch(None).unwrap(), ids[3..]);
    assert_eq!(
        fixture.workspace.batches(fixture.channel).unwrap().len(),
        3,
        "one that queues nothing leaves no batch"
    );
}

#[test]
fn what_rules_would_save_of_a_hidden_item_waits_until_it_shows_again() {
    let mut fixture = Fixture::new();
    fixture.rules(vec![(Condition::default(), Action::Save(Quality::Audio))]);
    let queued = fixture.item("queued", Some(Tab::Videos));
    let early = fixture.item("early", Some(Tab::Videos));
    let by_hand = fixture.item("by hand", Some(Tab::Videos));
    let hide = |fixture: &mut Fixture, item, hidden| {
        let (archive, workspace) = (&mut fixture.archive, &mut fixture.workspace);
        let edit = |work: &mut UserWork| work.hidden = hidden;
        let _saved = archive
            .edit_user_work(item, start(), workspace, edit)
            .unwrap();
    };

    fixture.discover(queued);
    fixture.apply();
    hide(&mut fixture, queued, true);
    // Hidden before any rule decided.
    hide(&mut fixture, early, true);
    fixture.discover(early);
    fixture.apply();
    assert_eq!(fixture.workspace.pending_discoveries().unwrap(), []);
    let (purpose, origin) = (Purpose::Media, Origin::User);
    let workspace = &mut fixture.workspace;
    queue::enqueue(workspace, by_hand, purpose, Quality::Best, origin, start()).unwrap();
    hide(&mut fixture, by_hand, true);

    // No batch reaches a hidden item.
    let all = Condition::default();
    let shown = preview(&fixture.archive, &fixture.workspace, fixture.channel, &all).unwrap();
    assert_eq!(shown.matched, []);

    let run = |fixture: Fixture| {
        let workspace = Mutex::new(fixture.workspace);
        let backoff = Mutex::new(Backoff::default());
        let mut ran = Vec::new();
        while let Next::Ran(job) = queue::run_next(
            &workspace,
            &backoff,
            &backoff,
            &NoAccount,
            &[],
            start,
            |_| Some((Outcome::Done, queue::Context::Anonymous)),
        )
        .unwrap()
        {
            ran.push(job.item);
        }
        let workspace = workspace.into_inner().unwrap();
        (
            Fixture {
                workspace,
                ..fixture
            },
            ran,
        )
    };
    let (mut fixture, ran) = run(fixture);
    assert_eq!(ran, [by_hand]);
    hide(&mut fixture, queued, false);
    hide(&mut fixture, early, false);
    let (_fixture, ran) = run(fixture);
    assert_eq!(ran, [queued, early]);
}

#[test]
fn a_preview_offers_what_no_save_recording_or_promotion_got() {
    let mut fixture = Fixture::new();
    let items: Vec<ItemId> = ["one", "two", "three", "four", "five", "six"]
        .iter()
        .map(|title| fixture.item(title, Some(Tab::Videos)))
        .collect();
    let jobs = [
        (Purpose::Media, State::Cancelled),
        (Purpose::Record, State::Ended),
        (Purpose::Promote, State::Waiting),
        (Purpose::Chat, State::Waiting),
    ];
    for (item, (purpose, state)) in items.iter().zip(jobs) {
        fixture.queue(*item, purpose, state);
    }
    let (archive, workspace) = (&fixture.archive, &fixture.workspace);
    let found = preview(archive, workspace, fixture.channel, &Condition::default()).unwrap();
    assert_eq!(found.matched, items);
    assert_eq!(found.queueable, items[3..]);
}

#[test]
fn a_batch_counts_a_blocked_save_as_open_and_one_that_is_gone_as_failed() {
    let mut fixture = Fixture::new();
    let items: Vec<ItemId> = ["one", "two", "three", "four", "five", "six"]
        .iter()
        .map(|title| fixture.item(title, Some(Tab::Videos)))
        .collect();
    let states = [
        State::Done,
        State::Waiting,
        State::Blocked,
        State::Ended,
        State::Cancelled,
    ];
    for (item, state) in items.iter().zip(states) {
        fixture.queue(*item, Purpose::Media, state);
    }
    // Another job of the item whose save is gone says nothing of its save.
    fixture.queue(items[5], Purpose::Chat, State::Done);
    let batch = Batch {
        id: BatchId(1),
        channel: fixture.channel,
        condition: Condition::default(),
        quality: Quality::Best,
        created: start(),
        items,
        recent: None,
        reading: Vec::new(),
        unread: Vec::new(),
    };
    let expected = Progress {
        done: 1,
        failed: 3,
        open: 2,
    };
    assert_eq!(progress(&fixture.workspace, &batch).unwrap(), expected);
}
