//! Tracks derive on read from the shown list, with the person's corrections, and the saved audio
//! results, on the bar the player plays. Nothing here is saved.

use serde::Serialize;

use super::detection::{Analysis, Range};
use super::placement::{On, place, remote_version};
use super::{Catalog, Row, RowKey, resolve};
use crate::archive::music::{SetlistTime, SongKind, Timebase};
use crate::archive::{Clock, Item, Span, Version, VersionId};

/// A span must hold at least this many seconds after a row's start to match it.
const TAIL: f64 = 5.0;
/// How far a span may start after a row's start, or a row's track before it, and still match.
const EARLY: f64 = 15.0;
/// Added to the recording's length for an ending the person may still hear.
const MARGIN: f64 = 15.0;
/// The length of a track with nothing else to end it.
const DEFAULT_LENGTH: f64 = 360.0;
/// Remote analysis describes the video it played only within this many seconds of its length.
const EMBED_DRIFT: f64 = 5.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Track {
    /// The setlist row, or `None` for a span of singing that no row names.
    pub row: Option<RowKey>,
    pub title: String,
    /// Seconds on the player's bar.
    pub start: f64,
    pub end: f64,
    /// Neither the list nor the audio gave the end.
    pub estimated: bool,
    /// For a track that no row names, the singing it plays.
    pub audio: Option<Heard>,
}

/// Where an analysis heard the singing a track plays, which stays when maps change.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Heard {
    /// The analyzed version, or `None` for the online video.
    pub version: Option<VersionId>,
    /// Seconds into the analyzed sound where the track starts, which tells apart the parts of a
    /// span that a cut splits.
    pub start: f64,
}

impl Heard {
    /// The same sound for a part that starts at `to` on the bar, where this started at `from`.
    fn from(self, from: f64, to: f64) -> Self {
        Self {
            start: self.start + to - from,
            ..self
        }
    }
}

impl Analyzed {
    fn version(self) -> Option<VersionId> {
        match self {
            Self::Version(id) => Some(id),
            Self::Remote => None,
        }
    }

    /// The saved file of what was analyzed: the version, or the online video's saved copy.
    fn saved(self, item: &Item) -> Option<&Version> {
        match self {
            Self::Version(id) => item.versions().iter().find(|v| v.id == id),
            Self::Remote => remote_version(item),
        }
    }
}

/// What a saved audio result analyzed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Analyzed {
    Version(VersionId),
    /// The online video of the item's source.
    Remote,
}

/// One stretch of the player's bar and the version whose sound plays there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Seconds on the bar.
    pub start: f64,
    pub end: f64,
    pub version: VersionId,
    /// Seconds into `version` at `start`.
    pub at: f64,
}

/// What the player plays: the clock `on` up to `clock_end`, then content that no map places,
/// each piece on its version's own time.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub on: On,
    pub clock_end: f64,
    /// Sorted, with gaps where nothing plays. None on the online video, which plays whole.
    pub pieces: Vec<Piece>,
    /// Seconds of the online video as the bar plays it, which remote analysis must match: its
    /// saved file's on the item's clock, the embed's online.
    pub remote: Option<f64>,
}

impl Bar {
    /// A representative that plays alone on its own time, `length` seconds long.
    pub fn alone(representative: VersionId, length: f64) -> Self {
        Self {
            on: On::Item,
            clock_end: length,
            pieces: vec![Piece {
                start: 0.0,
                end: length,
                version: representative,
                at: 0.0,
            }],
            remote: None,
        }
    }

    /// The online video as an embed plays it, `length` seconds long where known. Without a
    /// length the rows still place, and no analysis applies.
    pub fn online(length: Option<f64>) -> Self {
        Self {
            on: On::Remote,
            clock_end: length.unwrap_or(f64::INFINITY),
            pieces: Vec::new(),
            remote: length,
        }
    }

