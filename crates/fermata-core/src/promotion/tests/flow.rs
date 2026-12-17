//! Promotion of fabricated live items from end to end: generated media, fake watch pages, and a
//! fake saver in place of yt-dlp. Every case checks that nothing audible was lost.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use jiff::{SignedDuration, Timestamp};
use tempfile::TempDir;

use super::synth::{Encoding, Sound, encode, render};
use super::{Piece, assemble, comparator, ffmpeg};
use crate::MediaKind;
use crate::archive::{
    self, Archive, Channel, Download, Item, ItemId, Live, Origin, SourceId, Span, Step,
};
use crate::diagnostics;
use crate::import::Cancel;
use crate::index::Workspace;
use crate::promotion::audio::{self, Track};
use crate::promotion::reference::{AUDIBLE, Reference};
use crate::promotion::watch::{Probe, WATCH_WINDOW, Watch};
use crate::promotion::{
    Budget, Outcome, Part, Promoter, SaveError, Saver, SettleReason, Stage, Verdict, begin, frames,
    observe, settle_now, time,
};
use crate::queue::{self, Purpose};
use crate::youtube::download::FailureReason;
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
const RECORDING: Encoding = Encoding {
    codec: "aac",
    bitrate: "64k",
    video: true,
};
const REPLAY: Encoding = Encoding {
    codec: "aac",
    bitrate: "128k",
    video: true,
};
const VOD: Encoding = Encoding {
    codec: "libopus",
    bitrate: "96k",
    video: true,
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
            .add_download(item, &staged, &download, &[], workspace, |_| {})
            .unwrap();
        Ok(true)
    }
}

