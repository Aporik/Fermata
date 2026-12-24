//! Recordings of a local live HLS stream, received by ffmpeg as yt-dlp's downloader would.

mod hls;
mod jobs;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use tempfile::TempDir;

use self::hls::{First, Mode, SEGMENT, Stream};
use super::capture::{Capture, Ffmpeg, YtDlp};
use super::probe::{Airing, Probe, Probed, Replay, Status, Unknown};
use super::recorder::{Config, Control, Ended, Event, PartEnd, Target, record};
use super::{Finalized, finalize, part};
use crate::MediaKind;
use crate::archive::{Archive, Channel, Item, ItemId, Live, Origin, SourceId, Span};
use crate::index::Workspace;
use crate::lock;
use crate::process::bundled;
use crate::test_media::{ffmpeg, ffprobe};
use crate::youtube::chat::live::Store;
use crate::youtube::download::Quality;

struct Shared {
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
}

impl Store for Shared {
    fn archive(&self) -> &Mutex<Archive> {
        &self.archive
    }

    fn workspace(&self) -> &Mutex<Workspace> {
        &self.workspace
    }
}

/// A disposable Archive and Workspace with one channel.
struct Fixture {
    shared: Arc<Shared>,
    channel: crate::archive::ChannelId,
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            shared: Arc::new(Shared {
                archive: Mutex::new(archive),
                workspace: Mutex::new(workspace),
            }),
            channel: channel.id(),
            dir,
        }
    }

    fn item(&self, video: &str) -> ItemId {
        let item = Item::new("Live", Some(SourceId::youtube(video)));
        let mut archive = lock(&self.shared.archive);
        let mut workspace = lock(&self.shared.workspace);
        let _ = archive
            .create_item(self.channel, &item, None, &[], &mut workspace)
            .unwrap();
        item.id()
    }

    fn folder(&self, item: ItemId) -> PathBuf {
        lock(&self.shared.archive)
            .item_folder(item)
            .unwrap()
            .join(part::FOLDER)
    }

    /// Makes a stream's segments in a folder of its own, and airs it until it has a few.
    fn stream(&self, name: &str, seconds: u32, window: Option<usize>) -> Arc<Stream> {
        self.stream_with(name, seconds, window, None)
    }

    fn stream_with(
        &self,
        name: &str,
        seconds: u32,
        window: Option<usize>,
        pair: Option<First>,
    ) -> Arc<Stream> {
        let folder = self.dir.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let stream = Stream::start(&ffmpeg(), &folder, seconds, window, pair);
        stream.wait_for(3.0);
        stream
    }

    /// The capture the app runs, with yt-dlp's generic extractor reading the local `playlist`.
    fn yt_dlp(&self, playlist: &str) -> Box<YtDlp> {
        let tools = crate::test_tools();
        let mut capture = YtDlp::new(
            bundled(&tools, "yt-dlp").expect("bundled yt-dlp"),
            &tools,
            Quality::Best,
            self.dir.path().join("temp"),
            None,
        )
        .expect("bundled tools");
        capture.page = format!("{playlist}?v=");
        Box::new(capture)
    }

    fn finalize(&self, item: ItemId) -> Vec<Finalized> {
        finalize(&*self.shared, &crate::test_tools(), item, MediaKind::Video).unwrap()
    }

    /// The file of the item's first version.
    fn version(&self, item: ItemId) -> PathBuf {
        let archive = lock(&self.shared.archive);
        let entry = &archive.catalog().items[&item];
        let version = entry.record.versions()[0].file_name();
        archive.root().join(&entry.folder).join(version)
    }

    /// The item's recording versions, by their place on the broadcast clock.
    fn spans(&self, item: ItemId) -> Vec<Span> {
        let archive = lock(&self.shared.archive);
        let record = &archive.catalog().items[&item].record;
        assert_eq!(record.live, Some(Live::Provisional));
        let mut spans: Vec<Span> = record
            .versions()
            .iter()
            .map(|version| {
                assert_eq!(version.origin, Origin::Recording);
                assert_eq!(version.map.len(), 1, "one span per part");
                version.map[0]
            })
            .collect();
        spans.sort_by(|a, b| a.broadcast.total_cmp(&b.broadcast));
        spans
    }
}

fn config() -> Config {
    Config {
        first_output: Duration::from_secs(8),
        stall: Duration::from_secs(3),
        // Past the stall, so only the tests of it ask while a part runs.
        ask: Duration::from_secs(60),
        retries: [Duration::from_millis(300); 5],
        confirm: Duration::from_millis(500),
        tick: Duration::from_millis(200),
        give_up: Duration::from_secs(3),
        tolerance: Duration::from_secs(2),
    }
}