    /// The clock `on` alone, without content past its end, where no program is known.
    pub fn clock(on: On) -> Self {
        Self {
            on,
            clock_end: f64::INFINITY,
            pieces: Vec::new(),
            remote: None,
        }
    }

    /// Seconds on the bar at `time`: in a stretch past the clock's end where it is that
    /// stretch's version's time, else where [`place`] puts it on the clock.
    pub fn place(&self, item: &Item, time: SetlistTime, end: bool) -> Option<f64> {
        self.stretch(item, time, end)
            .or_else(|| place(item, time, self.on, end))
    }

    /// Seconds on the clock at `time`, unless a stretch past the clock's end plays it there,
    /// whatever its version's map says.
    pub fn on_clock(&self, item: &Item, time: SetlistTime, end: bool) -> Option<f64> {
        match self.stretch(item, time, end) {
            Some(_) => None,
            None => place(item, time, self.on, end),
        }
    }

    /// Whether `start` comes before `end` on the bar, else on their clock, or `None` where
    /// neither tells.
    pub fn before(&self, item: &Item, start: SetlistTime, end: SetlistTime) -> Option<bool> {
        match (self.place(item, start, false), self.place(item, end, true)) {
            (Some(start), Some(end)) => Some(start < end),
            _ => (start.clock == end.clock).then_some(start.seconds < end.seconds),
        }
    }

    /// Seconds on the bar at `time` in a stretch past the clock's end.
    fn stretch(&self, item: &Item, time: SetlistTime, end: bool) -> Option<f64> {
        (sections(self).iter().skip(1)).find_map(|section| {
            let at = section.place(item, time, end)?;
            section
                .holds(at, end)
                .then_some(section.bar + at - section.from)
        })
    }

    /// The time an edit at `seconds` on the bar writes. In a stretch past the clock's end it is
    /// the version's own time, which stays its own when the stretches before it change or a map
    /// places the version.
    pub fn written(&self, seconds: f64) -> SetlistTime {
        for section in sections(self).into_iter().skip(1) {
            let at = section.from + seconds - section.bar;
            if section.holds(at, false) {
                return SetlistTime {
                    clock: section.clock,
                    seconds: at,
                };
            }
        }
        SetlistTime {
            clock: self.on.timebase(),
            seconds,
        }
    }
}

/// A stretch of the bar on one clock, in that clock's seconds.
struct Section {
    clock: Timebase,
    from: f64,
    until: f64,
    /// Seconds on the bar at `from`.
    bar: f64,
    /// Where each sound plays, in the clock's seconds.
    plays: Vec<(f64, f64, Analyzed)>,
    /// Seconds of versions that play past the clock's end, which the player does not place on
    /// it whatever their maps say.
    unplaced: Vec<(VersionId, Range)>,
}

/// One track per timed song row, else one per span of singing. `audio` comes in order of trust,
/// which the version that plays a second comes before.
pub fn tracks(
    item: &Item,
    rows: &[Row],
    audio: &[(Analyzed, Analysis)],
    bar: &Bar,
    catalog: &dyn Catalog,
) -> rusqlite::Result<Vec<Track>> {
    let sections = sections(bar);
    let audio = applicable(audio, bar);
    let lines: Vec<Vec<Line<'_>>> = (sections.iter())
        .map(|section| section.lines(item, rows))
        .collect();
    let named = (lines.iter().flatten()).any(|line| !line.row.non_song);
    let mut tracks = Vec::new();
    for (section, lines) in sections.iter().zip(&lines) {
        let spans = section.spans(item, &audio);
        let found = if named {
            let ranges: Vec<Range> = spans.into_iter().map(|(range, _)| range).collect();
            combine(lines, &ranges, section.until, catalog)?
        } else {
            unnamed(spans)
        };
        tracks.extend(found.into_iter().map(|track| Track {
            start: track.start + section.bar - section.from,
            end: track.end + section.bar - section.from,
            ..track
        }));
    }
    if !named {
        number(&mut tracks);
    }
    Ok(tracks)
}

