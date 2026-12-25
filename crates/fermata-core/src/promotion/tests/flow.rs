//! Promotion of fabricated live items from end to end: generated media, fake watch pages, and a
//! fake saver in place of yt-dlp. Every case checks that nothing audible was lost.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use tempfile::TempDir;

use super::{Piece, assemble, comparator, ffmpeg};
use crate::MediaKind;
use crate::archive::{
    self, Archive, Channel, DefectKind, Download, Item, ItemId, Live, Origin, SourceId, Span, Step,
};
use crate::diagnostics;
use crate::import::Cancel;
use crate::index::Workspace;
use crate::promotion::audio::{self, Track};
use crate::promotion::reference::{AUDIBLE, Reference};
use crate::promotion::watch::{Probe, WATCH_WINDOW, Watch};
use crate::promotion::{
    Activity, Awaiting, Budget, Gate, Outcome, Part, Promoter, SaveError, Saver, SettleReason,
    Stage, Verdict, awaits, begin, begin_after_capture, frames, join, observe, settle_now, time,
};
use crate::queue::{self, Purpose};
use crate::test_media::synth::{Encoding, Sound, encode, render};
use crate::youtube::download::{FailureReason, Quality};
use Piece::{Mute, Other, Take};
use Sound::{Song, Talk};

/// A 320-second show of talk and two songs.
const SHOW: &[(Sound, f64)] = &[
    (Talk(1), 70.0),
    (Song(1), 60.0),
    (Talk(2), 80.0),
    (Song(2), 50.0),
    (Talk(3), 60.0),
];
/// A show for tests in which no version is saved, so nothing compares or measures its sound.
const BRIEF: &[(Sound, f64)] = &[(Talk(1), 5.0)];
const BRIEF_WHOLE: &[Piece] = &[Take(0.0, 5.0)];
const RECORDING: Encoding = Encoding {
    codec: "aac",
    bitrate: "64k",
    video: Some(36),
};
const REPLAY: Encoding = Encoding {
    codec: "aac",
    bitrate: "128k",
    video: Some(36),
};
const VOD: Encoding = Encoding {
    codec: "libopus",
    bitrate: "96k",
    video: Some(36),
};
/// The VOD as YouTube first serves it after processing, at a lower height than the recording.
const LOW_VOD: Encoding = Encoding {
    video: Some(18),
    ..VOD
};
/// The archive starts 1.5 seconds before the broadcast clock.
const LEAD: Piece = Piece::Lead(1.5);
/// Audible broadcast frames a kept version may miss at the edges of a map.
const EDGE_FRAMES: usize = 15;

struct Fixture {
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
    item: ItemId,
    broadcast: Vec<f32>,
    ended: Timestamp,
    /// What the fake saver adds for each stage.
    files: HashMap<Stage, PathBuf>,
    /// A failure the fake saver reports instead.
    fail: Option<FailureReason>,
    events: Mutex<Vec<diagnostics::Promotion>>,
    gate: Gate,
    /// Last, because Windows cannot delete files that the fields above hold open.
    dir: TempDir,
}

struct FakeSaver<'a>(&'a Fixture);

impl Saver for FakeSaver<'_> {
    fn save(&self, item: ItemId, stage: Stage, _: &Cancel) -> Result<bool, SaveError> {
        let fixture = self.0;
        if let Some(reason) = fixture.fail {
            return Err(SaveError {
                reason,
                detail: "fake".into(),
            });
        }
        let source = &fixture.files[&stage];
        let mut archive = lock(&fixture.archive);
        let staged = archive
            .stage_media(MediaKind::Video, stage.origin())
            .unwrap();
        fs::copy(source, staged.path()).unwrap();
        let download = Download {
            version: staged.version().id,
            formats: "fake".into(),
            size: fs::metadata(source).unwrap().len(),
            sha256: "0".repeat(64),
            at: Timestamp::now(),
        };
        let workspace = &mut lock(&fixture.workspace);
        let _ = archive
            .add_download(item, &staged, &download, None, &[], workspace, |_| {})
            .unwrap();
        Ok(true)
    }
}

impl Fixture {
    /// A provisional live item whose recording takes `pieces` of the show, watched since its
    /// broadcast ended.
    fn new(pieces: &[Piece]) -> Self {
        Self::of(SHOW, pieces)
    }

    /// As [`Self::new`], of the broadcast `show`.
    fn of(show: &[(Sound, f64)], pieces: &[Piece]) -> Self {
        let fixture = Self::handed_off(show, pieces);
        let progress = {
            let archive = lock(&fixture.archive);
            let mut workspace = lock(&fixture.workspace);
            begin(
                &archive,
                &mut workspace,
                fixture.item,
                fixture.ended,
                fixture.ended,
            )
            .unwrap()
        };
        assert_eq!(progress.probe, Some(fixture.ended));
        fixture
    }

    /// As [`Self::new`], of [`BRIEF`].
    fn brief() -> Self {
        Self::of(BRIEF, BRIEF_WHOLE)
    }

    /// The item as P18 hands it off: provisional, with a mapped recording, and not watched yet.
    fn handed_off(show: &[(Sound, f64)], pieces: &[Piece]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let mut item = Item::new("Stream", Some(SourceId::youtube("live0000001")));
        item.live = Some(Live::Provisional);
        let _ = archive
            .create_item(channel.id(), &item, None, &[], &mut workspace)
            .unwrap();
        let broadcast = render(show);
        let (sound, map) = assemble(pieces, &broadcast);
        let mut staged = archive
            .stage_media(MediaKind::Video, Origin::Recording)
            .unwrap();
        encode(&ffmpeg(), &sound, RECORDING, staged.path());
        staged.set_map(map);
        let _ = archive
            .update_item(item.id(), Some(&staged), &[], &mut workspace, |_| {})
            .unwrap();
        drop(staged);
        let ended: Timestamp = "2026-12-01T12:00:00Z".parse().unwrap();
        Self {
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            item: item.id(),
            broadcast,
            ended,
            files: HashMap::new(),
            fail: None,
            events: Mutex::new(Vec::new()),
            gate: Gate::default(),
            dir,
        }
    }

    /// Makes `stage` hold `pieces` of the show when it is saved.
    fn later(&mut self, stage: Stage, pieces: &[Piece], encoding: Encoding) {
        let (sound, _) = assemble(pieces, &self.broadcast);
        let path = self.dir.path().join(format!("{stage:?}.mkv"));
        encode(&ffmpeg(), &sound, encoding, &path);
        self.files.insert(stage, path);
    }

    fn awaits(&self) -> Option<Awaiting> {
        awaits(&lock(&self.workspace), &self.record()).unwrap()
    }

    fn after(&self, minutes: i64) -> Timestamp {
        self.ended + SignedDuration::from_mins(minutes)
    }

    /// Reads the watch page as `watch` at `at`, and returns the purposes of the jobs it queued.
    fn see(&self, watch: Watch, chat_replay: bool, at: Timestamp) -> Vec<Purpose> {
        self.see_listing(watch, chat_replay, None, at)
    }

    /// As [`Self::see`], with a page that lists video formats up to `height`.
    fn see_listing(
        &self,
        watch: Watch,
        chat_replay: bool,
        height: Option<u32>,
        at: Timestamp,
    ) -> Vec<Purpose> {
        let archive = lock(&self.archive);
        let probe = Probe {
            watch,
            started: None,
            chat_replay,
            height,
        };
        let observed = observe(
            &archive,
            &mut lock(&self.workspace),
            self.item,
            Some(probe),
            at,
        )
        .unwrap()
        .unwrap();
        observed.queued.iter().map(|job| job.purpose).collect()
    }