/// Answers as the watch page of a stream would: live while it airs, even while its media fails,
/// ended once it ends, and gone once it turns private. `script` answers first.
struct Page {
    stream: Arc<Stream>,
    dvr: bool,
    script: Mutex<VecDeque<Status>>,
    probes: Mutex<Vec<Status>>,
    /// The stream goes on while a probe is answered.
    resumes: bool,
}

impl Page {
    fn new(stream: &Arc<Stream>, dvr: bool) -> Self {
        Self {
            stream: Arc::clone(stream),
            dvr,
            script: Mutex::default(),
            probes: Mutex::default(),
            resumes: false,
        }
    }

    fn airing(&self) -> Airing {
        Airing {
            start: Some(self.stream.start),
            dvr: Some(self.dvr),
            segment: Some(SEGMENT),
            hls_manifest: Some(self.stream.url.clone()),
        }
    }
}

impl Probe for Page {
    fn probe(&self, _: &str, signed_in: bool, _: &dyn Fn() -> bool) -> Option<Probed> {
        let status = lock(&self.script)
            .pop_front()
            .unwrap_or_else(|| match self.stream.mode() {
                Mode::Live | Mode::Frozen | Mode::Outage | Mode::Hang => {
                    Status::Live(self.airing())
                }
                Mode::Ended => Status::Ended(Replay::PostLive),
                Mode::Private => Status::Gone { private: true },
            });
        lock(&self.probes).push(status.clone());
        if self.resumes {
            self.stream.set(Mode::Live);
            self.stream.wait_more(3.0);
        }
        Some(Probed {
            status,
            start: Timestamp::now(),
            took: Duration::ZERO,
            http: Some(200),
            sent: true,
            signed_in,
            backoff_until: None,
        })
    }
}

/// What a recording reported, without its borrowed probes.
#[derive(Clone, Debug, PartialEq)]
enum Seen {
    Started(u32, i64),
    Broadcast(u32, f64),
    Ended(u32, u64, PartEnd),
    Gap(f64, f64),
    Unplaced(u32),
    Probed,
}

/// What a recording reported so far.
#[derive(Default)]
struct Log {
    seen: Mutex<Vec<Seen>>,
    changed: Condvar,
}

impl Log {
    fn push(&self, seen: Seen) {
        lock(&self.seen).push(seen);
        self.changed.notify_all();
    }

    /// Waits until `done` holds for what was reported.
    fn wait(&self, what: &str, done: impl Fn(&[Seen]) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        let mut seen = lock(&self.seen);
        while !done(&seen) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // Panics without the lock, so the recording can still report while it stops.
                let report = format!("never {what}: {:?}", *seen);
                drop(seen);
                panic!("{report}");
            }
            seen = self.changed.wait_timeout(seen, left).unwrap().0;
        }
    }
}

/// How long a test waits for a recording to report something or to end.
const PATIENCE: Duration = Duration::from_secs(60);

/// A recording running on its own thread. Dropping it stops the recording, so a failed test
/// leaves no capture running.
struct Running {
    control: Arc<Control>,
    log: Arc<Log>,
    thread: Option<JoinHandle<Ended>>,
    /// Disconnects once the recording's thread ends, by return or panic.
    alive: Receiver<()>,
}

impl Running {
    /// Records with ffmpeg reading the playlist.
    fn start(fixture: &Fixture, item: ItemId, stream: &Arc<Stream>, page: Arc<Page>) -> Self {
        let capture = Ffmpeg {
            ffmpeg: ffmpeg(),
            playlist: stream.url.clone(),
        };
        Self::with(fixture, item, page, Box::new(capture), config())
    }