/// Analyses that describe what the bar plays.
fn applicable<'a>(audio: &'a [(Analyzed, Analysis)], bar: &Bar) -> Vec<(Analyzed, &'a Analysis)> {
    (audio.iter())
        .filter(|(analyzed, analysis)| match analyzed {
            Analyzed::Version(_) => true,
            // A different length means another cut of the video, whose seconds differ.
            Analyzed::Remote => {
                (bar.remote).is_some_and(|l| (l - analysis.duration).abs() <= EMBED_DRIFT)
            }
        })
        .map(|(analyzed, analysis)| (*analyzed, analysis))
        .collect()
}

/// Stretches of the bar that some applicable analysis heard, sorted and joined, whether or not
/// they hold singing. Outside them nothing is known about singing.
pub fn analyzed(item: &Item, audio: &[(Analyzed, Analysis)], bar: &Bar) -> Vec<Range> {
    let audio = applicable(audio, bar);
    on_bar(bar, |section| section.reach(item, &audio))
}

/// Sorted stretches of the bar where an analysis heard singing, whether or not a song row
/// names it.
pub fn singing(item: &Item, audio: &[(Analyzed, Analysis)], bar: &Bar) -> Vec<Range> {
    let audio = applicable(audio, bar);
    on_bar(bar, |section| {
        (section.spans(item, &audio).into_iter())
            .map(|(range, _)| range)
            .collect()
    })
}

/// What `found` gives each section, moved to the bar's seconds, sorted and joined.
fn on_bar(bar: &Bar, found: impl Fn(&Section) -> Vec<Range>) -> Vec<Range> {
    let mut found: Vec<Range> = (sections(bar).iter())
        .flat_map(|section| {
            let shift = section.bar - section.from;
            (found(section).into_iter()).map(move |range| Range {
                start: range.start + shift,
                end: range.end + shift,
            })
        })
        .collect();
    found.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut joined: Vec<Range> = Vec::new();
    for range in found {
        match joined.last_mut() {
            Some(last) if range.start <= last.end + 1e-3 => last.end = last.end.max(range.end),
            _ => joined.push(range),
        }
    }
    joined
}

/// Keep tracks separate for display. Only their union bounds talk.
pub(crate) fn barriers(tracks: &[Track]) -> Vec<std::ops::Range<f64>> {
    let mut ranges: Vec<_> = tracks.iter().map(|t| t.start..t.end).collect();
    ranges.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut joined: Vec<std::ops::Range<f64>> = Vec::new();
    for range in ranges {
        if let Some(last) = joined.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
        } else {
            joined.push(range);
        }
    }
    joined
}

/// One track per span of singing, named once all are known.
fn unnamed(spans: Vec<(Range, Heard)>) -> Vec<Track> {
    (spans.into_iter())
        .map(|(span, heard)| Track {
            row: None,
            title: String::new(),
            start: span.start,
            end: span.end,
            estimated: false,
            audio: Some(heard),
        })
        .collect()
}

fn number(tracks: &mut [Track]) {
    for (n, track) in tracks.iter_mut().enumerate() {
        track.title = format!("노래 {}", n + 1);
    }
}

/// Sorted spans with runs that touch made one, each keeping where its first part was heard.
fn join(sorted: Vec<(Range, Heard)>) -> Vec<(Range, Heard)> {
    let mut joined: Vec<(Range, Heard)> = Vec::new();
    for (range, heard) in sorted {
        match joined.last_mut() {
            Some((last, _)) if range.start <= last.end + 1e-3 => last.end = last.end.max(range.end),
            _ => joined.push((range, heard)),
        }
    }
    joined
}

