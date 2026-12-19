//! Tracks derive on read from the shown list, with the person's corrections, and the saved audio
//! results, on the bar the player plays. Nothing here is saved.

use serde::Serialize;

use super::detection::{Analysis, Range};
use super::setlist::remote_version;
use super::{Catalog, Row, RowKey};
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

/// What the player plays: the item's clock up to `clock_end`, then content that no map places,
/// each piece on its version's own time.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub clock_end: f64,
    /// Sorted, with gaps where nothing plays.
    pub pieces: Vec<Piece>,
    /// Seconds of the saved file of the online video, which remote analysis must match.
    pub remote: Option<f64>,
}

impl Bar {
    /// A representative that plays alone on its own time, `length` seconds long.
    pub fn alone(representative: VersionId, length: f64) -> Self {
        Self {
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
}

/// A stretch of the bar on one clock, in that clock's seconds.
struct Section {
    clock: Timebase,
    from: f64,
    until: f64,
    /// Seconds on the bar at `from`.
    bar: f64,
    /// Where each version plays, in the clock's seconds.
    plays: Vec<(f64, f64, VersionId)>,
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
    let audio: Vec<(&Version, &Analysis)> = (audio.iter())
        .filter_map(|(analyzed, analysis)| {
            let version = match analyzed {
                Analyzed::Version(id) => item.versions().iter().find(|v| v.id == *id)?,
                // A different length means another cut of the video, whose seconds differ.
                Analyzed::Remote => remote_version(item).filter(|_| {
                    (bar.remote).is_some_and(|l| (l - analysis.duration).abs() <= EMBED_DRIFT)
                })?,
            };
            Some((version, analysis))
        })
        .collect();
    let lines: Vec<Vec<Line<'_>>> = (sections.iter())
        .map(|section| section.lines(item, rows))
        .collect();
    let named = (lines.iter().flatten()).any(|line| !line.row.non_song);
    let mut tracks = Vec::new();
    for (section, lines) in sections.iter().zip(&lines) {
        let spans = section.spans(item, &audio);
        let found = if named {
            combine(lines, &spans, section.until, catalog)?
        } else {
            spans
                .iter()
                .map(|span| Track {
                    row: None,
                    title: String::new(),
                    start: span.start,
                    end: span.end,
                    estimated: false,
                })
                .collect()
        };
        tracks.extend(found.into_iter().map(|track| Track {
            start: track.start + section.bar - section.from,
            end: track.end + section.bar - section.from,
            ..track
        }));
    }
    if !named {
        for (n, track) in tracks.iter_mut().enumerate() {
            track.title = format!("노래 {}", n + 1);
        }
    }
    Ok(tracks)
}

/// The item's clock, then what plays past its end, each piece on its version's own time. A
/// piece that runs on across the clock's end splits there.
fn sections(bar: &Bar) -> Vec<Section> {
    let mut clock = Section {
        clock: Timebase::Item,
        from: 0.0,
        until: bar.clock_end,
        bar: 0.0,
        plays: Vec::new(),
        unplaced: Vec::new(),
    };
    let mut rest = Vec::new();
    for piece in &bar.pieces {
        if piece.start < bar.clock_end {
            let end = piece.end.min(bar.clock_end);
            clock.plays.push((piece.start, end, piece.version));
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
                plays: vec![(from, until, piece.version)],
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

impl Section {
    /// Seconds on this clock at `time`. A written end is exclusive, so it maps from the span it
    /// closes, which differs from the next one's start at a cut.
    fn place(&self, item: &Item, time: SetlistTime, end: bool) -> Option<f64> {
        let seconds = time.seconds;
        if time.clock == self.clock {
            return Some(seconds);
        }
        let version = match (self.clock, time.clock) {
            // The watch panel writes seconds of the bar, which past the clock's end play this.
            (Timebase::Version(_), Timebase::Item) => return Some(self.from + seconds - self.bar),
            (Timebase::Item, Timebase::Version(id)) => {
                item.versions().iter().find(|v| v.id == id)?
            }
            (Timebase::Item, Timebase::RemoteVod) => remote_version(item)?,
            // A saved copy of the online video keeps its seconds.
            (Timebase::Version(id), Timebase::RemoteVod) => {
                return remote_version(item)
                    .filter(|v| v.id == id)
                    .map(|_| time.seconds);
            }
            _ => return None,
        };
        let unplaced = (self.unplaced.iter()).any(|(id, range)| {
            *id == version.id
                && if end {
                    range.start < seconds && seconds <= range.end
                } else {
                    range.start <= seconds && seconds < range.end
                }
        });
        if unplaced {
            return None;
        }
        match item.clock_map(version) {
            Clock::Mapped(map) if end => (map.iter())
                .filter(|span| !span.estimated)
                .find(|span| span.at < seconds && seconds <= span.at + span.length)
                .map(|span| span.broadcast + seconds - span.at),
            // Like the list, a time before the item's start places at its start.
            map => map.to_item(seconds).map(|at| at.max(0.0)),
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
                if !(self.from..self.until).contains(&start) {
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

    /// Spans of singing on this clock, sorted. Each second takes the analysis of the version
    /// that plays it, else the first other analysis that covers it.
    fn spans(&self, item: &Item, audio: &[(&Version, &Analysis)]) -> Vec<Range> {
        let mut found: Vec<Range> = Vec::new();
        for &(start, end, playing) in &self.plays {
            let mut covered: Vec<Range> = Vec::new();
            let order = (audio.iter().filter(|(v, _)| v.id == playing))
                .chain(audio.iter().filter(|(v, _)| v.id != playing));
            for (version, analysis) in order {
                let map = self.map(item, version, analysis.duration);
                let inside = |range: &Range| {
                    let range = Range {
                        start: range.start.max(start),
                        end: range.end.min(end),
                    };
                    (range.start < range.end).then_some(range)
                };
                let heard: Vec<Range> = (analysis.spans.iter())
                    .filter(|span| span.start.is_finite() && span.end.is_finite())
                    .flat_map(|span| translate(&map, span))
                    .filter_map(|range| inside(&range))
                    .collect();
                for range in heard {
                    found.extend(subtract(range, &covered));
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
        found.sort_by(|a, b| a.start.total_cmp(&b.start));
        // A run split only where the playing version changes is still one run.
        let mut joined: Vec<Range> = Vec::new();
        for range in found {
            match joined.last_mut() {
                Some(last) if range.start <= last.end + 1e-3 => last.end = last.end.max(range.end),
                _ => joined.push(range),
            }
        }
        joined
    }

    /// Where `version`'s first `duration` seconds land on this clock, measured spans only.
    fn map(&self, item: &Item, version: &Version, duration: f64) -> Vec<Span> {
        if !duration.is_finite() || duration <= 0.0 {
            return Vec::new();
        }
        let own = Span {
            at: 0.0,
            broadcast: 0.0,
            length: duration,
            estimated: false,
        };
        let spans: Vec<Span> = match self.clock {
            Timebase::Version(id) if id == version.id => vec![own],
            Timebase::Item => match item.clock_map(version) {
                Clock::Own => vec![own],
                Clock::Mapped(map) => map.iter().filter(|s| !s.estimated).copied().collect(),
                Clock::Unplaced => Vec::new(),
            },
            _ => Vec::new(),
        };
        let unplaced: Vec<Range> = (self.unplaced.iter())
            .filter(|(id, _)| *id == version.id)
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

/// `range` of a version's own seconds on the clock `map` leads to, cut where the map breaks.
fn translate(map: &[Span], range: &Range) -> Vec<Range> {
    (map.iter())
        .filter_map(|span| {
            let start = range.start.max(span.at);
            let end = range.end.min(span.at + span.length);
            (start < end).then_some(Range {
                start: span.broadcast + start - span.at,
                end: span.broadcast + end - span.at,
            })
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
        });
    }
    Ok(tracks)
}

#[cfg(test)]
#[path = "tracks_tests.rs"]
mod tests;