    fn run(&self) -> queue::Outcome {
        self.run_reporting(&|_| {})
    }

    fn run_reporting(&self, report: &dyn Fn(Activity)) -> queue::Outcome {
        self.promote(&FakeSaver(self), &Cancel::default(), report)
    }

    fn promote(
        &self,
        saver: &dyn Saver,
        cancel: &Cancel,
        report: &dyn Fn(Activity),
    ) -> queue::Outcome {
        let comparator = comparator();
        let log = |event| lock(&self.events).push(event);
        Promoter {
            archive: &self.archive,
            workspace: &self.workspace,
            gate: &self.gate,
            comparator: &comparator,
            saver,
            report,
            log: &log,
        }
        .run(self.item, cancel)
    }

    fn record(&self) -> Item {
        lock(&self.archive).catalog().items[&self.item]
            .record
            .clone()
    }

    fn progress(&self) -> crate::promotion::Progress {
        lock(&self.workspace).promotion(self.item).unwrap().unwrap()
    }

    fn origins(&self) -> Vec<Origin> {
        let record = self.record();
        let mut origins: Vec<_> = record.versions().iter().map(|v| v.origin).collect();
        origins.sort_by_key(|origin| format!("{origin:?}"));
        origins
    }

    fn trashed(&self) -> Vec<(Origin, archive::Reason)> {
        (self.record().trash().iter())
            .map(|trashed| (trashed.version.origin, trashed.reason))
            .collect()
    }

    fn excerpts(&self) -> Vec<archive::Version> {
        (self.record().versions().iter())
            .filter(|version| version.origin == Origin::Excerpt)
            .cloned()
            .collect()
    }

    /// Measures the representative's picture, as the first job after the hand-off does.
    fn measure(&self) -> Option<u32> {
        assert_eq!(self.run(), queue::Outcome::Done);
        let height = self.progress().height.unwrap();
        assert_eq!(
            Some(height.version),
            self.record().representative().map(|v| v.id)
        );
        height.pixels
    }

    fn representative(&self) -> Origin {
        self.record().representative().unwrap().origin
    }

    fn settled(&self) -> SettleReason {
        assert_eq!(self.record().live, Some(Live::Settled));
        self.progress().settled.unwrap().reason
    }

    fn path(&self, file: &str) -> PathBuf {
        let archive = lock(&self.archive);
        let in_folder = archive.item_folder(self.item).unwrap().join(file);
        let in_trash = archive.root().join("trash").join(file);
        if in_folder.is_file() {
            in_folder
        } else {
            in_trash
        }
    }

    /// Every audible second of every discarded version plays in a kept version at the same
    /// broadcast time.
    fn assert_nothing_lost(&self) {
        let record = self.record();
        let kept: Vec<_> = (record.versions().iter())
            .filter(|version| !version.map.is_empty())
            .map(|version| (decode(&self.path(version.file_name())), version.map.clone()))
            .collect();
        let tracks: Vec<Track> = kept.iter().map(|(track, _)| track.clone()).collect();
        let maps: Vec<&[Span]> = kept.iter().map(|(_, map)| map.as_slice()).collect();
        let reference = Reference::new(&tracks, &maps, 1e6).unwrap();
        for trashed in record.trash() {
            let track = decode(&self.path(&trashed.version.id_name()));
            let mut missing = 0;
            for span in &trashed.version.map {
                let first = frames(span.at) as usize;
                let end = (frames(span.at + span.length) as usize).min(track.len());
                for (frame, &level) in track.level.iter().enumerate().take(end).skip(first) {
                    if level < AUDIBLE {
                        continue;
                    }
                    let at = frames(span.broadcast + time(frame) - span.at);
                    let held = usize::try_from(at)
                        .is_ok_and(|at| at < reference.len() && reference.audible(at));
                    missing += usize::from(!held);
                }
            }
            assert!(
                missing <= EDGE_FRAMES,
                "{missing} audible frames of a discarded {:?} are lost",
                trashed.version.origin
            );
        }
    }
}

fn broadcast_end(map: &[Span]) -> f64 {
    map.last().map_or(0.0, |span| span.broadcast + span.length)
}

fn decode(path: &Path) -> Track {
    let cancel = Cancel::default();
    let budget = Budget::new(None, 0, &cancel);
    match audio::decode(&ffmpeg(), path, &budget, &|_| {}) {
        Ok(track) => track,
        Err(_) => panic!("{} decodes", path.display()),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn a_clean_promotion_keeps_only_the_vod() {
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::PostLive, &whole, REPLAY);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);

    assert_eq!(fixture.see(Watch::Unprocessed, false, fixture.after(5)), []);
    assert_eq!(
        fixture.see(Watch::PostLive, false, fixture.after(10)),
        [Purpose::Promote]
    );
    assert_eq!(fixture.progress().probe, Some(fixture.after(15)));
    let activity = RefCell::new(Vec::new());
    let report = |step| activity.borrow_mut().push(step);
    assert_eq!(fixture.run_reporting(&report), queue::Outcome::Done);
    assert_eq!(
        activity.take(),
        [
            Activity::Saving(Stage::PostLive),
            Activity::Comparing(Stage::PostLive),
            Activity::Applying(Stage::PostLive),
        ]
    );
    assert_eq!(fixture.run_reporting(&report), queue::Outcome::Done);
    assert!(activity.take().is_empty());
    let check = &fixture.progress().checks[0];
    assert_eq!(check.stage, Stage::PostLive);
    assert_eq!(check.verdict, Verdict::Equivalent);
    assert_eq!(check.method, crate::promotion::Method::Broadcast);
    assert_eq!(fixture.representative(), Origin::PostLive);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Covered)]
    );
    assert_eq!(fixture.record().live, Some(Live::Provisional));

    // The replay chat appears once processing ends.
    assert_eq!(
        fixture.see(Watch::Processed, true, fixture.after(600)),
        [Purpose::Chat, Purpose::Promote]
    );
    // A queued VOD save stops the reads.
    assert_eq!(fixture.progress().probe, None);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.origins(), [Origin::Vod]);
    assert_eq!(
        fixture.trashed(),
        [
            (Origin::Recording, archive::Reason::Covered),
            (Origin::PostLive, archive::Reason::Covered),
        ]
    );
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    assert_eq!(fixture.progress().probe, None);
    fixture.assert_nothing_lost();
    let events = lock(&fixture.events);
    assert!(events.iter().any(|event| matches!(
        event,
        diagnostics::Promotion::Settle {
            reason: SettleReason::VodCompared,
            ..
        }
    )));
}

