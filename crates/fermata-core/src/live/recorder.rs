//! One recording: parts in a row until the stream ends or the caller stops it.
//!
//! Each part is one run of the capture program. A part that ends, whether its program exited,
//! went quiet, or never wrote, is followed by a probe. Live, or a probe that cannot tell,
//! reconnects with a backfill that overlaps what was received. A private or deleted video ends
//! the recording at once. An ended stream ends it only after a second probe, at least
//! [`Config::confirm`] later, agrees, since YouTube has served a live page well after an end.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use jiff::Timestamp;

use super::assume;
use super::capture::Capture;
use super::part::{self, Line, Record};
use super::probe::{Airing, Probe, Probed, Status};
use crate::archive::ItemId;

/// The stream to record.
#[derive(Clone, Debug)]
pub struct Target {
    pub item: ItemId,
    pub video: String,
    /// The item's `recording/` folder.
    pub folder: PathBuf,
    /// Whether probes sign in, as for a members-only stream.
    pub signed_in: bool,
    /// What the probe that started the recording said.
    pub airing: Airing,
}

/// Timing that tests shorten.
#[derive(Clone, Debug)]
pub struct Config {
    /// A part that writes nothing this long is stopped.
    pub first_output: Duration,
    /// A part whose file stops growing this long is stopped.
    pub stall: Duration,
    /// Waits before each reconnect after a part that wrote nothing. The last one repeats.
    pub retries: [Duration; 5],
    /// The least time between the two probes that confirm an end.
    pub confirm: Duration,
    /// How often a part's file size is read.
    pub tick: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            first_output: Duration::from_secs(120),
            stall: Duration::from_secs(60),
            retries: [1, 5, 15, 30, 60].map(Duration::from_secs),
            confirm: Duration::from_secs(30),
            tick: Duration::from_secs(1),
        }
    }
}

/// How a part's program stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartEnd {
    /// It exited by itself.
    Exited,
    /// It wrote nothing in time.
    NoOutput,
    /// Its file stopped growing.
    Stalled,
    /// The recording was told to stop or finish.
    Stopped,
    /// It could not start.
    Failed,
}

/// What a recording reports as it runs.
#[derive(Debug)]
pub enum Event<'a> {
    Started {
        part: u32,
        index: i64,
    },
    /// Where a part starts on the broadcast clock, once known.
    Broadcast {
        part: u32,
        at: f64,
    },
    Ended {
        part: u32,
        bytes: u64,
        end: PartEnd,
    },
    /// Broadcast seconds that no part holds, between two parts.
    Gap {
        from: f64,
        to: f64,
    },
    Probed(&'a Probed),
}

/// Why a recording ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Two probes agreed that the stream ended.
    Stream { post_live: bool },
    /// A probe found the video private or deleted.
    Gone { private: bool },
    /// Told to finish, as when the person cancels the recording.
    Finished,
    /// Told to stop, as when the app quits. The parts stay for the next run to resume.
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Command {
    #[default]
    Run,
    Finish,
    Stop,
}

/// Tells a running recording to end.
#[derive(Default)]
pub struct Control {
    command: Mutex<Command>,
    changed: Condvar,
}

impl Control {
    /// Ends the recording, which the caller then finalizes.
    pub fn finish(&self) {
        self.set(Command::Finish);
    }

    /// Ends the recording and leaves its parts for the next run.
    pub fn stop(&self) {
        self.set(Command::Stop);
    }

    fn command(&self) -> Command {
        *self.lock()
    }

    /// A stop is never lowered to a finish.
    fn set(&self, command: Command) {
        let mut current = self.lock();
        *current = (*current).max(command);
        self.changed.notify_all();
    }

    /// Waits `duration`, or less once told to end. Returns whether it waited the whole time.
    fn wait(&self, duration: Duration) -> bool {
        let until = Instant::now() + duration;
        let mut command = self.lock();
        while *command == Command::Run {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            command = self
                .changed
                .wait_timeout(command, left)
                .expect("mutex poisoned")
                .0;
        }
        false
    }