    fn with(
        fixture: &Fixture,
        item: ItemId,
        page: Arc<Page>,
        capture: Box<dyn Capture>,
        config: Config,
    ) -> Self {
        let (folder, pin) = lock(&fixture.shared.archive).pin_folder(item).unwrap();
        let target = Target {
            item,
            video: "local".into(),
            folder: folder.join(part::FOLDER),
            pin,
            signed_in: false,
            airing: page.airing(),
        };
        let control = Arc::new(Control::default());
        let log = Arc::new(Log::default());
        let (running, alive) = mpsc::channel();
        let thread = {
            let (control, log) = (Arc::clone(&control), Arc::clone(&log));
            thread::spawn(move || {
                let _running: Sender<()> = running;
                let mut observe = |event: Event<'_>| {
                    log.push(match event {
                        Event::Started { part, index } => Seen::Started(part, index),
                        Event::Broadcast { part, at } => Seen::Broadcast(part, at),
                        Event::Ended {
                            part, bytes, end, ..
                        } => Seen::Ended(part, bytes, end),
                        Event::Gap { from, to } => Seen::Gap(from, to),
                        Event::Unplaced { part, .. } => Seen::Unplaced(part),
                        Event::Probed(_) => Seen::Probed,
                    });
                };
                record(&target, &*capture, &*page, &control, &config, &mut observe).unwrap()
            })
        };
        Self {
            control,
            log,
            thread: Some(thread),
            alive,
        }
    }

    /// Waits until part `number` has found its place on the broadcast clock.
    fn wait_for_part(&self, number: u32) {
        self.log.wait(&format!("placed part {number}"), |seen| {
            seen.iter()
                .any(|seen| matches!(seen, Seen::Broadcast(part, _) if *part == number))
        });
    }

    /// Waits until part `number` has ended.
    fn wait_for_end(&self, number: u32) -> PartEnd {
        let mut end = None;
        self.log.wait(&format!("ended part {number}"), |seen| {
            seen.iter()
                .any(|seen| matches!(seen, Seen::Ended(part, ..) if *part == number))
        });
        for seen in lock(&self.log.seen).iter() {
            if let Seen::Ended(part, _, how) = seen
                && *part == number
            {
                end = Some(*how);
            }
        }
        end.unwrap()
    }

    /// Waits until part `number` has started and its place comes from the wall clock, which an
    /// unplaced part reports only once it ends.
    fn wait_for_unplaced(&self, number: u32) {
        self.log.wait(&format!("unplaced part {number}"), |seen| {
            seen.iter()
                .any(|seen| matches!(seen, Seen::Unplaced(part) if *part == number))
        });
    }

    /// Waits until the recording ends by itself.
    fn join(mut self) -> (Ended, Vec<Seen>) {
        let thread = self.thread.take().unwrap();
        if !self.ended_within(PATIENCE) {
            self.control.stop();
            let stopped = self.ended_within(PATIENCE);
            let seen = lock(&self.log.seen).clone();
            let how = if stopped { "" } else { ", even when stopped" };
            panic!("the recording never ended{how}: {seen:?}");
        }
        let ended = thread.join().unwrap();
        (ended, lock(&self.log.seen).clone())
    }

    /// Whether the recording's thread ends within `wait`.
    fn ended_within(&self, wait: Duration) -> bool {
        !matches!(
            self.alive.recv_timeout(wait),
            Err(RecvTimeoutError::Timeout)
        )
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.thread.take().is_some() {
            self.control.stop();
            let _ = self.ended_within(PATIENCE);
        }
    }
}

fn starts(seen: &[Seen]) -> Vec<i64> {
    seen.iter()
        .filter_map(|seen| match seen {
            Seen::Started(_, index) => Some(*index),
            _ => None,
        })
        .collect()
}

fn gaps(seen: &[Seen]) -> Vec<(f64, f64)> {
    seen.iter()
        .filter_map(|seen| match seen {
            Seen::Gap(from, to) => Some((*from, *to)),
            _ => None,
        })
        .collect()
}

/// Parts in a row overlap, or touch within a segment.
fn assert_no_holes(spans: &[Span]) {
    for pair in spans.windows(2) {
        let end = pair[0].broadcast + pair[0].length;
        assert!(
            pair[1].broadcast <= end + SEGMENT,
            "a hole between {:?} and {:?}",
            pair[0],
            pair[1]
        );
    }
}

fn saved(finalized: &[Finalized]) -> usize {
    finalized
        .iter()
        .inspect(|finalized| assert!(finalized.outcome.is_ok(), "{finalized:?}"))
        .count()
}

#[test]
fn a_late_start_records_from_the_playlist_start() {
    let fixture = Fixture::new();
    let item = fixture.item("late");
    let stream = fixture.stream("late", 40, None);
    stream.wait_for(6.0);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_for(10.0);
    stream.set(Mode::Ended);
    let (ended, seen) = running.join();
    assert_eq!(ended, Ended::Stream(Replay::PostLive));
    assert_eq!(starts(&seen), [0]);
    assert!(seen.contains(&Seen::Broadcast(1, 0.0)), "{seen:?}");
    // The replay settled the end with one page.
    assert_eq!(lock(&page.probes).len(), 1);

    assert_eq!(saved(&fixture.finalize(item)), 1);
    let spans = fixture.spans(item);
    assert_eq!(spans[0].broadcast, 0.0);
    assert!(spans[0].length >= 9.0, "{spans:?}");
    assert!(!fixture.folder(item).exists(), "finalized parts leave");
}