#[test]
fn a_muted_vod_stays_with_an_excerpt_of_the_partial_recording() {
    // The recorder joined 100 seconds late, and the VOD is muted from 150 to 180.
    let mut fixture = Fixture::new(&[Take(100.0, 320.0)]);
    let vod = [
        LEAD,
        Take(0.0, 150.0),
        Mute(150.0, 180.0),
        Take(180.0, 320.0),
    ];
    fixture.later(Stage::Vod, &vod, VOD);
    // Processed already, so the post-live replay is skipped.
    assert_eq!(
        fixture.see(Watch::Processed, false, fixture.after(5)),
        [Purpose::Promote]
    );
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.representative(), Origin::Vod);
    assert_eq!(fixture.origins(), [Origin::Excerpt, Origin::Vod]);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Excerpted)]
    );
    let record = fixture.record();
    let excerpt = (record.versions().iter())
        .find(|version| version.origin == Origin::Excerpt)
        .unwrap();
    // The VOD runs on across the mute, so only the recording's sound is kept there.
    assert_eq!(excerpt.kind, MediaKind::Audio);
    assert_eq!(excerpt.defect, Some(DefectKind::Silence));
    assert_eq!(
        comparator().height(&fixture.path(excerpt.file_name())),
        Ok(None)
    );
    let start = excerpt.map[0].broadcast;
    let end = excerpt
        .map
        .last()
        .map(|span| span.broadcast + span.length)
        .unwrap();
    assert!(start <= 150.0 && end >= 180.0, "{start}..{end}");
    // The excerpt holds no more than it must.
    assert!(start >= 140.0 && end <= 190.0, "{start}..{end}");
    // The excerpt's sound is where its map says.
    let recording = &record.trash()[0].version;
    let recording_path = fixture.path(&recording.id_name());
    let parts = [Part {
        path: &recording_path,
        map: &recording.map,
    }];
    let aligned = comparator().compare(
        &parts,
        &fixture.path(excerpt.file_name()),
        &Cancel::default(),
    );
    let offset = |map: &[Span]| map[0].broadcast - map[0].at;
    assert!(
        (offset(&aligned.map) - offset(&excerpt.map)).abs() < 0.5,
        "{:?} against {:?}",
        aligned.map,
        excerpt.map
    );
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    fixture.assert_nothing_lost();
}

#[test]
fn a_studio_cut_vod_is_kept_with_a_video_excerpt_of_the_cut() {
    // Cut in Studio's editor, so the VOD covers less than the recording.
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    fixture.later(
        Stage::Vod,
        &[LEAD, Take(0.0, 100.0), Take(130.0, 320.0)],
        VOD,
    );
    let _ = fixture.see(Watch::Processed, false, fixture.after(30));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let check = &fixture.progress().checks[0];
    assert_eq!(check.verdict, Verdict::Defects);
    assert_eq!(fixture.representative(), Origin::Vod);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Excerpted)]
    );
    let excerpts = fixture.excerpts();
    assert_eq!(excerpts.len(), 1, "{excerpts:?}");
    let excerpt = &excerpts[0];
    assert_eq!(excerpt.kind, MediaKind::Video);
    assert_eq!(excerpt.defect, Some(DefectKind::Cut));
    let (start, end) = (excerpt.map[0].broadcast, broadcast_end(&excerpt.map));
    // Keyframes are 6 seconds apart.
    assert!(start <= 100.0 && end >= 130.0, "{start}..{end}");
    assert!(start >= 90.0 && end <= 140.0, "{start}..{end}");
    // The VOD's map jumps over the cut where its sound placed both sides.
    let vod = fixture.record().representative().unwrap().clone();
    let measured: Vec<_> = vod.map.iter().filter(|span| !span.estimated).collect();
    assert!(
        measured.windows(2).any(|pair| {
            let jump = pair[1].broadcast - (pair[0].broadcast + pair[0].length);
            (pair[1].at - (pair[0].at + pair[0].length)).abs() < 1.0 && (jump - 30.0).abs() < 1.5
        }),
        "{:?}",
        vod.map
    );
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    fixture.assert_nothing_lost();
}

#[test]
fn an_uncertain_comparison_keeps_both_whole() {
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    fixture.later(Stage::Vod, &[Other(&[(Talk(9), 320.0)])], VOD);
    let _ = fixture.see(Watch::Processed, false, fixture.after(30));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let progress = fixture.progress();
    assert_eq!(progress.checks[0].verdict, Verdict::Uncertain);
    assert_eq!(
        progress.checks[0].outcome,
        Some(Outcome::KeptBoth {
            why: None,
            excerpts: Vec::new()
        })
    );
    assert_eq!(fixture.origins(), [Origin::Recording, Origin::Vod]);
    assert_eq!(fixture.representative(), Origin::Recording);
    assert!(fixture.trashed().is_empty());
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
}

#[test]
fn a_video_made_private_before_processing_settles_with_the_recording() {
    let fixture = Fixture::brief();
    let _ = fixture.see(Watch::Unprocessed, false, fixture.after(5));
    assert_eq!(
        fixture.see(Watch::Unavailable, false, fixture.after(20)),
        [Purpose::Promote]
    );
    assert_eq!(fixture.progress().probe, None);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.settled(), SettleReason::Unavailable);
    assert_eq!(fixture.origins(), [Origin::Recording]);
    assert!(fixture.trashed().is_empty());
}

#[test]
fn a_vod_unprocessed_for_seven_days_settles_with_the_recording() {
    let fixture = Fixture::brief();
    let last = fixture.ended + WATCH_WINDOW;
    assert_eq!(
        fixture.see(
            Watch::Unprocessed,
            false,
            last - SignedDuration::from_mins(30)
        ),
        []
    );
    assert_eq!(fixture.progress().probe, Some(last));
    assert_eq!(
        fixture.see(Watch::Unprocessed, false, last),
        [Purpose::Promote]
    );
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.settled(), SettleReason::Unprocessed);
    assert!(fixture.trashed().is_empty());
}

#[test]
fn settling_now_keeps_every_version_and_stops_watching() {
    // The fake saver holds no replay, so saving one would fail the test.
    let fixture = Fixture::brief();
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    {
        let mut workspace = lock(&fixture.workspace);
        let job = settle_now(&mut workspace, fixture.item, fixture.after(6)).unwrap();
        assert_eq!(job.unwrap().purpose, Purpose::Promote);
    }
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.settled(), SettleReason::Requested);
    // The replay was never saved, since settling came first.
    assert_eq!(fixture.origins(), [Origin::Recording]);
    assert_eq!(fixture.see(Watch::Processed, false, fixture.after(600)), []);
    assert_eq!(fixture.progress().probe, None);
}

#[test]
fn failed_saves_stop_after_a_limit_and_a_rate_limit_backs_off() {
    let mut fixture = Fixture::brief();
    fixture.fail = Some(FailureReason::Limited);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    assert!(matches!(
        fixture.run(),
        queue::Outcome::Failed {
            reason: FailureReason::Limited,
            ..
        }
    ));
    assert_eq!(fixture.progress().save, Some(Stage::PostLive));
    fixture.fail = Some(FailureReason::Transient);
    for minutes in 0..crate::promotion::MAX_SAVE_FAILURES {
        assert_eq!(fixture.awaits(), Some(Awaiting::Replay));
        assert_eq!(
            fixture.see(
                Watch::PostLive,
                false,
                fixture.after(10 + i64::from(minutes))
            ),
            [Purpose::Promote]
        );
        assert_eq!(fixture.run(), queue::Outcome::Done);
    }
    assert_eq!(fixture.progress().failures.post_live, 5);
    assert_eq!(fixture.see(Watch::PostLive, false, fixture.after(30)), []);
    assert_eq!(fixture.origins(), [Origin::Recording]);
    let error = Some("fake".into());
    assert_eq!(fixture.awaits(), Some(Awaiting::ReplayFailed { error }));

    // A save by hand tries the replay again.
    {
        let archive = lock(&fixture.archive);
        let mut workspace = lock(&fixture.workspace);
        let now = fixture.after(31);
        let _ = join(&archive, &mut workspace, fixture.item, Quality::Best, now).unwrap();
    }
    assert_eq!(fixture.awaits(), Some(Awaiting::Replay));
    assert_eq!(fixture.progress().replay_error, None);
    assert_eq!(
        fixture.see(Watch::PostLive, false, fixture.after(32)),
        [Purpose::Promote]
    );
}