/// The item's clock, then what plays past its end, each piece on its version's own time. A
/// piece that runs on across the clock's end splits there.
fn sections(bar: &Bar) -> Vec<Section> {
    let mut clock = Section {
        clock: bar.on.timebase(),
        from: 0.0,
        until: bar.clock_end,
        bar: 0.0,
        plays: Vec::new(),
        unplaced: Vec::new(),
    };
    if bar.on == On::Remote {
        clock.plays.push((0.0, bar.clock_end, Analyzed::Remote));
    }
    let mut rest = Vec::new();
    for piece in &bar.pieces {
        if piece.start < bar.clock_end {
            let end = piece.end.min(bar.clock_end);
            clock
                .plays
                .push((piece.start, end, Analyzed::Version(piece.version)));
        }
        if piece.end > bar.clock_end {
            let start = piece.start.max(bar.clock_end);
            let from = piece.at + start - piece.start;
            let until = piece.at + piece.end - piece.start;
            clock.unplaced.push((
                piece.version,
                Range {
                    start: from,
                    end: until,
                },
            ));
            rest.push(Section {
                clock: Timebase::Version(piece.version),
                from,
                until,
                bar: start,
                plays: vec![(from, until, Analyzed::Version(piece.version))],
                unplaced: Vec::new(),
            });
        }
    }
    std::iter::once(clock).chain(rest).collect()
}

struct Line<'a> {
    row: &'a Row,
    start: f64,
    /// The end the list writes, past `start`.
    written: Option<f64>,
}

/// Whether `seconds` lie in `range`. An end is exclusive, so it may close the range.
fn holds(range: &Range, seconds: f64, end: bool) -> bool {
    if end {
        range.start < seconds && seconds <= range.end
    } else {
        range.start <= seconds && seconds < range.end
    }
}

impl Section {
    /// Whether `seconds` on this clock lie here.
    fn holds(&self, seconds: f64, end: bool) -> bool {
        let range = Range {
            start: self.from,
            end: self.until,
        };
        holds(&range, seconds, end)
    }

    /// Seconds on this clock at `time`. A written end is exclusive, so it maps from the span it
    /// closes, which differs from the next one's start at a cut.
    fn place(&self, item: &Item, time: SetlistTime, end: bool) -> Option<f64> {
        if time.clock == self.clock {
            return Some(time.seconds);
        }
        match self.clock {
            Timebase::Version(id) => match time.clock {
                // A saved copy of the online video keeps its seconds.
                Timebase::RemoteVod => remote_version(item)
                    .filter(|v| v.id == id)
                    .map(|_| time.seconds),
                Timebase::Item | Timebase::Version(_) => None,
            },
            Timebase::RemoteVod => place(item, time, On::Remote, end),
            Timebase::Item => {
                let version = match time.clock {
                    Timebase::Version(id) => Some(id),
                    Timebase::RemoteVod => remote_version(item).map(|v| v.id),
                    Timebase::Item => None,
                };
                let seconds = time.seconds;
                let unplaced = (self.unplaced.iter())
                    .any(|(id, range)| Some(*id) == version && holds(range, seconds, end));
                if unplaced {
                    return None;
                }
                place(item, time, On::Item, end)
            }
        }
    }