#[test]
fn yt_dlp_writes_each_part_into_the_item_folder() {
    let fixture = Fixture::new();
    let item = fixture.item("yt-dlp");
    let stream = fixture.stream("yt-dlp", 40, None);
    stream.wait_for(5.0);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::with(
        &fixture,
        item,
        Arc::clone(&page),
        fixture.yt_dlp(&stream.url),
        // On a busy PC, yt-dlp alone takes longer to start than the limits of the other tests.
        Config::default(),
    );
    running.wait_for_part(1);
    stream.wait_more(5.0);
    // A stop kills yt-dlp, which must have written into the item folder all along.
    running.control.stop();
    let (ended, seen) = running.join();
    assert_eq!(ended, Ended::Stopped);
    assert_eq!(starts(&seen), [0]);
    assert!(seen.contains(&Seen::Broadcast(1, 0.0)), "{seen:?}");

    assert_eq!(saved(&fixture.finalize(item)), 1);
    let spans = fixture.spans(item);
    assert_eq!(spans[0].broadcast, 0.0);
    assert!(spans[0].length >= 5.0, "{spans:?}");
}

/// Seconds from the first picture of `file` to its first sound.
fn sound_after_picture(file: &Path) -> f64 {
    let first = |stream: &str| {
        let output = std::process::Command::new(ffprobe())
            .args(["-v", "error", "-select_streams", stream])
            .args(["-show_entries", "packet=pts_time", "-of", "csv=p=0"])
            .arg(file)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.trim_end_matches(',').parse::<f64>().ok())
            .reduce(f64::min)
            .unwrap_or_else(|| panic!("{} has no {stream}", file.display()))
    };
    first("a:0") - first("v:0")
}

/// With DVR on, only the playlists of the picture alone and the sound alone reach the broadcast's
/// start, and they can open a segment apart.
#[test]
fn a_late_start_with_dvr_reaches_the_broadcast_start_with_picture_and_sound_in_sync() {
    let cases = [
        ("sound-later", First { video: 0, audio: 1 }, SEGMENT),
        ("picture-later", First { video: 1, audio: 0 }, -SEGMENT),
    ];
    each(cases, |(name, first, offset)| {
        let fixture = Fixture::new();
        let item = fixture.item(name);
        let stream = fixture.stream_with(name, 60, Some(4), Some(first));
        stream.wait_for(10.0);
        let running = Running::with(
            &fixture,
            item,
            Arc::new(Page::new(&stream, true)),
            fixture.yt_dlp(&stream.master),
            Config::default(),
        );
        running.wait_for_part(1);
        stream.wait_more(3.0);
        running.control.stop();
        let (_, seen) = running.join();
        assert!(seen.contains(&Seen::Broadcast(1, 0.0)), "{name}: {seen:?}");
        let part = part::list(&fixture.folder(item)).unwrap().remove(0);
        let in_part = sound_after_picture(&part.media.unwrap());
        assert!((in_part - offset).abs() < 0.1, "{name}: {in_part}");

        assert_eq!(saved(&fixture.finalize(item)), 1);
        let spans = fixture.spans(item);
        assert_eq!(spans[0].broadcast, 0.0);
        assert!(spans[0].length >= 9.0, "{name}: {spans:?}");
        let in_version = sound_after_picture(&fixture.version(item));
        assert!((in_version - offset).abs() < 0.1, "{name}: {in_version}");
    });
}

/// The playlists with DVR off list only the newest segments, so a recording starts at the first
/// one listed.
#[test]
fn a_late_start_without_dvr_records_from_the_window_start() {
    let fixture = Fixture::new();
    let item = fixture.item("edge");
    let stream = fixture.stream("edge", 40, Some(4));
    stream.wait_for(8.0);
    let page = Arc::new(Page::new(&stream, false));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_for(12.0);
    stream.set(Mode::Ended);
    let (ended, seen) = running.join();
    assert_eq!(ended, Ended::Stream(Replay::PostLive));
    assert_eq!(starts(&seen), [0]);

    assert_eq!(saved(&fixture.finalize(item)), 1);
    let spans = fixture.spans(item);
    assert!(spans[0].broadcast >= 4.0, "{spans:?}");
    // The span starts where its first segment's sequence says.
    assert_eq!(spans[0].broadcast.fract(), 0.0);
}