    fn ended(&self) -> Option<Ended> {
        match self.command() {
            Command::Run => None,
            Command::Finish => Some(Ended::Finished),
            Command::Stop => Some(Ended::Stopped),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Command> {
        self.command.lock().expect("mutex poisoned")
    }
}

/// What the last part with bytes received.
struct Received {
    /// Broadcast seconds where it ended, when its clock is known.
    until: Option<f64>,
    /// When its file last grew.
    growth: Timestamp,
}

/// Records `target` until it ends. Parts that an earlier run left in its folder count, so a
/// relaunch reconnects after them.
pub fn record(
    target: &Target,
    capture: &dyn Capture,
    probe: &dyn Probe,
    control: &Control,
    config: &Config,
    observe: &mut dyn FnMut(Event<'_>),
) -> io::Result<Ended> {
    let existing = part::list(&target.folder)?;
    let mut number = existing.last().map_or(1, |last| last.number + 1);
    let mut last = existing
        .iter()
        .rev()
        .find(|part| part.size > 0)
        .map(|part| {
            let growth = part
                .media
                .as_ref()
                .and_then(|media| fs::metadata(media).ok())
                .and_then(|metadata| metadata.modified().ok())
                .and_then(|modified| Timestamp::try_from(modified).ok())
                .unwrap_or_else(Timestamp::now);
            Received {
                until: until(&part.record),
                growth,
            }
        });
    let mut airing = target.airing.clone();
    let mut quiet = 0;
    loop {
        let index = match &last {
            None => assume::first_index(airing.dvr),
            Some(received) => {
                let now = Timestamp::now();
                let behind = assume::behind(received.until, airing.start, received.growth, now);
                assume::backfill(behind, airing.segment)
            }
        };
        let (record, bytes, _) = run_part(
            target, &airing, number, index, capture, control, config, observe,
        )?;
        if bytes > 0 {
            let at = record.broadcast_at();
            if let (Some(from), Some(to)) = (last.as_ref().and_then(|r| r.until), at)
                && to > from + 0.5
            {
                observe(Event::Gap { from, to });
            }
            last = Some(Received {
                until: until(&record),
                growth: Timestamp::now(),
            });
            number += 1;
            quiet = 0;
        }
        if let Some(ended) = control.ended() {
            return Ok(ended);
        }
        if bytes == 0 {
            let wait = config.retries[quiet.min(config.retries.len() - 1)];
            quiet += 1;
            if !control.wait(wait) {
                return Ok(control.ended().unwrap_or(Ended::Stopped));
            }
        }
        match decide(target, probe, control, config, observe) {
            Decision::Reconnect(Some(now)) => {
                airing.start = now.start.or(airing.start);
                airing.dvr = now.dvr.or(airing.dvr);
                airing.segment = now.segment.or(airing.segment);
            }
            Decision::Reconnect(None) => {}
            Decision::End(ended) => return Ok(ended),
        }
    }
}

enum Decision {
    /// With what the probe said, when it said live.
    Reconnect(Option<Airing>),
    End(Ended),
}

/// Probes after a part ended until the answer is clear.
fn decide(
    target: &Target,
    probe: &dyn Probe,
    control: &Control,
    config: &Config,
    observe: &mut dyn FnMut(Event<'_>),
) -> Decision {
    let mut ended_once = false;
    loop {
        let stopped = || control.command() != Command::Run;
        let Some(probed) = probe.probe(&target.video, target.signed_in, &stopped) else {
            return Decision::End(control.ended().unwrap_or(Ended::Stopped));
        };
        observe(Event::Probed(&probed));
        match probed.status {
            Status::Live(airing) => return Decision::Reconnect(Some(airing)),
            Status::Gone { private } => return Decision::End(Ended::Gone { private }),
            Status::Ended { post_live } if ended_once => {
                return Decision::End(Ended::Stream { post_live });
            }
            Status::Ended { .. } => {
                ended_once = true;
                if !control.wait(config.confirm) {
                    return Decision::End(control.ended().unwrap_or(Ended::Stopped));
                }
            }
            Status::Upcoming { .. } | Status::Unknown(_) => return Decision::Reconnect(None),
        }
    }
}

/// Broadcast seconds where a part's received media ends.
fn until(record: &Record) -> Option<f64> {
    Some(record.broadcast_at()? + record.received?)
}

/// Runs one part to its end. Returns its record, its size, and how it ended. A part that wrote
/// nothing is removed, so its number is used again.
#[expect(clippy::too_many_arguments, reason = "one part's whole context")]
fn run_part(
    target: &Target,
    airing: &Airing,
    number: u32,
    index: i64,
    capture: &dyn Capture,
    control: &Control,
    config: &Config,
    observe: &mut dyn FnMut(Event<'_>),
) -> io::Result<(Record, u64, PartEnd)> {
    let folder = &target.folder;
    let stem = part::stem(number);
    let mut record = Record {
        video: target.video.clone(),
        index,
        began: Some(Timestamp::now()),
        stream_start: airing.start,
        segment: airing.segment,
        ..Record::default()
    };
    // A part that wrote nothing took the folder with it when it was the only one.
    fs::create_dir_all(folder)?;
    part::write(folder, number, &record)?;
    let finish = |record: &Record, end: PartEnd, observe: &mut dyn FnMut(Event<'_>)| {
        let bytes = size(folder, &stem);
        if bytes == 0 {
            let empty = part::Part {
                number,
                record: record.clone(),
                media: media(folder, &stem),
                size: 0,
            };
            part::remove(folder, &empty)?;
        } else {
            part::write(folder, number, record)?;
        }
        observe(Event::Ended {
            part: number,
            bytes,
            end,
        });
        Ok((record.clone(), bytes, end))
    };
    let mut running = match capture.start(&target.video, index, folder, &stem) {
        Ok(running) => running,
        Err(_) => return finish(&record, PartEnd::Failed, observe),
    };
    observe(Event::Started {
        part: number,
        index,
    });
    let started = Instant::now();
    let mut checked = Instant::now();
    let mut saved = Instant::now();
    let (mut bytes, mut growth) = (0, Instant::now());
    let mut placed = false;
    let end = loop {
        if control.command() != Command::Run {
            running.stop();
            break PartEnd::Stopped;
        }
        let line = running.line(config.tick);
        let Ok(line) = line else {
            running.wait();
            break PartEnd::Exited;
        };
        let learned = match line.as_deref().and_then(Line::parse) {
            Some(Line::Opened(Some(sequence))) if record.first_sequence.is_none() => {
                record.first_sequence = Some(sequence);
                true
            }
            Some(Line::Start(start)) if record.start.is_none() => {
                record.start = Some(start);
                true
            }
            Some(Line::Time(time)) => {
                record.received = Some(time);
                false
            }
            _ => false,
        };
        if learned || saved.elapsed() >= Duration::from_secs(10) {
            part::write(folder, number, &record)?;
            saved = Instant::now();
        }
        if !placed
            && record.first_sequence.is_some()
            && let Some(at) = record.broadcast_at()
        {
            placed = true;
            observe(Event::Broadcast { part: number, at });
        }
        if checked.elapsed() >= config.tick {
            checked = Instant::now();
            let now = size(folder, &stem);
            if now > bytes {
                bytes = now;
                growth = Instant::now();
            }
            if bytes == 0 && started.elapsed() >= config.first_output {
                running.stop();
                break PartEnd::NoOutput;
            }
            if bytes > 0 && growth.elapsed() >= config.stall {
                running.stop();
                break PartEnd::Stalled;
            }
        }
    };
    if !placed && let Some(at) = record.broadcast_at().filter(|_| size(folder, &stem) > 0) {
        observe(Event::Broadcast { part: number, at });
    }
    finish(&record, end, observe)
}

/// The media file of a part, whatever extension the program gave it.
fn media(folder: &std::path::Path, stem: &str) -> Option<PathBuf> {
    let prefix = format!("{stem}.");
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| {
            name.starts_with(&prefix) && !name.ends_with(".json") && !name.ends_with(".tmp")
        })
        .map(|name| folder.join(name))
}

/// Bytes of a part's media, read by path, since a directory entry can show 0 for a file that a
/// program holds open.
fn size(folder: &std::path::Path, stem: &str) -> u64 {
    media(folder, stem)
        .and_then(|path| fs::metadata(path).ok())
        .map_or(0, |metadata| metadata.len())
}