    /// Rows with a start here, by start. Removed rows neither name nor bound a track.
    fn lines<'a>(&self, item: &Item, rows: &'a [Row]) -> Vec<Line<'a>> {
        let mut lines: Vec<Line<'a>> = (rows.iter())
            .filter(|row| !row.removed)
            .filter_map(|row| {
                let time = row.start?;
                let time = SetlistTime {
                    clock: time.clock,
                    seconds: time.seconds,
                };
                let start = self.place(item, time, false)?;
                if !self.holds(start, false) {
                    return None;
                }
                let written = (row.end)
                    .and_then(|end| self.place(item, end, true))
                    .filter(|&end| end > start);
                Some(Line {
                    row,
                    start,
                    written,
                })
            })
            .collect();
        lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        lines
    }

    /// Where the analyses reach on this clock within what plays, unsorted.
    fn reach(&self, item: &Item, audio: &[(Analyzed, &Analysis)]) -> Vec<Range> {
        let mut found = Vec::new();
        for &(start, end, _) in &self.plays {
            for &(analyzed, analysis) in audio {
                found.extend(
                    (self.map(item, analyzed, analysis.duration).iter())
                        .map(|span| Range {
                            start: span.broadcast.max(start),
                            end: (span.broadcast + span.length).min(end),
                        })
                        .filter(|range| range.start < range.end),
                );
            }
        }
        found
    }

    /// Spans of singing on this clock, sorted. Each second takes the analysis of the version
    /// that plays it, else the first other analysis that covers it.
    fn spans(&self, item: &Item, audio: &[(Analyzed, &Analysis)]) -> Vec<(Range, Heard)> {
        let mut found: Vec<(Range, Heard)> = Vec::new();
        for &(start, end, playing) in &self.plays {
            let mut covered: Vec<Range> = Vec::new();
            let order = (audio.iter().filter(|(a, _)| *a == playing))
                .chain(audio.iter().filter(|(a, _)| *a != playing));
            for &(analyzed, analysis) in order {
                let map = self.map(item, analyzed, analysis.duration);
                let inside = |range: &Range| {
                    let range = Range {
                        start: range.start.max(start),
                        end: range.end.min(end),
                    };
                    (range.start < range.end).then_some(range)
                };
                let heard: Vec<(Range, Heard)> = (analysis.spans.iter())
                    .filter(|span| span.start.is_finite() && span.end.is_finite())
                    .flat_map(|span| translate(&map, span))
                    .filter_map(|(range, at)| {
                        let part = inside(&range)?;
                        let heard = Heard {
                            version: analyzed.version(),
                            start: at,
                        };
                        let heard = heard.from(range.start, part.start);
                        Some((part, heard))
                    })
                    .collect();
                for (range, heard) in heard {
                    let from = range.start;
                    found.extend((subtract(range, &covered).into_iter()).map(|part| {
                        let heard = heard.from(from, part.start);
                        (part, heard)
                    }));
                }
                let reach: Vec<Range> = (map.iter())
                    .filter_map(|span| {
                        inside(&Range {
                            start: span.broadcast,
                            end: span.broadcast + span.length,
                        })
                    })
                    .collect();
                covered.extend(reach);
            }
        }
        found.sort_by(|a, b| a.0.start.total_cmp(&b.0.start));
        // A run split only where the playing version changes is still one run.
        join(found)
    }

    /// Where the first `duration` seconds of what was analyzed land on this clock, measured spans
    /// only. The online video's own seconds take only its own analysis.
    fn map(&self, item: &Item, analyzed: Analyzed, duration: f64) -> Vec<Span> {
        if !duration.is_finite() || duration <= 0.0 {
            return Vec::new();
        }
        let own = Span {
            at: 0.0,
            broadcast: 0.0,
            length: duration,
            estimated: false,
        };
        let saved = analyzed.saved(item);
        let spans: Vec<Span> = match (self.clock, saved) {
            (Timebase::RemoteVod, _) if analyzed == Analyzed::Remote => vec![own],
            (Timebase::Version(id), Some(version)) if id == version.id => vec![own],
            (Timebase::Item, Some(version)) => match item.clock_map(version) {
                Clock::Own => vec![own],
                Clock::Mapped(map) => map.iter().filter(|s| !s.estimated).copied().collect(),
                Clock::Unplaced => Vec::new(),
            },
            _ => Vec::new(),
        };
        let unplaced: Vec<Range> = (self.unplaced.iter())
            .filter(|(id, _)| saved.is_some_and(|v| v.id == *id))
            .map(|(_, range)| range.clone())
            .collect();
        (spans.into_iter())
            .flat_map(|span| {
                let own = Range {
                    start: span.at,
                    end: (span.at + span.length).min(duration),
                };
                subtract(own, &unplaced).into_iter().map(move |part| Span {
                    at: part.start,
                    broadcast: span.broadcast + part.start - span.at,
                    length: part.end - part.start,
                    estimated: false,
                })
            })
            .collect()
    }
}