/// A DVR window shorter than what aired: the first segment's sequence is past 0, and the start
/// that the window no longer holds is a gap.
#[test]
fn a_dvr_window_shorter_than_the_broadcast_records_its_missing_start_as_a_gap() {
    let fixture = Fixture::new();
    let item = fixture.item("window");
    let stream = fixture.stream("window", 40, Some(4));
    stream.wait_for(10.0);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_for(14.0);
    stream.set(Mode::Ended);
    let (ended, seen) = running.join();
    assert_eq!(ended, Ended::Stream(Replay::PostLive));
    assert_eq!(starts(&seen), [0]);

    assert_eq!(saved(&fixture.finalize(item)), 1);
    let spans = fixture.spans(item);
    assert!(spans[0].broadcast >= 4.0, "{spans:?}");
    assert_eq!(gaps(&seen), [(0.0, spans[0].broadcast)], "{seen:?}");
    // Reported once the part is placed, not when it ends, which may be hours later.
    let gap = seen.iter().position(|seen| matches!(seen, Seen::Gap(..)));
    let ended = seen.iter().position(|seen| matches!(seen, Seen::Ended(..)));
    assert!(gap < ended, "{seen:?}");
}

#[test]
fn an_outage_reconnects_with_an_overlapping_backfill() {
    let fixture = Fixture::new();
    let item = fixture.item("outage");
    let stream = fixture.stream("outage", 60, None);
    let page = Arc::new(Page::new(&stream, true));
    // A probe that cannot tell, as a sign-in page without a private message, reconnects too.
    lock(&page.script).push_back(Status::Unknown(Unknown::SignIn));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_more(3.0);
    // The network goes quiet, which only the watchdog notices, then refuses for a while.
    stream.set(Mode::Hang);
    assert_eq!(running.wait_for_end(1), PartEnd::Stalled);
    stream.set(Mode::Outage);
    stream.wait_more(3.0);
    stream.set(Mode::Live);
    running.wait_for_part(2);
    stream.wait_more(4.0);
    stream.set(Mode::Ended);
    let (ended, seen) = running.join();
    assert_eq!(ended, Ended::Stream(Replay::PostLive));
    let starts = starts(&seen);
    assert_eq!(starts[0], 0);
    assert!(starts[1..].iter().all(|index| *index < -10), "{starts:?}");
    assert!(gaps(&seen).is_empty(), "{seen:?}");

    let finalized = fixture.finalize(item);
    assert_eq!(saved(&finalized), 2);
    let spans = fixture.spans(item);
    assert_no_holes(&spans);
    assert!(
        spans[1].broadcast < spans[0].broadcast + spans[0].length,
        "{spans:?}"
    );
}

/// Asks after a second without media, and never counts a part as stalled within a test.
fn asking() -> Config {
    Config {
        ask: Duration::from_secs(1),
        stall: Duration::from_secs(60),
        first_output: Duration::from_secs(60),
        ..config()
    }
}

fn ask_while_running(fixture: &Fixture, item: ItemId, page: &Arc<Page>) -> Running {
    let capture = Ffmpeg {
        ffmpeg: ffmpeg(),
        playlist: page.stream.url.clone(),
    };
    Running::with(fixture, item, Arc::clone(page), Box::new(capture), asking())
}

#[test]
fn a_part_that_receives_nothing_ends_once_its_page_settles_the_end() {
    let settled = Status::Ended(Replay::PostLive);
    let processed = Status::Ended(Replay::Processed);
    let unsettled = Status::Ended(Replay::None);
    let unknown = Status::Unknown(Unknown::Network);
    let cases = [
        ("replay", vec![settled], Replay::PostLive),
        ("processed", vec![processed], Replay::Processed),
        // YouTube has shown such a page for a stream that went on, so two in a row must agree.
        (
            "ended",
            vec![unsettled.clone(), unknown, unsettled.clone(), unsettled],
            Replay::None,
        ),
    ];
    each(cases, |(name, pages, ended)| {
        let fixture = Fixture::new();
        let item = fixture.item(name);
        let stream = fixture.stream(name, 40, None);
        let page = Arc::new(Page::new(&stream, true));
        lock(&page.script).extend(pages.clone());
        let running = ask_while_running(&fixture, item, &page);
        running.wait_for_part(1);
        stream.wait_more(4.0);
        assert_eq!(lock(&page.probes).len(), 0, "media arrives");
        stream.set(Mode::Hang);
        let (ending, seen) = running.join();
        assert_eq!(ending, Ended::Stream(ended));
        assert_eq!(*lock(&page.probes), pages);
        assert_eq!(starts(&seen), [0], "{seen:?}");
        assert_eq!(saved(&fixture.finalize(item)), 1);
    });
}

/// Runs `check` on every case at once, since each records in real time.
fn each<T: Send>(cases: impl IntoIterator<Item = T>, check: impl Fn(T) + Sync) {
    thread::scope(|scope| {
        for case in cases {
            let check = &check;
            scope.spawn(move || check(case));
        }
    });
}

