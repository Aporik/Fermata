//! When a live item is ready for analysis, and the gate between analyses and a promotion's
//! plan, in both orders.

use std::fs;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use tempfile::TempDir;

use crate::MediaKind;
use crate::archive::{
    self, Archive, Channel, Item, ItemId, Live, Origin, SourceId, Span, VersionId,
};
use crate::import::Cancel;
use crate::index::Workspace;
use crate::promotion::watch::{Probe, Watch};
use crate::promotion::{
    Check, Gate, Method, Pending, Plan, Progress, Stage, Verdict, begin, busy, observe, ready,
};

/// Long enough for a thread that should wait to have finished had it not.
const GRACE: Duration = Duration::from_millis(300);

fn span(length: f64) -> Span {
    Span {
        at: 0.0,
        broadcast: 0.0,
        length,
        estimated: false,
    }
}

/// A provisional live item with a mapped recording, and the promotion that began at its end.
struct Show {
    archive: Archive,
    workspace: Workspace,
    item: ItemId,
    recording: VersionId,
    _dir: TempDir,
}

impl Show {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let mut item = Item::new("Stream", Some(SourceId::youtube("live0000002")));
        item.live = Some(Live::Provisional);
        let mut recording = archive
            .stage_media(MediaKind::Video, Origin::Recording)
            .unwrap();
        fs::write(recording.path(), "recording").unwrap();
        recording.set_map(vec![span(60.0)]);
        let _ = archive
            .create_item(channel.id(), &item, Some(&recording), &[], &mut workspace)
            .unwrap();
        Self {
            archive,
            workspace,
            item: item.id(),
            recording: recording.version().id,
            _dir: dir,
        }
    }

    fn begin(&mut self) {
        let now = Timestamp::now();
        let _ = begin(&self.archive, &mut self.workspace, self.item, now, now).unwrap();
    }

    fn record(&self) -> Item {
        self.archive.catalog().items[&self.item].record.clone()
    }

    fn progress(&self) -> Option<Progress> {
        self.workspace.promotion(self.item).unwrap()
    }

    fn ready(&self) -> bool {
        let ready = ready(&self.record(), self.progress().as_ref());
        assert_eq!(
            self.workspace.analysis_ready(&self.record()).unwrap(),
            ready
        );
        ready
    }

    fn add(&mut self, origin: Origin) -> VersionId {
        let mut staged = self.archive.stage_media(MediaKind::Video, origin).unwrap();
        fs::write(staged.path(), format!("{origin:?}")).unwrap();
        staged.set_map(vec![span(60.0)]);
        let _ = (self.archive)
            .update_item(self.item, Some(&staged), &[], &mut self.workspace, |_| {})
            .unwrap();
        staged.version().id
    }

    /// Makes `keep` the representative and discards `discard`, as a covering plan does.
    fn cover(&mut self, keep: VersionId, discard: VersionId) {
        let _ = (self.archive)
            .discard(
                self.item,
                &[discard],
                archive::Reason::Covered,
                &mut self.workspace,
                |item| assert!(item.set_representative(keep)),
            )
            .unwrap();
    }

    /// Records `candidate` as compared, as an applied check does.
    fn compared(&mut self, candidate: VersionId, stage: Stage) {
        let mut progress = self.progress().unwrap();
        progress.checks.push(check(candidate, stage));
        self.workspace.put_promotion(&progress).unwrap();
    }

    fn edit(&mut self, change: impl FnOnce(&mut Progress)) {
        let mut progress = self.progress().unwrap();
        change(&mut progress);
        self.workspace.put_promotion(&progress).unwrap();
    }
}

fn check(candidate: VersionId, stage: Stage) -> Check {
    Check {
        candidate,
        against: candidate,
        stage,
        method: Method::Broadcast,
        verdict: Verdict::Equivalent,
        reasons: Vec::new(),
        defects: Vec::new(),
        match_rate: None,
        decoding_ms: 0,
        elapsed_ms: 0,
        outcome: None,
        at: Timestamp::now(),
    }
}

