//! One recording: parts in a row until the stream ends or the caller stops it.
//!
//! Each part is one run of the capture program. A part that ends, whether its program exited,
//! went quiet, or never wrote, is followed by a probe. Live, or a probe that cannot tell,
//! reconnects with a backfill that overlaps what was received. A part that receives nothing for
//! [`Config::ask`] is probed while it goes on, so a stream that ended is known before the part
//! counts as stalled, and one short of data for a moment loses nothing. A page that settles the
//! end, as [`Status::is_final`] says, ends the recording at once. Another ended page ends it only
//! after a second probe, at least [`Config::confirm`] later, agrees, since YouTube has shown one
//! for a stream that went on. A stream that sends nothing for [`Config::give_up`] while no probe
//! says live ends it too.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use jiff::Timestamp;

use super::assume;
use super::capture::Capture;
use super::part::{self, Line, Record};
use super::probe::{Airing, Pace, Probe, Probed, Replay, Status};
use crate::archive::{ItemId, Pin};

/// The stream to record.
#[derive(Debug)]
pub struct Target {
    pub item: ItemId,
    pub video: String,
    /// The item's `recording/` folder.
    pub folder: PathBuf,
    /// Keeps [`Self::folder`] there while parts arrive. Dropped before finalizing.
    pub pin: Pin,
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
    /// A running part that receives nothing this long is probed, at least [`Self::confirm`] after
    /// the last probe.
    pub ask: Duration,
    /// Waits before each reconnect after a part that wrote nothing. The last one repeats.
    pub retries: [Duration; 5],
    /// The least time between the two probes that confirm an end.
    pub confirm: Duration,
    /// How often a part's file size is read.
    pub tick: Duration,
    /// How long a recording goes on with nothing new received while no probe says live.
    pub give_up: Duration,
    /// How far a part's measured place may stray from what the wall clock and the reconnect
    /// allow before the wall clock places it instead.
    pub tolerance: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            first_output: Duration::from_secs(120),
            stall: Duration::from_secs(60),
            ask: Duration::from_secs(15),
            retries: [1, 5, 15, 30, 60].map(Duration::from_secs),
            confirm: Duration::from_secs(30),
            tick: Duration::from_secs(1),
            give_up: Duration::from_secs(30 * 60),
            tolerance: Duration::from_secs(60),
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
    /// A part ended, starting at `broadcast` on the broadcast clock when known.
    Ended {
        part: u32,
        bytes: u64,
        end: PartEnd,
        broadcast: Option<f64>,
    },
    /// Broadcast seconds that no part holds: between two parts, or before the first part when
    /// its media sequence places it after the broadcast start.
    Gap {
        from: f64,
        to: f64,
    },
    Probed(&'a Probed),
    /// A part's measured place, `at`, cannot be where it aired, as when the media sequence
    /// restarted. The wall clock places it instead, and its span is estimated.
    Unplaced {
        part: u32,
        at: f64,
    },
}

/// Why a recording ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The stream ended, as a final page or two probes in a row said.
    Stream(Replay),
    /// A probe found the video private or deleted.
    Gone { private: bool },
    /// A probe found the stream to be a YouTube Station.
    Station,
    /// Told to finish, as when the person cancels the recording.
    Finished,
    /// Told to stop, as when the app quits. The parts stay for the next run to resume.
    Stopped,
    /// Nothing new arrived for [`Config::give_up`], and no probe said live.
    Quiet,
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