impl Fixture {
    /// A provisional live item whose recording takes `pieces` of the show, watched since its
    /// broadcast ended.
    fn new(pieces: &[Piece]) -> Self {
        let fixture = Self::handed_off(pieces);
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

    /// The item as P18 hands it off: provisional, with a mapped recording, and not watched yet.
    fn handed_off(pieces: &[Piece]) -> Self {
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
        let broadcast = render(SHOW);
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

    fn after(&self, minutes: i64) -> Timestamp {
        self.ended + SignedDuration::from_mins(minutes)
    }

    /// Reads the watch page as `watch` at `at`, and returns the purposes of the jobs it queued.
    fn see(&self, watch: Watch, chat_replay: bool, at: Timestamp) -> Vec<Purpose> {
        let archive = lock(&self.archive);
        let probe = Probe { watch, chat_replay };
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
        let comparator = comparator();
        let saver = FakeSaver(self);
        let log = |event| lock(&self.events).push(event);
        Promoter {
            archive: &self.archive,
            workspace: &self.workspace,
            comparator: &comparator,
            saver: &saver,
            log: &log,
        }
        .run(self.item, &Cancel::default())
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
            .map(|version| {
                (
                    decode(&self.path(&version.file_name())),
                    version.map.clone(),
                )
            })
            .collect();
        let tracks: Vec<Track> = kept.iter().map(|(track, _)| track.clone()).collect();
        let maps: Vec<&[Span]> = kept.iter().map(|(_, map)| map.as_slice()).collect();
        let reference = Reference::new(&tracks, &maps, 1e6).unwrap();
        for trashed in record.trash() {
            let track = decode(&self.path(&trashed.version.file_name()));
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
    assert_eq!(fixture.run(), queue::Outcome::Done);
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
    let start = excerpt.map[0].broadcast;
    let end = excerpt
        .map
        .last()
        .map(|span| span.broadcast + span.length)
        .unwrap();
    assert!(start <= 150.0 && end >= 180.0, "{start}..{end}");
    // Keyframes are 6 seconds apart, and the excerpt holds no more than it must.
    assert!(start >= 140.0 && end <= 190.0, "{start}..{end}");
    // The excerpt's sound is where its map says.
    let recording = &record.trash()[0].version;
    let recording_path = fixture.path(&recording.file_name());
    let parts = [Part {
        path: &recording_path,
        map: &recording.map,
    }];
    let aligned = comparator().compare(
        &parts,
        &fixture.path(&excerpt.file_name()),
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
fn a_cut_vod_goes_to_the_trash_when_the_recording_holds_all_of_it() {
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
    assert_eq!(fixture.representative(), Origin::Recording);
    assert_eq!(fixture.trashed(), [(Origin::Vod, archive::Reason::Covered)]);
    assert!(fixture.record().versions()[0].map.len() == 1);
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
    let fixture = Fixture::new(&[Take(0.0, 320.0)]);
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
    let fixture = Fixture::new(&[Take(0.0, 320.0)]);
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
    let whole = [Take(0.0, 320.0)];
    let mut fixture = Fixture::new(&whole);
    fixture.later(Stage::PostLive, &whole, REPLAY);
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
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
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
            .join(recording.file_name())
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
    let fixture = Fixture::new(&[Take(0.0, 320.0)]);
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
        let comparator = comparator();
        let log = |event| lock(&self.events).push(event);
        Promoter {
            archive: &self.archive,
            workspace: &self.workspace,
            comparator: &comparator,
            saver: &Hook(hook),
            log: &log,
        }
        .run(self.item, cancel)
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
        assert!(vod.map.len() == 1 && (vod.map[0].at - vod.map[0].broadcast - 1.5).abs() < 0.5);
        fixture.assert_nothing_lost();
    }
}

#[test]
fn sound_only_the_losing_vod_holds_over_a_dropout_is_excerpted() {
    // The recording lost its sound from 20 to 50, and the VOD ends at 250.
    let mut fixture = Fixture::new(&[Take(0.0, 20.0), Mute(20.0, 50.0), Take(50.0, 320.0)]);
    fixture.later(Stage::Vod, &[LEAD, Take(0.0, 250.0)], VOD);
    let _ = fixture.see(Watch::Processed, false, fixture.after(5));
    assert_eq!(fixture.run(), queue::Outcome::Done);
    assert_eq!(fixture.representative(), Origin::Recording);
    assert_eq!(fixture.origins(), [Origin::Excerpt, Origin::Recording]);
    assert_eq!(
        fixture.trashed(),
        [(Origin::Vod, archive::Reason::Excerpted)]
    );
    let record = fixture.record();
    let excerpt = (record.versions().iter())
        .find(|version| version.origin == Origin::Excerpt)
        .unwrap();
    let start = excerpt.map[0].broadcast;
    let end = (excerpt.map.last())
        .map(|span| span.broadcast + span.length)
        .unwrap();
    assert!(
        start <= 20.0 && end >= 50.0 && end - start < 50.0,
        "{start}..{end}"
    );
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
    let fixture = Fixture::new(&[Take(0.0, 320.0)]);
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
    let fixture = Fixture::new(&[Take(0.0, 320.0)]);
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
    let mut fixture = Fixture::new(&[Take(0.0, 320.0)]);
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
    let fixture = Fixture::new(&[Take(0.0, 320.0)]);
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
fn an_excerpt_map_says_where_its_sound_is() {
    let dir = tempfile::tempdir().unwrap();
    let broadcast = render(SHOW);
    let whole = [Span {
        at: 0.0,
        broadcast: 0.0,
        length: 320.0,
    }];
    for (encoding, kind) in [
        (
            Encoding {
                video: false,
                ..RECORDING
            },
            MediaKind::Audio,
        ),
        (
            Encoding {
                video: false,
                ..VOD
            },
            MediaKind::Audio,
        ),
        (RECORDING, MediaKind::Video),
    ] {
        let source = dir.path().join(format!("{}-{kind:?}.mkv", encoding.codec));
        encode(&ffmpeg(), &broadcast, encoding, &source);
        for start in [73.3, 154.7] {
            let range = crate::promotion::Range {
                start,
                end: start + 40.0,
            };
            let cut = comparator().cut_for(&source, kind, range).unwrap();
            assert!(cut.start <= start, "{cut:?}");
            let target = dir.path().join(format!("{start}.mkv"));
            comparator().excerpt(&source, &cut, &target).unwrap();
            let parts = [Part {
                path: &source,
                map: &whole,
            }];
            let aligned = comparator().compare(&parts, &target, &Cancel::default());
            let found = aligned.map[0].broadcast - aligned.map[0].at;
            assert!(
                (found - cut.start).abs() < 0.5,
                "{} {kind:?} at {start}: cut {cut:?}, sound at {found}",
                encoding.codec
            );
        }
    }
}

#[test]
fn the_first_run_of_a_handed_off_job_begins_watching() {
    let fixture = Fixture::handed_off(&[Take(0.0, 320.0)]);
    let before = Timestamp::now();
    assert_eq!(fixture.run(), queue::Outcome::Done);
    let progress = fixture.progress();
    assert!(progress.ended >= before && progress.probe == Some(progress.ended));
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
        comparator: &comparator,
        saver: &FakeSaver(&fixture),
        log: &log,
    };
    assert_eq!(
        promoter.run(other, &Cancel::default()),
        queue::Outcome::Done
    );
    assert!(lock(&fixture.workspace).promotion(other).unwrap().is_none());
}