#[test]
fn a_save_by_hand_during_a_failing_replay_save_counts_the_failure_from_its_reset() {
    let mut fixture = Fixture::brief();
    fixture.fail = Some(FailureReason::Transient);
    for minutes in 1..crate::promotion::MAX_SAVE_FAILURES {
        let _ = fixture.see(Watch::PostLive, false, fixture.after(i64::from(minutes)));
        assert_eq!(fixture.run(), queue::Outcome::Done);
    }
    let _ = fixture.see(Watch::PostLive, false, fixture.after(10));
    let outcome = fixture.run_with(&Cancel::default(), &|| {
        let archive = lock(&fixture.archive);
        let mut workspace = lock(&fixture.workspace);
        let now = fixture.after(11);
        let _ = join(&archive, &mut workspace, fixture.item, Quality::Best, now).unwrap();
        failed(FailureReason::Transient)
    });
    assert_eq!(outcome, queue::Outcome::Done);
    assert_eq!(fixture.progress().failures.post_live, 1);
    assert_eq!(fixture.awaits(), Some(Awaiting::Replay));
}

#[test]
fn an_interrupted_discard_finishes_its_plan() {
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::PostLive, &whole, REPLAY);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    lock(&fixture.archive).interrupt_at(Some(Step::Moved));
    assert!(matches!(fixture.run(), queue::Outcome::Failed { .. }));
    // The record names the recording as discarded, and its file has not moved yet.
    assert!(fixture.progress().pending.is_some());
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Covered)]
    );
    lock(&fixture.archive).interrupt_at(None);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let progress = fixture.progress();
    assert!(progress.pending.is_none());
    assert_eq!(progress.checks.len(), 1);
    assert_eq!(fixture.representative(), Origin::PostLive);
    let recording = fixture.record().trash()[0].version.clone();
    let archive = lock(&fixture.archive);
    assert!(
        archive
            .root()
            .join("trash")
            .join(recording.id_name())
            .is_file()
    );
    drop(archive);
    fixture.assert_nothing_lost();
}

#[test]
fn an_interrupted_excerpt_is_cut_once_and_discards_nothing_early() {
    let mut fixture = Fixture::new(&[Take(100.0, 320.0)]);
    let vod = [
        LEAD,
        Take(0.0, 150.0),
        Mute(150.0, 180.0),
        Take(180.0, 320.0),
    ];
    fixture.later(Stage::Vod, &vod, VOD);
    let _ = fixture.see(Watch::Processed, false, fixture.after(5));
    // Saved before the interruptions, which every record write would reach.
    let saver = FakeSaver(&fixture);
    assert_eq!(
        saver.save(fixture.item, Stage::Vod, &Cancel::default()),
        Ok(true)
    );
    lock(&fixture.archive).interrupt_at(Some(Step::RecordPublished));
    // The first record write maps the VOD.
    assert!(matches!(fixture.run(), queue::Outcome::Failed { .. }));
    lock(&fixture.archive).interrupt_at(Some(Step::Media));
    assert!(matches!(fixture.run(), queue::Outcome::Failed { .. }));
    assert!(fixture.trashed().is_empty());
    assert_eq!(fixture.origins(), [Origin::Recording, Origin::Vod]);
    lock(&fixture.archive).interrupt_at(None);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.origins(), [Origin::Excerpt, Origin::Vod]);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Excerpted)]
    );
    let staging = lock(&fixture.archive).root().join("staging");
    let left = fs::read_dir(&staging).map_or(0, |entries| entries.count());
    assert_eq!(left, 0, "staging keeps no excerpt");
    fixture.assert_nothing_lost();
}

#[test]
fn a_promotion_begins_only_for_a_provisional_recording() {
    let fixture = Fixture::brief();
    let mut workspace = lock(&fixture.workspace);
    let archive = lock(&fixture.archive);
    // Again, it returns the promotion it has.
    let again = begin(
        &archive,
        &mut workspace,
        fixture.item,
        fixture.after(60),
        fixture.after(60),
    );
    assert_eq!(again.unwrap().ended, fixture.ended);
    let other: ItemId = "00000000-0000-4000-8000-000000000009".parse().unwrap();
    assert!(
        begin(
            &archive,
            &mut workspace,
            other,
            fixture.ended,
            fixture.ended
        )
        .is_err()
    );
}

/// A saver that runs `hook` in place of saving.
struct Hook<'a>(&'a dyn Fn() -> Result<bool, SaveError>);

impl Saver for Hook<'_> {
    fn save(&self, _: ItemId, _: Stage, _: &Cancel) -> Result<bool, SaveError> {
        (self.0)()
    }
}

impl Fixture {
    fn run_with(
        &self,
        cancel: &Cancel,
        hook: &dyn Fn() -> Result<bool, SaveError>,
    ) -> queue::Outcome {
        self.promote(&Hook(hook), cancel, &|_| {})
    }
}

fn failed(reason: FailureReason) -> Result<bool, SaveError> {
    Err(SaveError {
        reason,
        detail: "fake".into(),
    })
}

#[test]
fn a_dropout_in_the_recording_does_not_misplace_a_whole_vod() {
    for (from, to) in [(100.0, 130.0), (205.0, 235.0)] {
        let mut fixture = Fixture::new(&[Take(0.0, from), Mute(from, to), Take(to, 320.0)]);
        fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
        let _ = fixture.see(Watch::Processed, false, fixture.after(5));
        assert_eq!(fixture.run(), queue::Outcome::Done);
        let check = &fixture.progress().checks[0];
        assert_eq!(
            check.verdict,
            Verdict::Equivalent,
            "{from}..{to}: {check:?}"
        );
        assert_eq!(fixture.origins(), [Origin::Vod]);
        let vod = fixture.record().versions()[0].clone();
        let measured: Vec<_> = vod.map.iter().filter(|span| !span.estimated).collect();
        assert!(
            measured.len() == 1 && (measured[0].at - measured[0].broadcast - 1.5).abs() < 0.5,
            "{:?}",
            vod.map
        );
        fixture.assert_nothing_lost();
    }
}

#[test]
fn a_vod_missing_its_end_is_kept_with_the_recordings_end() {
    // The recording lost its sound from 20 to 50, and the VOD ends at 250.
    let mut fixture = Fixture::new(&[Take(0.0, 20.0), Mute(20.0, 50.0), Take(50.0, 320.0)]);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 250.0)], VOD);
    let _ = fixture.see(Watch::Processed, false, fixture.after(5));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.representative(), Origin::Vod);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Excerpted)]
    );
    let excerpts = fixture.excerpts();
    assert_eq!(excerpts.len(), 1, "{excerpts:?}");
    assert_eq!(excerpts[0].defect, Some(DefectKind::MissingEnd));
    assert_eq!(excerpts[0].kind, MediaKind::Video);
    let start = excerpts[0].map[0].broadcast;
    assert!((240.0..=250.0).contains(&start), "{:?}", excerpts[0].map);
    fixture.assert_nothing_lost();
}

#[test]
fn a_replay_that_lost_its_check_is_not_saved_again() {
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    let replay = [Take(0.0, 200.0), Mute(200.0, 260.0), Take(260.0, 320.0)];
    fixture.later(Stage::PostLive, &replay, REPLAY);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(
        fixture.trashed(),
        [(Origin::PostLive, archive::Reason::Covered)]
    );
    assert_eq!(fixture.see(Watch::PostLive, false, fixture.after(10)), []);
    assert_eq!(fixture.progress().save, None);
}

#[test]
fn settling_now_during_a_save_settles() {
    let fixture = Fixture::brief();
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    let cancel = Cancel::default();
    let outcome = fixture.run_with(&cancel, &|| {
        let job = settle_now(
            &mut lock(&fixture.workspace),
            fixture.item,
            fixture.after(6),
        );
        assert!(job.unwrap().is_some());
        cancel.cancel();
        Ok(false)
    });
    // The queue runs it again at once, and it settles.
    assert_eq!(outcome, queue::Outcome::Interrupted);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.settled(), SettleReason::Requested);
}