#[test]
fn a_short_stall_goes_on_in_the_same_part_whatever_its_page_said() {
    let cases = [
        ("unsettled", Status::Ended(Replay::None), false),
        ("settled", Status::Ended(Replay::PostLive), true),
    ];
    each(cases, |(name, page_said, resumes)| {
        let fixture = Fixture::new();
        let item = fixture.item(name);
        let stream = fixture.stream(name, 60, None);
        let mut page = Page::new(&stream, true);
        // The media comes back while the page is read.
        page.resumes = resumes;
        let page = Arc::new(page);
        lock(&page.script).push_back(page_said);
        let running = ask_while_running(&fixture, item, &page);
        running.wait_for_part(1);
        stream.wait_more(3.0);
        stream.set(Mode::Hang);
        running
            .log
            .wait("probed", |seen| seen.contains(&Seen::Probed));
        stream.set(Mode::Live);
        stream.wait_more(5.0);
        stream.set(Mode::Ended);
        let (ended, seen) = running.join();
        assert_eq!(ended, Ended::Stream(Replay::PostLive));
        assert_eq!(starts(&seen), [0], "{seen:?}");
        assert_eq!(saved(&fixture.finalize(item)), 1);
        assert!(fixture.spans(item)[0].length >= 8.0);
    });
}

#[test]
fn a_restart_on_the_same_video_is_a_new_part_with_its_own_span() {
    let fixture = Fixture::new();
    let item = fixture.item("restart");
    let stream = fixture.stream("restart", 60, None);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_more(3.0);
    // The encoder stops: the playlist stays up and stops growing, and the page stays live.
    // ffmpeg gives up on the playlist, or the watchdog stops it.
    stream.set(Mode::Frozen);
    let _ = running.wait_for_end(1);
    stream.set(Mode::Live);
    running.wait_for_part(2);
    stream.wait_more(4.0);
    stream.set(Mode::Ended);
    let (ended, seen) = running.join();
    assert_eq!(ended, Ended::Stream(Replay::PostLive));
    assert!(
        seen.iter()
            .any(|seen| matches!(seen, Seen::Ended(1, bytes, _) if *bytes > 0)),
        "{seen:?}"
    );
    assert!(gaps(&seen).is_empty(), "{seen:?}");

    assert!(saved(&fixture.finalize(item)) >= 2);
    let spans = fixture.spans(item);
    assert_no_holes(&spans);
}

#[test]
fn a_private_ending_keeps_what_was_received() {
    let fixture = Fixture::new();
    let item = fixture.item("private");
    let stream = fixture.stream("private", 40, None);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_more(4.0);
    stream.set(Mode::Private);
    let (ended, seen) = running.join();
    assert_eq!(ended, Ended::Gone { private: true });
    // A private page ends the recording at once, with no second probe.
    assert_eq!(lock(&page.probes).len(), 1, "{seen:?}");

    assert_eq!(saved(&fixture.finalize(item)), 1);
    let spans = fixture.spans(item);
    assert!(spans[0].length >= 4.0, "{spans:?}");
}

#[test]
fn a_stream_that_sends_nothing_while_no_probe_says_live_ends_quiet() {
    let fixture = Fixture::new();
    let item = fixture.item("quiet");
    let stream = fixture.stream("quiet", 30, None);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_more(2.0);
    // The page cannot tell, as when it asks for a sign-in, and the media refuses.
    lock(&page.script).extend(std::iter::repeat_n(Status::Unknown(Unknown::SignIn), 1000));
    stream.set(Mode::Outage);
    let (ended, _) = running.join();
    assert_eq!(ended, Ended::Quiet);
    assert_eq!(saved(&fixture.finalize(item)), 1);
}

#[test]
fn a_part_whose_remux_comes_up_short_keeps_its_bytes() {
    let fixture = Fixture::new();
    let item = fixture.item("short");
    let stream = fixture.stream("short", 30, None);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_more(2.0);
    running.control.finish();
    let (ended, _) = running.join();
    assert_eq!(ended, Ended::Finished);
    // The capture said it received a minute more than the file holds.
    let folder = fixture.folder(item);
    let mut record = part::list(&folder).unwrap().remove(0).record;
    record.received = Some(record.received.unwrap() + 60.0);
    part::write(&folder, 1, &record).unwrap();
    let finalized = fixture.finalize(item);
    let error = finalized[0].outcome.as_ref().unwrap_err();
    assert!(error.contains("seconds received"), "{error}");
    assert!(part::list(&folder).unwrap()[0].size > 0);
}