#[test]
fn a_live_item_is_ready_once_its_post_live_replay_is_the_representative() {
    let mut show = Show::new();
    // A fresh Workspace without the promotion waits for the item to settle.
    assert!(!show.ready());
    show.begin();
    // The recording at the stream's end is not enough.
    assert!(!show.ready());
    let replay = show.add(Origin::PostLive);
    // Saved, not compared yet.
    assert!(!show.ready());
    show.compared(replay, Stage::PostLive);
    let recording = show.recording;
    show.cover(replay, recording);
    assert!(show.ready());
    assert!(show.workspace.may_analyze(&show.record(), false).unwrap());

    // A plan waiting to apply, or a save of the VOD, holds every run, a manual one included.
    show.edit(|progress| {
        progress.pending = Some(Pending {
            check: check(replay, Stage::PostLive),
            plan: Plan::Keep {
                candidate: replay,
                map: Vec::new(),
                why: None,
            },
        });
    });
    assert!(busy(&show.progress().unwrap()));
    assert!(!show.ready());
    assert!(!show.workspace.may_analyze(&show.record(), true).unwrap());
    show.edit(|progress| progress.pending = None);
    let probe = Probe {
        watch: Watch::Processed,
        started: None,
        chat_replay: false,
        height: None,
    };
    let observed = observe(
        &show.archive,
        &mut show.workspace,
        show.item,
        Some(probe),
        Timestamp::now(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(observed.progress.save, Some(Stage::Vod));
    assert!(!show.ready());
    assert!(!show.workspace.may_analyze(&show.record(), true).unwrap());

    // A saved VOD waits for its comparison.
    show.edit(|progress| progress.save = None);
    let vod = show.add(Origin::Vod);
    assert!(!show.ready());
    // A manual run may start meanwhile, and the plan then waits for it.
    assert!(show.workspace.may_analyze(&show.record(), true).unwrap());
    show.compared(vod, Stage::Vod);
    assert!(show.ready());

    // Settling makes any representative ready.
    let _ = (show.archive)
        .update_item(show.item, None, &[], &mut show.workspace, |item| {
            item.live = Some(Live::Settled);
        })
        .unwrap();
    assert!(show.ready());
}

#[test]
fn a_manual_run_on_the_recording_waits_only_for_promotion_work() {
    let mut show = Show::new();
    show.begin();
    let record = show.record();
    assert!(!show.workspace.may_analyze(&record, false).unwrap());
    assert!(show.workspace.may_analyze(&record, true).unwrap());
    show.edit(|progress| progress.save = Some(Stage::PostLive));
    assert!(!show.workspace.may_analyze(&record, true).unwrap());
}

fn item(name: &str) -> ItemId {
    Item::new(name, None).id()
}

#[test]
fn a_plan_waits_until_the_analysis_of_its_item_ends() {
    let gate = Gate::default();
    let (show, other) = (item("show"), item("other"));
    let analyzing = gate.analyze(show, || true).unwrap();
    // Another item's plan does not wait.
    drop(gate.apply(other, &Cancel::default()).unwrap());
    thread::scope(|scope| {
        let (sent, applied) = mpsc::channel();
        let gate = &gate;
        scope.spawn(move || {
            let applying = gate.apply(show, &Cancel::default());
            sent.send(applying.is_some()).unwrap();
            // The lane cannot take the item while the plan applies.
            assert!(gate.analyze(show, || true).is_none());
        });
        assert!(
            applied.recv_timeout(GRACE).is_err(),
            "applied during analysis"
        );
        drop(analyzing);
        assert_eq!(applied.recv_timeout(Duration::from_secs(10)), Ok(true));
    });
    // Both guards dropped.
    assert!(gate.analyze(show, || true).is_some());
}

#[test]
fn analysis_waits_while_a_plan_of_its_item_applies() {
    let gate = Gate::default();
    let (show, other) = (item("show"), item("other"));
    let applying = gate.apply(show, &Cancel::default()).unwrap();
    assert!(gate.analyze(show, || true).is_none());
    let analyzing = gate.analyze(other, || true);
    assert!(analyzing.is_some());
    drop(applying);
    // A plan written before the lane looked holds the item through `allowed`, which marks
    // nothing.
    assert!(gate.analyze(show, || false).is_none());
    // The analysis of `other` holds no plan of `show`.
    assert!(gate.apply(show, &Cancel::default()).is_some());
    drop(analyzing);
}

#[test]
fn a_plan_waits_for_every_analysis_of_its_item() {
    let gate = Gate::default();
    let show = item("show");
    let first = gate.analyze(show, || true).unwrap();
    let second = gate.analyze(show, || true).unwrap();
    thread::scope(|scope| {
        let (sent, applied) = mpsc::channel();
        let gate = &gate;
        scope.spawn(move || {
            let applying = gate.apply(show, &Cancel::default());
            sent.send(applying.is_some()).unwrap();
        });
        drop(first);
        assert!(
            applied.recv_timeout(GRACE).is_err(),
            "applied during analysis"
        );
        drop(second);
        assert_eq!(applied.recv_timeout(Duration::from_secs(10)), Ok(true));
    });
}

#[test]
fn analyses_that_overlap_without_a_pause_give_way_to_a_plan() {
    let gate = Gate::default();
    let show = item("show");
    let mut analyzing = gate.analyze(show, || true).unwrap();
    thread::scope(|scope| {
        let plan = scope.spawn(|| gate.apply(show, &Cancel::default()).is_some());
        // The next one begins before the last one ends, so the item is never free by itself.
        while let Some(next) = gate.analyze(show, || true) {
            analyzing = next;
            thread::yield_now();
        }
        assert!(!plan.is_finished());
        drop(analyzing);
        assert!(plan.join().unwrap());
    });
    assert!(gate.analyze(show, || true).is_some());
}

#[test]
fn cancelling_a_waiting_plan_leaves_it_unapplied() {
    let gate = Gate::default();
    let show = item("show");
    // Held until the waiting plan gave up, so it can only give up.
    let _analyzing = gate.analyze(show, || true).unwrap();
    let cancel = Cancel::default();
    thread::scope(|scope| {
        let waiting = scope.spawn(|| gate.apply(show, &cancel).is_some());
        cancel.cancel();
        assert!(!waiting.join().unwrap());
    });
    // It claims the item no longer.
    assert!(gate.analyze(show, || true).is_some());
}