#[test]
fn a_video_made_private_during_a_failed_save_settles() {
    let fixture = Fixture::brief();
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    let outcome = fixture.run_with(&Cancel::default(), &|| {
        let _ = fixture.see(Watch::Unavailable, false, fixture.after(10));
        failed(FailureReason::Unavailable)
    });
    assert_eq!(outcome, queue::Outcome::Done);
    assert_eq!(fixture.settled(), SettleReason::Unavailable);
}

#[test]
fn a_vod_processed_by_a_read_after_seven_days_is_still_saved() {
    let mut fixture = Fixture::new(&[Take(100.0, 320.0)]);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    let late = fixture.ended + WATCH_WINDOW + SignedDuration::from_hours(24);
    assert_eq!(
        fixture.see(Watch::Processed, false, late),
        [Purpose::Promote]
    );
    assert_eq!(fixture.progress().settle, None);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.origins(), [Origin::Vod]);
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
}

#[test]
fn a_vod_save_that_fails_after_the_window_settles() {
    let mut fixture = Fixture::brief();
    // Saving reads the clock, so the broadcast ends 8 days before it.
    let ended = Timestamp::now() - SignedDuration::from_hours(8 * 24);
    {
        let mut workspace = lock(&fixture.workspace);
        let mut progress = workspace.promotion(fixture.item).unwrap().unwrap();
        progress.ended = ended;
        workspace.put_promotion(&progress).unwrap();
    }
    fixture.ended = ended;
    let _ = fixture.see(Watch::Processed, false, fixture.after(3 * 24 * 60));
    let outcome = fixture.run_with(&Cancel::default(), &|| failed(FailureReason::Transient));
    assert_eq!(outcome, queue::Outcome::Done);
    assert_eq!(fixture.settled(), SettleReason::Unprocessed);
    assert_eq!(fixture.origins(), [Origin::Recording]);
}

#[test]
fn work_that_arrives_as_a_job_finishes_is_resumed() {
    let fixture = Fixture::brief();
    let _ = fixture.see(Watch::Unavailable, false, fixture.after(5));
    let mut workspace = lock(&fixture.workspace);
    let mut job = workspace
        .job(fixture.item, Purpose::Promote)
        .unwrap()
        .unwrap();
    job.state = queue::State::Done;
    workspace.put_job(&mut job).unwrap();
    let resumed = crate::promotion::resume(&mut workspace, fixture.after(6)).unwrap();
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].state, queue::State::Waiting);
    // An open job needs nothing.
    assert!(
        crate::promotion::resume(&mut workspace, fixture.after(7))
            .unwrap()
            .is_empty()
    );
    drop(workspace);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let mut workspace = lock(&fixture.workspace);
    assert!(
        crate::promotion::resume(&mut workspace, fixture.after(8))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_job_that_ended_without_ffmpeg_is_resumed() {
    let fixture = Fixture::brief();
    let _ = fixture.see(Watch::Unavailable, false, fixture.after(5));
    let mut workspace = lock(&fixture.workspace);
    let mut job = workspace
        .job(fixture.item, Purpose::Promote)
        .unwrap()
        .unwrap();
    job.state = queue::State::Ended;
    job.failure = Some(queue::Failure::Unsupported);
    job.reason = Some(FailureReason::NotYoutube);
    workspace.put_job(&mut job).unwrap();
    // A job that failed for good stays ended.
    assert!(
        crate::promotion::resume(&mut workspace, fixture.after(6))
            .unwrap()
            .is_empty()
    );
    job.reason = Some(FailureReason::MissingTool);
    workspace.put_job(&mut job).unwrap();
    let resumed = crate::promotion::resume(&mut workspace, fixture.after(7)).unwrap();
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].state, queue::State::Waiting);
    drop(workspace);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.settled(), SettleReason::Unavailable);
}

#[test]
fn a_handed_off_job_that_ended_without_ffmpeg_is_resumed() {
    let fixture = Fixture::handed_off(BRIEF, BRIEF_WHOLE);
    let mut workspace = lock(&fixture.workspace);
    let mut job = queue::hand_off(
        &mut workspace,
        fixture.item,
        queue::Origin::Promotion,
        fixture.ended,
    )
    .unwrap();
    job.state = queue::State::Ended;
    job.failure = Some(queue::Failure::Unsupported);
    job.reason = Some(FailureReason::MissingTool);
    workspace.put_job(&mut job).unwrap();
    let resumed = crate::promotion::resume(&mut workspace, fixture.after(1)).unwrap();
    assert_eq!(resumed.len(), 1);
    drop(workspace);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert!(fixture.progress().probe.is_some());
}

#[test]
fn an_excerpt_map_says_where_its_sound_is() {
    let dir = tempfile::tempdir().unwrap();
    let broadcast = render(SHOW);
    let whole = [Span {
        at: 0.0,
        broadcast: 0.0,
        length: 320.0,
        estimated: false,
    }];
    // The source, its media, and whether only its sound is cut.
    for (encoding, kind, sound) in [
        (
            Encoding {
                video: None,
                ..RECORDING
            },
            MediaKind::Audio,
            false,
        ),
        (Encoding { video: None, ..VOD }, MediaKind::Audio, false),
        (RECORDING, MediaKind::Video, false),
        (RECORDING, MediaKind::Video, true),
    ] {
        let source = dir.path().join(format!("{}-{kind:?}.mkv", encoding.codec));
        encode(&ffmpeg(), &broadcast, encoding, &source);
        for start in [73.3, 154.7] {
            let range = crate::promotion::Range {
                start,
                end: start + 40.0,
            };
            let cut = comparator().cut_for(&source, kind, sound, range).unwrap();
            assert!(cut.start <= start, "{cut:?}");
            let target = dir.path().join(format!("{start}-{sound}.mkv"));
            let copied = if sound { MediaKind::Audio } else { kind };
            comparator()
                .excerpt(&source, &cut, copied, &target)
                .unwrap();
            assert_eq!(
                comparator().height(&target).unwrap().is_none(),
                copied == MediaKind::Audio
            );
            let parts = [Part {
                path: &source,
                map: &whole,
            }];
            let aligned = comparator().compare(&parts, &target, &Cancel::default());
            let found = aligned.map[0].broadcast - aligned.map[0].at;
            assert!(
                (found - cut.start).abs() < 0.5,
                "{} {kind:?} {sound} at {start}: cut {cut:?}, sound at {found}",
                encoding.codec
            );
        }
    }
}

#[test]
fn the_first_run_of_a_handed_off_job_begins_watching() {
    let fixture = Fixture::handed_off(BRIEF, BRIEF_WHOLE);
    let before = Timestamp::now();
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let progress = fixture.progress();
    assert!(progress.ended >= before && progress.probe == Some(progress.ended));
    // It measured the recording's picture, so a lower VOD's save can wait.
    assert_eq!(progress.height.and_then(|height| height.pixels), Some(36));
    assert!(matches!(
        lock(&fixture.events)[..],
        [diagnostics::Promotion::Begin { .. }]
    ));
    // An item that was never recorded has nothing to promote.
    let other: ItemId = "00000000-0000-4000-8000-000000000009".parse().unwrap();
    let comparator = comparator();
    let log = |_| {};
    let promoter = Promoter {
        archive: &fixture.archive,
        workspace: &fixture.workspace,
        gate: &fixture.gate,
        comparator: &comparator,
        saver: &FakeSaver(&fixture),
        report: &|_| {},
        log: &log,
    };
    assert_eq!(
        promoter.run(other, &Cancel::default()),
        queue::Outcome::Done
    );
    assert!(lock(&fixture.workspace).promotion(other).unwrap().is_none());
}