/// The encoder restarts and the media sequence starts again at 0 on the same video ID. The part
/// that follows must not claim the broadcast start, where it did not air.
#[test]
fn a_sequence_that_restarts_places_the_part_by_the_wall_clock_as_estimated() {
    let fixture = Fixture::new();
    let item = fixture.item("renumbered");
    let stream = fixture.stream("renumbered", 60, None);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::start(&fixture, item, &stream, Arc::clone(&page));
    running.wait_for_part(1);
    stream.wait_for(25.0);
    stream.set(Mode::Frozen);
    let _ = running.wait_for_end(1);
    stream.renumber();
    stream.set(Mode::Live);
    running.wait_for_unplaced(2);
    stream.wait_more(4.0);
    stream.set(Mode::Ended);
    let (ended, seen) = running.join();
    assert_eq!(ended, Ended::Stream(Replay::PostLive));
    assert!(
        seen.iter().any(|seen| matches!(seen, Seen::Unplaced(2))),
        "{seen:?}"
    );

    // Later reconnects can follow while the stream settles. None of them claims the start.
    assert!(saved(&fixture.finalize(item)) >= 2);
    let spans = fixture.spans(item);
    assert_eq!(spans[0].broadcast, 0.0);
    assert!(!spans[0].estimated, "{spans:?}");
    assert!(
        spans[1..]
            .iter()
            .all(|span| span.estimated && span.broadcast >= 20.0),
        "{spans:?}"
    );
}

#[test]
fn a_relaunch_after_a_kill_resumes_after_the_parts_on_disk() {
    let fixture = Fixture::new();
    let item = fixture.item("relaunch");
    let stream = fixture.stream("relaunch", 60, None);
    let page = Arc::new(Page::new(&stream, true));
    let first = Running::start(&fixture, item, &stream, Arc::clone(&page));
    first.wait_for_part(1);
    stream.wait_more(4.0);
    first.control.stop();
    let (ended, _) = first.join();
    assert_eq!(ended, Ended::Stopped);
    // The part stays readable in the item folder, never in staging.
    let parts = part::list(&fixture.folder(item)).unwrap();
    assert_eq!(parts.len(), 1);
    assert!(parts[0].size > 0 && parts[0].record.first_sequence == Some(0));

    stream.wait_more(3.0);
    let second = Running::start(&fixture, item, &stream, Arc::clone(&page));
    second.wait_for_part(2);
    stream.wait_more(3.0);
    stream.set(Mode::Ended);
    let (ended, seen) = second.join();
    assert_eq!(ended, Ended::Stream(Replay::PostLive));
    let starts = starts(&seen);
    assert_eq!(starts.len(), 1, "{seen:?}");
    assert!(
        starts[0] < -10,
        "the backfill reaches past the time away: {starts:?}"
    );
    assert!(gaps(&seen).is_empty(), "{seen:?}");

    assert_eq!(saved(&fixture.finalize(item)), 2);
    let spans = fixture.spans(item);
    assert_eq!(spans[0].broadcast, 0.0);
    assert_no_holes(&spans);
}

#[test]
fn two_recordings_run_at_once() {
    let fixture = Fixture::new();
    let items = [fixture.item("one"), fixture.item("two")];
    let streams = [
        fixture.stream("one", 40, None),
        fixture.stream("two", 40, Some(5)),
    ];
    let running: Vec<Running> = items
        .iter()
        .zip(&streams)
        .enumerate()
        .map(|(at, (item, stream))| {
            let page = Arc::new(Page::new(stream, at == 0));
            Running::start(&fixture, *item, stream, page)
        })
        .collect();
    for running in &running {
        running.wait_for_part(1);
    }
    for stream in &streams {
        stream.wait_for(8.0);
        stream.set(Mode::Ended);
    }
    for running in running {
        let (ended, _) = running.join();
        assert_eq!(ended, Ended::Stream(Replay::PostLive));
    }
    for item in items {
        assert_eq!(saved(&fixture.finalize(item)), 1);
        assert_eq!(fixture.spans(item).len(), 1);
    }
}

#[test]
fn the_copy_of_a_part_that_starts_late_or_was_cut_is_seekable() {
    use crate::{test_media as media, timestamps};
    let fixture = Fixture::new();
    let item = fixture.item("late");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    let record = part::Record {
        video: "late".into(),
        began: Some(Timestamp::from_second(1_700_000_000).unwrap()),
        ..part::Record::default()
    };
    // MPEG-TS as it arrives, 100 seconds into the stream's clock, then one cut mid-packet.
    media::clip(&folder.join("001.ts"), 100);
    media::truncated(&folder.join("002.mkv"));
    for number in [1, 2] {
        part::write(&folder, number, &record).unwrap();
    }
    let finalized = fixture.finalize(item);
    assert_eq!(saved(&finalized), 2, "{finalized:?}");
    let archive = lock(&fixture.shared.archive);
    let entry = &archive.catalog().items[&item];
    for version in entry.record.versions() {
        let file = archive.root().join(&entry.folder).join(version.file_name());
        assert_eq!(timestamps::check(&media::ffprobe(), &file).unwrap(), None);
        assert!(media::duration(&file) > 2.0);
    }
}