/// `range` of a version's own seconds on the clock `map` leads to, cut where the map breaks, each
/// part with the version's seconds where it starts.
fn translate(map: &[Span], range: &Range) -> Vec<(Range, f64)> {
    (map.iter())
        .filter_map(|span| {
            let start = range.start.max(span.at);
            let end = range.end.min(span.at + span.length);
            let bar = Range {
                start: span.broadcast + start - span.at,
                end: span.broadcast + end - span.at,
            };
            (start < end).then_some((bar, start))
        })
        .collect()
}

/// The parts of `range` outside every range of `covered`.
fn subtract(range: Range, covered: &[Range]) -> Vec<Range> {
    let mut left = vec![range];
    for cut in covered {
        left = (left.into_iter())
            .flat_map(|part| {
                [
                    Range {
                        start: part.start,
                        end: part.end.min(cut.start),
                    },
                    Range {
                        start: part.start.max(cut.end),
                        end: part.end,
                    },
                ]
            })
            .filter(|part| part.start < part.end)
            .collect();
    }
    left
}

/// The recording length that ends an unmatched song, for a row of one song.
fn length(row: &Row, catalog: &dyn Catalog) -> rusqlite::Result<Option<f64>> {
    let [link] = row.links.as_slice() else {
        return Ok(None);
    };
    let link = resolve(catalog, link)?;
    let mut ms = row.length_ms;
    if ms.is_none()
        && let Some(id) = link.recording
    {
        ms = catalog.recording_length(id)?;
    }
    if ms.is_none()
        && link.kind == SongKind::Work
        && let Ok(work) = link.id.parse()
    {
        ms = catalog.work_length(work)?;
    }
    Ok(ms.filter(|&n| n > 0).map(|ms| f64::from(ms) / 1000.0))
}

/// Tracks of one clock's rows, in its seconds.
fn combine(
    lines: &[Line<'_>],
    spans: &[Range],
    until: f64,
    catalog: &dyn Catalog,
) -> rusqlite::Result<Vec<Track>> {
    let mut tracks = Vec::new();
    let mut previous_end = f64::NEG_INFINITY;
    for (i, line) in lines.iter().enumerate() {
        let row = line.row;
        if row.non_song {
            continue;
        }
        let next = lines.get(i + 1).map_or(until, |l| l.start);
        let previous_row = i
            .checked_sub(1)
            .map_or(f64::NEG_INFINITY, |i| lines[i].start);
        let mut start = line.start;
        let matched = (spans.iter())
            .find(|s| s.start <= start && s.end - start >= TAIL)
            .or_else(|| {
                (spans.iter())
                    .find(|s| start < s.start && s.start <= start + EARLY && s.start < next)
            });
        // The first song of a span starts with it, unless that crosses the row or track before.
        if let Some(span) = matched
            && span.start < start
            && start - span.start <= EARLY
            && span.start >= previous_end
            && span.start >= previous_row
        {
            start = span.start;
        }
        let (end, estimated) = if let Some(end) = line.written {
            (end.min(until), false)
        } else if let Some(span) = matched {
            (span.end.min(next), false)
        } else {
            let length = length(row, catalog)?.map_or(DEFAULT_LENGTH, |s| s + MARGIN);
            ((start + length).min(next), true)
        };
        if end <= start {
            continue;
        }
        previous_end = previous_end.max(end);
        tracks.push(Track {
            row: Some(row.key.clone()),
            title: (row.songs.iter())
                .map(|song| song.title.as_str())
                .collect::<Vec<_>>()
                .join(" + "),
            start,
            end,
            estimated,
            audio: None,
        });
    }
    Ok(tracks)
}

#[cfg(test)]
#[path = "tracks_tests.rs"]
mod tests;