#[test]
fn a_vod_listed_lower_waits_for_one_as_high_as_the_recording() {
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    assert_eq!(fixture.measure(), Some(36));
    // Right after processing the page lists only a lower rendition.
    assert_eq!(
        fixture.see_listing(Watch::Processed, false, Some(18), fixture.after(30)),
        []
    );
    let progress = fixture.progress();
    assert_eq!((progress.lower, progress.save), (Some(18), None));
    assert_eq!(progress.probe, Some(fixture.after(35)));
    assert_eq!(
        fixture.see_listing(Watch::Processed, false, Some(36), fixture.after(240)),
        [Purpose::Promote]
    );
    assert_eq!(fixture.progress().lower, None);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.origins(), [Origin::Vod]);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Covered)]
    );
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    fixture.assert_nothing_lost();
}

#[test]
fn a_vod_still_lower_at_the_deadline_leaves_the_recording_representative() {
    // The recorder joined 100 seconds late and lost its sound from 150 to 180.
    let mut fixture = Fixture::new(&[Take(100.0, 150.0), Mute(150.0, 180.0), Take(180.0, 320.0)]);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], LOW_VOD);
    assert_eq!(fixture.measure(), Some(36));
    let last = fixture.ended + WATCH_WINDOW;
    for at in [fixture.after(30), last - SignedDuration::from_mins(30)] {
        assert_eq!(
            fixture.see_listing(Watch::Processed, false, Some(18), at),
            []
        );
        assert!(fixture.progress().probe.is_some());
    }
    // The last read of the window saves it anyway, for what only it holds.
    assert_eq!(
        fixture.see_listing(Watch::Processed, false, Some(18), last),
        [Purpose::Promote]
    );
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.representative(), Origin::Recording);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Vod, archive::Reason::Excerpted)]
    );
    let excerpts = fixture.excerpts();
    let of = |defect| {
        (excerpts.iter())
            .find(|excerpt| excerpt.defect == Some(defect))
            .unwrap_or_else(|| panic!("no {defect:?} excerpt in {excerpts:?}"))
    };
    let start = of(DefectKind::MissingStart);
    assert_eq!(start.kind, MediaKind::Video);
    assert!(broadcast_end(&start.map) >= 100.0, "{:?}", start.map);
    // A recording's map does not show that its picture ran on across its dropout.
    let dropout = of(DefectKind::Silence);
    assert_eq!(dropout.kind, MediaKind::Video);
    assert!(
        dropout.map[0].broadcast <= 150.0 && broadcast_end(&dropout.map) >= 180.0,
        "{:?}",
        dropout.map
    );
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    fixture.assert_nothing_lost();
}

#[test]
fn a_lower_vod_with_talk_before_the_clock_stays_whole() {
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    let vod = [Other(&[(Talk(9), 8.0)]), LEAD, Take(0.0, 320.0)];
    fixture.later(Stage::Vod, &vod, LOW_VOD);
    assert_eq!(fixture.measure(), Some(36));
    let last = fixture.ended + WATCH_WINDOW;
    assert_eq!(
        fixture.see_listing(Watch::Processed, false, Some(18), last),
        [Purpose::Promote]
    );
    assert_eq!(fixture.run(), queue::Outcome::Done);
    // Only the VOD holds the talk before the broadcast clock, which no map places.
    assert_eq!(fixture.origins(), [Origin::Recording, Origin::Vod]);
    assert_eq!(fixture.representative(), Origin::Recording);
    assert!(fixture.trashed().is_empty());
    assert!(matches!(
        fixture.progress().checks[0].outcome,
        Some(Outcome::KeptBoth { why: Some(_), .. })
    ));
}

#[test]
fn a_replay_kept_whole_is_never_discarded_by_the_vod() {
    // The replay holds other sound from 200, so its check is uncertain and keeps it whole.
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    let replay = [Take(0.0, 160.0), Other(&[(Talk(9), 160.0)])];
    fixture.later(Stage::PostLive, &replay, REPLAY);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.progress().checks[0].verdict, Verdict::Uncertain);
    let _ = fixture.see(Watch::Processed, false, fixture.after(300));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.representative(), Origin::Vod);
    assert!(
        fixture.origins().contains(&Origin::PostLive),
        "{:?}",
        fixture.origins()
    );
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Covered)]
    );
    fixture.assert_nothing_lost();
}

#[test]
fn a_version_the_person_restored_is_never_discarded_again() {
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::PostLive, &whole, REPLAY);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let recording = (fixture.record().trash().iter())
        .find(|trashed| trashed.version.origin == Origin::Recording)
        .unwrap()
        .version
        .id;
    {
        let mut archive = lock(&fixture.archive);
        let _ = archive
            .restore(fixture.item, recording, &mut lock(&fixture.workspace))
            .unwrap();
    }
    let _ = fixture.see(Watch::Processed, false, fixture.after(300));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    assert!(
        (fixture.record().versions().iter()).any(|version| version.id == recording),
        "{:?}",
        fixture.trashed()
    );
    fixture.assert_nothing_lost();
}

#[test]
fn a_vod_that_holds_none_of_a_partial_recording_keeps_both_whole() {
    // The recorder joined at 200, and the VOD ends at 150, so nothing aligns.
    let mut fixture = Fixture::new(&[Take(200.0, 320.0)]);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 150.0)], VOD);
    let _ = fixture.see(Watch::Processed, false, fixture.after(30));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let check = &fixture.progress().checks[0];
    assert_eq!(check.verdict, Verdict::Uncertain, "{check:?}");
    assert_eq!(fixture.origins(), [Origin::Recording, Origin::Vod]);
    assert_eq!(fixture.representative(), Origin::Recording);
    assert!(fixture.trashed().is_empty());
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
}

#[test]
fn a_near_silent_stream_keeps_both_whole() {
    const NEAR_SILENT: &[(Sound, f64)] = &[
        (Sound::Silence, 60.0),
        (Sound::Hum, 1.0),
        (Sound::Silence, 90.0),
        (Sound::Hum, 1.0),
        (Sound::Silence, 88.0),
    ];
    let whole = [Take(0.0, 240.0)];
    let mut fixture = Fixture::of(NEAR_SILENT, &whole);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 240.0)], VOD);
    let _ = fixture.see(Watch::Processed, false, fixture.after(30));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let check = &fixture.progress().checks[0];
    assert_eq!(check.verdict, Verdict::Uncertain, "{check:?}");
    assert_eq!(fixture.origins(), [Origin::Recording, Origin::Vod]);
    assert!(fixture.trashed().is_empty());
}

#[test]
fn a_vod_aligned_only_in_its_first_half_keeps_both_whole() {
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    let vod = [LEAD, Take(0.0, 160.0), Other(&[(Talk(9), 160.0)])];
    fixture.later(Stage::Vod, &vod, VOD);
    let _ = fixture.see(Watch::Processed, false, fixture.after(30));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let check = &fixture.progress().checks[0];
    assert_eq!(check.verdict, Verdict::Uncertain, "{check:?}");
    assert_eq!(fixture.origins(), [Origin::Recording, Origin::Vod]);
    assert!(fixture.trashed().is_empty());
    // The VOD's map says where only the carried offset places it.
    let record = fixture.record();
    let vod = (record.versions().iter())
        .find(|version| version.origin == Origin::Vod)
        .unwrap();
    assert!(
        (vod.map.iter())
            .filter(|span| !span.estimated)
            .all(|span| span.broadcast + span.length <= 165.0),
        "{:?}",
        vod.map
    );
    assert!(
        (vod.map.iter()).any(|span| span.estimated && span.broadcast + span.length > 300.0),
        "{:?}",
        vod.map
    );
}