/// Two playlists of 5-second segments can open two segments apart, so a part's sound can start
/// 10 seconds after its picture.
#[test]
fn a_part_whose_sound_starts_late_is_finalized_with_it() {
    let fixture = Fixture::new();
    let item = fixture.item("late-sound");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    let made = std::process::Command::new(ffmpeg())
        .args(["-loglevel", "error", "-f", "lavfi", "-i"])
        .args(["testsrc2=d=14:s=160x90:r=10", "-itsoffset", "10"])
        .args(["-f", "lavfi", "-i", "sine=d=4", "-f", "mpegts"])
        .arg(folder.join("001.ts"))
        .status()
        .unwrap();
    assert!(made.success());
    assert_eq!(saved(&fixture.finalize(item)), 1);
    let offset = sound_after_picture(&fixture.version(item));
    assert!((offset - 10.0).abs() < 0.1, "{offset}");
}

/// A crash during a remux leaves the part, whose record already names the staged version.
#[test]
fn a_part_is_finalized_again_after_a_crash_whose_remux_was_cleared() {
    let fixture = Fixture::new();
    let item = fixture.item("crashed");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    crate::test_media::clip(&folder.join("001.ts"), 0);
    let staged = lock(&fixture.shared.archive)
        .stage_media(MediaKind::Video, Origin::Recording)
        .unwrap();
    std::fs::write(staged.path(), "partial remux").unwrap();
    let record = part::Record {
        video: "crashed".into(),
        version: Some(staged.version().id),
        ..part::Record::default()
    };
    part::write(&folder, 1, &record).unwrap();
    let remux = staged.path().to_owned();
    drop(staged);

    let cleared = lock(&fixture.shared.archive).leftovers().unwrap().clear();
    assert_eq!(cleared.entries, 1);
    assert!(!remux.exists());
    assert!(part::list(&folder).unwrap()[0].size > 0);
    assert_eq!(saved(&fixture.finalize(item)), 1);
    let archive = lock(&fixture.shared.archive);
    assert_eq!(archive.catalog().items[&item].missing, []);
}

#[test]
fn every_part_is_saved_after_the_first_moves_the_item_folder() {
    let fixture = Fixture::new();
    let item = fixture.item("a1B2c3D4e5F");
    let folder = fixture.folder(item);
    std::fs::create_dir_all(&folder).unwrap();
    for number in ["001", "002"] {
        let made = std::process::Command::new(ffmpeg())
            .args(["-loglevel", "error", "-f", "lavfi", "-i"])
            .args(["testsrc2=d=2:s=160x90", "-f", "mpegts"])
            .arg(folder.join(format!("{number}.ts")))
            .status()
            .unwrap();
        assert!(made.success());
    }
    assert_eq!(saved(&fixture.finalize(item)), 2);
    assert!(!folder.exists() && !fixture.folder(item).exists());
    let archive = lock(&fixture.shared.archive);
    let entry = &archive.catalog().items[&item];
    assert!(entry.folder.ends_with("/lives/undated Live [a1B2c3D4e5F]"));
    let names: Vec<_> = (entry.record.versions().iter())
        .map(|version| version.file_name())
        .collect();
    assert_eq!(
        names,
        [
            "undated Live (recording) [a1B2c3D4e5F].mkv",
            "undated Live (recording 2) [a1B2c3D4e5F].mkv",
        ]
    );
    assert_eq!(entry.missing, []);
}

#[test]
fn media_saved_during_a_recording_leaves_its_folder_in_place() {
    let fixture = Fixture::new();
    let item = fixture.item("imported");
    let folder = fixture.folder(item);
    let stream = fixture.stream("imported", 60, None);
    let page = Arc::new(Page::new(&stream, true));
    let running = Running::start(&fixture, item, &stream, page);
    running.wait_for_part(1);
    {
        let mut archive = lock(&fixture.shared.archive);
        let staged = (archive.stage_media(MediaKind::Video, Origin::Import)).unwrap();
        std::fs::write(staged.path(), "import").unwrap();
        let mut workspace = lock(&fixture.shared.workspace);
        let _ = (archive.update_item(item, Some(&staged), &[], &mut workspace, |_| {})).unwrap();
    }
    stream.wait_more(2.0);
    running.control.finish();
    let _ = running.join();
    assert_eq!(fixture.folder(item), folder);
    assert_eq!(saved(&fixture.finalize(item)), 1);
}