    /// Whether the recording has already been told to finish or stop.
    pub fn is_ended(&self) -> bool {
        self.command() != Command::Run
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

/// What the parts so far received.
struct Received {
    /// Broadcast seconds where the furthest part ended, when its clock is known.
    until: Option<f64>,
    /// When a part's file last grew.
    growth: Timestamp,
}

/// One part that ended.
struct Done {
    record: Record,
    bytes: u64,
    /// When its file last grew.
    growth: Option<Timestamp>,
    /// The media sequence has started again by the end of this part.
    renumbered: bool,
    /// How the recording ended, when a probe said so while the part ran.
    ended: Option<Ended>,
}

/// The probes of a recording.
struct Asked<'a> {
    target: &'a Target,
    probe: &'a dyn Probe,
    /// When the last one was answered. The one that found the stream live counts.
    last: Instant,
    /// The last one said that the stream ended, without settling it, and nothing arrived since.
    ended: bool,
}

impl Asked<'_> {
    /// Reconnects without a clear answer too, as after a first ended page, which leaves
    /// [`Self::ended`] set.
    fn ask(&mut self, control: &Control, observe: &mut dyn FnMut(Event<'_>)) -> Decision {
        let ended_before = std::mem::take(&mut self.ended);
        let stopped = || control.command() != Command::Run;
        let (video, signed_in) = (&self.target.video, self.target.signed_in);
        let Some(probed) = (self.probe).probe(video, signed_in, Pace::Paced, &stopped) else {
            return Decision::End(control.ended().unwrap_or(Ended::Stopped));
        };
        observe(Event::Probed(&probed));
        self.last = Instant::now();
        if let Some(ended) = probed.status.ended(ended_before) {
            return Decision::End(ended);
        }
        self.ended = matches!(probed.status, Status::Ended { .. });
        match probed.status {
            Status::Live(airing) => Decision::Reconnect(Some(airing)),
            _ => Decision::Reconnect(None),
        }
    }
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
    let mut last = resumed(&existing);
    let mut renumbered = false;
    // A relaunch reports again the start that the parts on disk miss.
    if let Some(at) = (existing.iter())
        .filter(|part| part.size > 0)
        .filter_map(|part| missed_start(&part.record))
        .reduce(f64::min)
    {
        observe(Event::Gap { from: 0.0, to: at });
    }
    let mut airing = target.airing.clone();
    let mut asked = Asked {
        target,
        probe,
        last: Instant::now(),
        ended: false,
    };
    // Reconnects in a row that brought nothing new, which space out the next ones.
    let mut quiet = 0;
    let mut news = Instant::now();
    loop {
        if let Some(ended) = control.ended() {
            return Ok(ended);
        }
        let index = match &last {
            None => assume::FIRST_INDEX,
            Some(received) => {
                let now = Timestamp::now();
                let behind = assume::behind(received.until, airing.start, received.growth, now);
                assume::backfill(behind, airing.segment)
            }
        };
        let first = last.is_none();
        let before = last.as_ref().and_then(|received| received.until);
        let done = run_part(
            &airing,
            Placing {
                number,
                index,
                first,
                before,
                renumbered,
            },
            capture,
            &mut asked,
            control,
            config,
            observe,
        )?;
        renumbered = done.renumbered;
        let mut advanced = false;
        if done.bytes > 0 {
            let before = last.as_ref().and_then(|received| received.until);
            let after = until(&done.record);
            if let (Some(from), Some(to)) = (before, done.record.broadcast_at())
                && to > from + 0.5
            {
                observe(Event::Gap { from, to });
            }
            // A part that only repeats what an earlier one holds, as one cut short in an outage,
            // brings nothing new. It stays, since parts are never thrown away.
            advanced = match (before, after) {
                (Some(before), Some(after)) => after > before + 1.0,
                _ => true,
            };
            let growth = done.growth.unwrap_or_else(Timestamp::now);
            last = Some(match last {
                Some(received) if !advanced => Received {
                    until: received.until,
                    growth: received.growth.max(growth),
                },
                _ => Received {
                    until: after,
                    growth,
                },
            });
            number += 1;
        }
        if let Some(ended) = control.ended().or(done.ended) {
            return Ok(ended);
        }
        if advanced {
            quiet = 0;
            news = Instant::now();
        } else {
            let wait = config.retries[quiet.min(config.retries.len() - 1)];
            quiet += 1;
            if !control.wait(wait) {
                return Ok(control.ended().unwrap_or(Ended::Stopped));
            }
        }
        match decide(&mut asked, control, config, observe) {
            Decision::Reconnect(Some(now)) => {
                // Keep a measured HLS sequence-0 origin rather than overwriting it with a later
                // probe's `startTimestamp`.
                airing.start = airing.start.or(now.start);
                airing.dvr = now.dvr.or(airing.dvr);
                airing.segment = now.segment.or(airing.segment);
                airing.hls_manifest = now.hls_manifest.or(airing.hls_manifest);
            }
            Decision::Reconnect(None) if news.elapsed() >= config.give_up => {
                return Ok(Ended::Quiet);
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
    asked: &mut Asked<'_>,
    control: &Control,
    config: &Config,
    observe: &mut dyn FnMut(Event<'_>),
) -> Decision {
    loop {
        if asked.ended && !control.wait(config.confirm.saturating_sub(asked.last.elapsed())) {
            return Decision::End(control.ended().unwrap_or(Ended::Stopped));
        }
        let decision = asked.ask(control, observe);
        if !asked.ended {
            return decision;
        }
    }
}

/// What the parts that an earlier run left received: the furthest end among them, since the
/// last part can be a repeat that a reconnect cut short.
fn resumed(existing: &[part::Part]) -> Option<Received> {
    let mut received: Option<Received> = None;
    for part in existing.iter().filter(|part| part.size > 0) {
        let growth = part
            .media
            .as_ref()
            .and_then(|media| fs::metadata(media).ok())
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| Timestamp::try_from(modified).ok())
            .unwrap_or_else(Timestamp::now);
        let until = until(&part.record);
        received = Some(match received {
            Some(before) => Received {
                until: match (before.until, until) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                },
                growth: before.growth.max(growth),
            },
            None => Received { until, growth },
        });
    }
    received
}

/// Where a part starts after the broadcast did, when its media sequence says so. ffmpeg's
/// `start:` and the wall clock are too rough to report a missed start.
fn missed_start(record: &Record) -> Option<f64> {
    let measured = record.first_sequence.is_some_and(|sequence| sequence > 0)
        && record.segment.is_some_and(|segment| segment > 0.0);
    record.broadcast_at().filter(|at| measured && *at > 0.5)
}

/// Broadcast seconds where a part's received media ends.
fn until(record: &Record) -> Option<f64> {
    Some(record.broadcast_at()? + record.received?)
}

/// Where a part goes in its recording.
struct Placing {
    number: u32,
    /// The playlist index it starts from.
    index: i64,
    /// No earlier part received anything.
    first: bool,
    /// Broadcast seconds where what was received ends, when known.
    before: Option<f64>,
    /// The media sequence started again in an earlier part of this run, so the wall clock places
    /// this part too.
    renumbered: bool,
}

/// Runs one part to its end. A part that wrote nothing is removed, so its number is used again.
/// Only a part that cannot begin its record fails: a later write of the record that fails
/// leaves the last one, which the media outlives.
fn run_part(
    airing: &Airing,
    placing: Placing,
    capture: &dyn Capture,
    asked: &mut Asked<'_>,
    control: &Control,
    config: &Config,
    observe: &mut dyn FnMut(Event<'_>),
) -> io::Result<Done> {
    let Placing {
        number,
        index,
        first,
        before,
        mut renumbered,
    } = placing;
    let target = asked.target;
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
    let finish = |record: Record,
                  end: PartEnd,
                  growth: Option<Timestamp>,
                  renumbered: bool,
                  ended: Option<Ended>,
                  observe: &mut dyn FnMut(Event<'_>)| {
        let bytes = part::size(folder, number);
        if bytes == 0 {
            // One left behind is used again by the next part, or removed by finalizing.
            let _ = part::remove(folder, number);
        } else {
            let _ = part::write(folder, number, &record);
        }
        observe(Event::Ended {
            part: number,
            bytes,
            end,
            broadcast: record.broadcast_at().filter(|_| bytes > 0),
        });
        Ok(Done {
            record,
            bytes,
            growth,
            renumbered,
            ended,
        })
    };
    let mut running = match capture.start(&target.video, airing.dvr, index, folder, &stem) {
        Ok(running) => running,
        Err(_) => return finish(record, PartEnd::Failed, None, renumbered, None, observe),
    };
    observe(Event::Started {
        part: number,
        index,
    });
    let started = Instant::now();
    let mut checked = Instant::now();
    let mut saved = Instant::now();
    let (mut bytes, mut growth) = (0, Instant::now());
    let mut grew = None;
    // When the program last reported media. ffmpeg writes in blocks, so the file of a low bitrate
    // grows seldom while media arrives.
    let mut moved = Instant::now();
    // An answer that ends the recording, and when it came. Media that arrived meanwhile drops it.
    let mut ending: Option<(Ended, Instant)> = None;
    let mut placed = false;
    // Its measured place cannot be where it aired, so the wall clock places it, and its span is
    // estimated.
    let mut unplaced = false;
    // The first part of a recording reports the start it misses as soon as it is placed, as one
    // does that starts later than the playlist reaches.
    let place = |record: &Record, at: f64, observe: &mut dyn FnMut(Event<'_>)| {
        observe(Event::Broadcast { part: number, at });
        if first && let Some(to) = missed_start(record) {
            observe(Event::Gap { from: 0.0, to });
        }
    };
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
            // Until media is written, each input opens its first segment, and the file starts at
            // the earlier one.
            Some(Line::Opened(Some(sequence)))
                if !unplaced
                    && record.received.is_none()
                    && record.first_sequence.is_none_or(|first| sequence < first) =>
            {
                record.first_sequence = Some(sequence);
                true
            }
            Some(Line::Start(start)) if !unplaced && record.start.is_none() => {
                record.start = Some(start);
                true
            }
            Some(Line::Time(time)) => {
                if record.received.is_none_or(|received| time > received) {
                    moved = Instant::now();
                    (ending, asked.ended) = (None, false);
                }
                record.received = Some(time);
                false
            }
            _ => false,
        };
        if learned
            && let Some(at) =
                assume::measured_at(record.first_sequence, record.segment, record.start)
        {
            let wall = record
                .began
                .zip(record.stream_start)
                .map(|(began, start)| start.duration_until(began).as_secs_f64());
            let tolerance = config.tolerance.as_secs_f64();
            renumbered |= assume::renumbered(at, index, record.segment, before, tolerance);
            if renumbered || assume::not_yet_aired(at, wall, tolerance) {
                unplaced = true;
                record.first_sequence = None;
                record.start = None;
                observe(Event::Unplaced { part: number, at });
            }
        }
        if learned || saved.elapsed() >= Duration::from_secs(10) {
            let _ = part::write(folder, number, &record);
            saved = Instant::now();
        }
        if !placed
            && record.received.is_some()
            && record.first_sequence.is_some()
            && let Some(at) = record.broadcast_at()
        {
            placed = true;
            place(&record, at, observe);
        }
        if checked.elapsed() >= config.tick {
            checked = Instant::now();
            let now = part::size(folder, number);
            if now > bytes {
                bytes = now;
                growth = Instant::now();
                (ending, asked.ended) = (None, false);
                grew = Some(Timestamp::now());
            }
            if bytes == 0 && started.elapsed() >= config.first_output {
                running.stop();
                break PartEnd::NoOutput;
            }
            if bytes > 0 && growth.elapsed() >= config.stall {
                running.stop();
                break PartEnd::Stalled;
            }
            if let Some((_, at)) = ending {
                // The lines that came during the probe were read since.
                if at.elapsed() >= config.tick {
                    running.stop();
                    break PartEnd::Stalled;
                }
            } else if growth.max(moved).elapsed() >= config.ask
                && asked.last.elapsed() >= config.confirm
                && let Decision::End(ended) = asked.ask(control, observe)
            {
                ending = Some((ended, Instant::now()));
            }
        }
    };
    if !placed
        && let Some(at) = record
            .broadcast_at()
            .filter(|_| part::size(folder, number) > 0)
    {
        place(&record, at, observe);
    }
    let ended = ending.map(|(ended, _)| ended);
    finish(record, end, grew, renumbered, ended, observe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(dir: &std::path::Path, number: u32, sequence: u64, received: f64) -> part::Part {
        let media = dir.join(format!("{number:03}.ts"));
        fs::write(&media, b"ts").unwrap();
        part::Part {
            number,
            record: Record {
                video: "v".into(),
                began: Some(Timestamp::now()),
                segment: Some(2.0),
                first_sequence: Some(sequence),
                received: Some(received),
                ..Record::default()
            },
            media: Some(media),
            size: 2,
        }
    }

    #[test]
    fn a_relaunch_resumes_after_the_furthest_part_not_the_last() {
        let dir = tempfile::tempdir().unwrap();
        // Part 2 repeats the start of part 1, cut short by a second outage.
        let mut parts = vec![part(dir.path(), 1, 0, 100.0), part(dir.path(), 2, 10, 20.0)];
        assert_eq!(resumed(&parts).unwrap().until, Some(100.0));
        // A part without a clock keeps the furthest end that one with a clock gave.
        let mut unplaced = part(dir.path(), 3, 0, 5.0);
        unplaced.record.began = None;
        parts.push(unplaced);
        assert_eq!(resumed(&parts).unwrap().until, Some(100.0));
        assert!(resumed(&[]).is_none());
        assert_eq!(missed_start(&parts[0].record), None);
        assert_eq!(missed_start(&parts[1].record), Some(20.0));
        // Without a segment length, ffmpeg's `start:` places it too roughly to report.
        let rough = Record {
            segment: None,
            start: Some(1.6),
            ..parts[1].record.clone()
        };
        assert_eq!(missed_start(&rough), None);
    }
}