/// Saves a VOD of `vod` beside the whole recording and an imported copy that no comparison
/// reads, runs the check until the first record write stops it, then names the import the
/// representative in `item.json` outside the app.
fn named_outside_the_app_after_the_check(vod: &[Piece]) -> Fixture {
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    fixture.later(Stage::Vod, vod, VOD);
    let _ = fixture.see(Watch::Processed, false, fixture.after(5));
    let saver = FakeSaver(&fixture);
    assert_eq!(
        saver.save(fixture.item, Stage::Vod, &Cancel::default()),
        Ok(true)
    );
    let imported = {
        let mut archive = lock(&fixture.archive);
        let staged = archive
            .stage_media(MediaKind::Video, Origin::Import)
            .unwrap();
        fs::copy(&fixture.files[&Stage::Vod], staged.path()).unwrap();
        let _ = archive
            .update_item(
                fixture.item,
                Some(&staged),
                &[],
                &mut lock(&fixture.workspace),
                |_| {},
            )
            .unwrap();
        staged.version().id
    };
    lock(&fixture.archive).interrupt_at(Some(Step::RecordWritten));
    assert!(matches!(fixture.run(), queue::Outcome::Failed { .. }));
    lock(&fixture.archive).interrupt_at(None);
    assert!(fixture.trashed().is_empty());
    assert_eq!(fixture.representative(), Origin::Recording);
    let path = lock(&fixture.archive)
        .item_folder(fixture.item)
        .unwrap()
        .join("item.json");
    let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["representative"] = serde_json::Value::String(imported.to_string());
    fs::write(&path, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
    fixture
}

#[test]
fn a_plan_that_discards_overrides_a_representative_named_outside_the_app() {
    let fixture = named_outside_the_app_after_the_check(&[LEAD, Take(0.0, 320.0)]);
    assert!(fixture.progress().pending.is_some());
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.representative(), Origin::Vod);
    assert_eq!(fixture.origins(), [Origin::Import, Origin::Vod]);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Covered)]
    );
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    fixture.assert_nothing_lost();
}

#[test]
fn a_plan_that_keeps_both_whole_leaves_a_representative_named_outside_the_app() {
    let fixture = named_outside_the_app_after_the_check(&[Other(&[(Talk(9), 320.0)])]);
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.progress().checks[0].verdict, Verdict::Uncertain);
    assert_eq!(fixture.representative(), Origin::Import);
    assert_eq!(
        fixture.origins(),
        [Origin::Import, Origin::Recording, Origin::Vod]
    );
    assert!(fixture.trashed().is_empty());
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
}

#[test]
fn a_post_live_plan_waits_for_analysis_of_its_item_then_queues_the_transcript() {
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::PostLive, &whole, REPLAY);
    {
        let archive = lock(&fixture.archive);
        let mut workspace = lock(&fixture.workspace);
        workspace.set_automation(true).unwrap();
        workspace.transcript_media(fixture.item).unwrap();
        // The recording at the stream's end holds the run.
        workspace.transcript_due(&archive, fixture.item).unwrap();
        assert!(workspace.pending_transcripts().unwrap().is_empty());
    }
    let _ = fixture.see(Watch::PostLive, false, fixture.after(10));
    // A manual run on the recording is in the lane.
    let analyzing = fixture.gate.analyze(fixture.item, || true).unwrap();
    std::thread::scope(|scope| {
        let (sent, activity) = std::sync::mpsc::channel();
        let fixture = &fixture;
        let promotion = scope.spawn(move || {
            fixture.run_reporting(&|step| {
                let _ = sent.send(step);
            })
        });
        // The plan is written before it applies, and nothing changes until the gate lets it.
        while activity.recv().unwrap() != Activity::Applying(Stage::PostLive) {}
        assert!(fixture.progress().pending.is_some());
        assert_eq!(fixture.representative(), Origin::Recording);
        // The lane starts nothing more on the item while its plan waits, a manual run included.
        let record = fixture.record();
        assert!(!lock(&fixture.workspace).may_analyze(&record, true).unwrap());
        drop(analyzing);
        assert_eq!(promotion.join().unwrap(), queue::Outcome::Done);
    });
    assert_eq!(fixture.representative(), Origin::PostLive);
    assert_eq!(fixture.record().live, Some(Live::Provisional));
    let workspace = lock(&fixture.workspace);
    assert!(workspace.analysis_ready(&fixture.record()).unwrap());
    let pending = workspace.pending_transcripts().unwrap();
    assert_eq!(
        pending
            .iter()
            .map(|request| request.item)
            .collect::<Vec<_>>(),
        [fixture.item]
    );
}

/// A saver that saves the VOD as [`FakeSaver`] does, and runs `replay` with the save's cancel in
/// place of saving the post-live replay.
struct Replay<'a> {
    fixture: &'a Fixture,
    replay: &'a dyn Fn(&Cancel) -> Result<bool, SaveError>,
}

impl Saver for Replay<'_> {
    fn save(&self, item: ItemId, stage: Stage, cancel: &Cancel) -> Result<bool, SaveError> {
        match stage {
            Stage::PostLive => (self.replay)(cancel),
            Stage::Vod => FakeSaver(self.fixture).save(item, stage, cancel),
        }
    }
}

impl Fixture {
    fn run_replaying(
        &self,
        report: &dyn Fn(Activity),
        replay: &dyn Fn(&Cancel) -> Result<bool, SaveError>,
    ) -> queue::Outcome {
        let saver = Replay {
            fixture: self,
            replay,
        };
        self.promote(&saver, &Cancel::default(), report)
    }

    fn switches(&self) -> usize {
        (lock(&self.events).iter())
            .filter(|event| {
                matches!(
                    event,
                    diagnostics::Promotion::Switch {
                        reason: Watch::Processed,
                        ..
                    }
                )
            })
            .count()
    }

    fn checked_stages(&self) -> Vec<Stage> {
        (self.progress().checks.iter())
            .map(|check| check.stage)
            .collect()
    }

    fn staged(&self) -> usize {
        fs::read_dir(lock(&self.archive).root().join("staging")).map_or(0, Iterator::count)
    }
}

/// Waits for `cancel` to stop a save, as yt-dlp's process is stopped. `false` after 10 seconds.
fn stopped(cancel: &Cancel) -> bool {
    let start = Instant::now();
    while !cancel.is_cancelled() {
        if start.elapsed() > Duration::from_secs(10) {
            return false;
        }
        thread::yield_now();
    }
    true
}

#[test]
fn a_vod_processed_during_the_replays_save_is_saved_in_its_place() {
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    let activity = RefCell::new(Vec::new());
    let report = |step| activity.borrow_mut().push(step);
    let outcome = fixture.run_replaying(&report, &|cancel| {
        let partial = (lock(&fixture.archive))
            .stage_media(MediaKind::Video, Origin::PostLive)
            .unwrap();
        fs::write(partial.path(), b"partial").unwrap();
        // The monitor reads the page on its cadence while the replay saves.
        assert_eq!(
            fixture.see(Watch::Processed, false, fixture.after(10)),
            [Purpose::Promote]
        );
        assert!(stopped(cancel), "the replay's save was never stopped");
        // yt-dlp's process ends, and the save removes what it staged.
        fs::remove_file(partial.path()).unwrap();
        Ok(false)
    });
    assert_eq!(outcome, queue::Outcome::Done);
    assert_eq!(
        activity.take(),
        [
            Activity::Saving(Stage::PostLive),
            Activity::Saving(Stage::Vod),
            Activity::Comparing(Stage::Vod),
            Activity::Applying(Stage::Vod),
        ]
    );
    assert_eq!(fixture.switches(), 1);
    assert!(!lock(&fixture.events).iter().any(|event| matches!(
        event,
        diagnostics::Promotion::Save {
            stage: Stage::PostLive,
            ..
        }
    )));
    // As if the replay had never come: compared once, against the recording.
    assert_eq!(fixture.checked_stages(), [Stage::Vod]);
    assert_eq!(fixture.origins(), [Origin::Vod]);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Recording, archive::Reason::Covered)]
    );
    let progress = fixture.progress();
    assert_eq!(progress.failures.post_live, 0);
    assert_eq!(progress.save, None);
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    assert_eq!(fixture.staged(), 0);
    fixture.assert_nothing_lost();
}

#[test]
fn a_replay_save_that_fails_while_the_vod_waits_lower_counts_a_failure() {
    let fixture = Fixture::brief();
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    let outcome = fixture.run_replaying(&|_| {}, &|_| {
        let _ = fixture.see(Watch::PostLive, false, fixture.after(10));
        let _ = fixture.see(Watch::Unprocessed, false, fixture.after(15));
        // Listed only below the recording's height, the VOD queues no save.
        let _ = fixture.see_listing(Watch::Processed, false, Some(18), fixture.after(20));
        failed(FailureReason::Transient)
    });
    assert_eq!(outcome, queue::Outcome::Done);
    assert_eq!(fixture.switches(), 0);
    let progress = fixture.progress();
    assert_eq!(progress.failures.post_live, 1);
    assert_eq!(progress.lower, Some(18));
    assert_eq!(progress.save, None);
    assert!(progress.probe.is_some());
    assert_eq!(fixture.origins(), [Origin::Recording]);
}

#[test]
fn a_replay_save_that_fails_once_the_vod_is_queued_gives_way_to_it() {
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    // The replay's fragments fail as the page turns to the VOD, before the stop arrives.
    let outcome = fixture.run_replaying(&|_| {}, &|_| {
        let _ = fixture.see(Watch::Processed, false, fixture.after(10));
        failed(FailureReason::Transient)
    });
    assert_eq!(outcome, queue::Outcome::Done);
    assert_eq!(fixture.switches(), 1);
    assert_eq!(fixture.progress().failures.post_live, 0);
    assert_eq!(fixture.checked_stages(), [Stage::Vod]);
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    fixture.assert_nothing_lost();
}

#[test]
fn a_rate_limited_replay_save_backs_off_before_the_queued_vod() {
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    let outcome = fixture.run_replaying(&|_| {}, &|_| {
        let _ = fixture.see(Watch::Processed, false, fixture.after(10));
        failed(FailureReason::Limited)
    });
    assert!(matches!(
        outcome,
        queue::Outcome::Failed {
            reason: FailureReason::Limited,
            ..
        }
    ));
    assert_eq!(fixture.switches(), 0);
    assert_eq!(fixture.progress().save, Some(Stage::Vod));
    // The queue runs the job again after its backoff, and it saves the VOD.
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.checked_stages(), [Stage::Vod]);
    assert_eq!(fixture.origins(), [Origin::Vod]);
}

#[test]
fn a_crash_while_switching_saves_only_the_vod_and_drops_the_replays_folder() {
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::PostLive, &whole, REPLAY);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    // The app quit while the replay saved, after a read showed the processed VOD, before the
    // save's stop removed yt-dlp's folder.
    let _ = fixture.see(Watch::Processed, false, fixture.after(10));
    let staging = lock(&fixture.archive).root().join("staging");
    let work = staging.join("replay-work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("media.f399.mp4.part"), b"partial").unwrap();
    // The next launch opens the Archive.
    let cleared = lock(&fixture.archive).leftovers().unwrap().clear();
    assert_eq!(cleared.entries, 1);
    let mut workspace = lock(&fixture.workspace);
    let mut job = (workspace.job(fixture.item, Purpose::Promote))
        .unwrap()
        .unwrap();
    job.state = queue::State::Done;
    workspace.put_job(&mut job).unwrap();
    let resumed = crate::promotion::resume(&mut workspace, fixture.after(11)).unwrap();
    assert_eq!(resumed.len(), 1);
    drop(workspace);
    let activity = RefCell::new(Vec::new());
    let report = |step| activity.borrow_mut().push(step);
    assert_eq!(fixture.run_reporting(&report), queue::Outcome::Done);
    assert_eq!(
        activity.take(),
        [
            Activity::Saving(Stage::Vod),
            Activity::Comparing(Stage::Vod),
            Activity::Applying(Stage::Vod),
        ]
    );
    assert_eq!(fixture.checked_stages(), [Stage::Vod]);
    assert_eq!(fixture.origins(), [Origin::Vod]);
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    assert_eq!(fixture.staged(), 0);
    fixture.assert_nothing_lost();
}

#[test]
fn a_replay_saved_before_its_stop_arrives_is_compared_before_the_vod() {
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::PostLive, &whole, REPLAY);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 320.0)], VOD);
    let _ = fixture.see(Watch::PostLive, false, fixture.after(5));
    let outcome = fixture.run_replaying(&|_| {}, &|cancel| {
        let saved = FakeSaver(&fixture).save(fixture.item, Stage::PostLive, cancel);
        // The page shows the VOD after the replay joined the item, before the save returns.
        let _ = fixture.see(Watch::Processed, false, fixture.after(10));
        assert!(stopped(cancel));
        saved
    });
    assert_eq!(outcome, queue::Outcome::Done);
    assert_eq!(fixture.switches(), 0);
    assert_eq!(fixture.checked_stages(), [Stage::PostLive, Stage::Vod]);
    assert_eq!(fixture.origins(), [Origin::Vod]);
    assert_eq!(
        fixture.trashed(),
        [
            (Origin::Recording, archive::Reason::Covered),
            (Origin::PostLive, archive::Reason::Covered),
        ]
    );
    assert_eq!(fixture.settled(), SettleReason::VodCompared);
    fixture.assert_nothing_lost();
}

/// A capture that joined seconds before the end leaves a fragment, which the replay replaces. The
/// live edge that a capture joins at reaches about 20 seconds back, and its place on the broadcast
/// clock can be a second or two off.
#[test]
fn a_replay_replaces_the_seconds_a_late_recording_caught() {
    thread::scope(|scope| {
        for off in [0.0, 1.2, -2.4] {
            scope.spawn(move || {
                let mut fixture = Fixture::handed_off(SHOW, &[Take(296.0, 320.0)]);
                fixture.later(Stage::PostLive, &[Take(0.0, 320.0)], REPLAY);
                {
                    let mut archive = lock(&fixture.archive);
                    let mut workspace = lock(&fixture.workspace);
                    let _ = archive
                        .update_item(fixture.item, None, &[], &mut workspace, |item| {
                            let version = item.versions()[0].clone();
                            let mut map = version.map;
                            map[0].broadcast += off;
                            assert!(item.set_map(version.id, map));
                        })
                        .unwrap();
                    let _begun = begin_after_capture(
                        &archive,
                        &mut workspace,
                        fixture.item,
                        true,
                        fixture.ended,
                    )
                    .unwrap();
                }
                assert_eq!(fixture.run(), queue::Outcome::Done);
                assert_eq!(fixture.origins(), [Origin::PostLive], "{off}");
                assert_eq!(
                    fixture.trashed(),
                    [(Origin::Recording, archive::Reason::Covered)]
                );
            });
        }
    });
}
