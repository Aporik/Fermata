//! Tracks exist only for a read of the chosen, corrected list on one playback clock.

use super::{
    Catalog, Row, RowKey,
    detection::{Analysis, Range},
    setlist::remote_version,
};
use crate::archive::{
    Clock, Item,
    music::{SetlistTime, SongKind, Timebase},
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub row: Option<RowKey>,
    pub title: String,
    pub start: f64,
    pub end: f64,
    pub estimated: bool,
}

/// One continuous section of the player's bar. Unplaced sections use only their own file.
pub struct Playback {
    pub clock: Timebase,
    pub from: f64,
    pub until: f64,
    pub bar_start: f64,
}

impl Playback {
    pub fn whole(clock: Timebase, duration: f64) -> Self {
        Self {
            clock,
            from: 0.0,
            until: duration,
            bar_start: 0.0,
        }
    }

    fn position(&self, item: &Item, time: SetlistTime, end: bool) -> Option<f64> {
        if time.clock == self.clock {
            return Some(time.seconds);
        }
        if self.clock != Timebase::Item {
            return None;
        }
        let map = clock_map(item, time.clock)?;
        // Written ends are exclusive. At a cut the left and right edges differ.
        if end && let Clock::Mapped(spans) = map {
            let span = spans
                .iter()
                .find(|s| !s.estimated && s.at < time.seconds && time.seconds <= s.at + s.length)?;
            return Some(span.broadcast + time.seconds - span.at);
        }
        map.to_item(time.seconds).map(|t| t.max(0.0))
    }

    fn spans(&self, item: &Item, source: Timebase, audio: &Analysis) -> Vec<Range> {
        let mut spans = Vec::new();
        if !audio.duration.is_finite()
            || (source == Timebase::RemoteVod
                && self.clock == source
                && (self.until - audio.duration).abs() > 5.0)
        {
            return spans;
        }
        let map = if self.clock == source {
            Clock::Own
        } else if self.clock == Timebase::Item {
            clock_map(item, source).unwrap_or(Clock::Unplaced)
        } else {
            Clock::Unplaced
        };
        let mut add = |start: f64, end: f64| {
            let start = start.max(self.from);
            let end = end.min(self.until);
            if start < end {
                spans.push(Range { start, end });
            }
        };
        for span in &audio.spans {
            if !span.start.is_finite() || span.start < 0.0 || !span.end.is_finite() {
                continue;
            }
            let end = span.end.min(audio.duration);
            match map {
                Clock::Own => add(span.start, end),
                Clock::Unplaced => (),
                Clock::Mapped(map) => {
                    // Intersect before translating. A span straddling a Studio cut gives
                    // no evidence of singing in the missing seconds.
                    for s in map.iter().filter(|s| !s.estimated) {
                        let offset = s.broadcast - s.at;
                        add(
                            span.start.max(s.at) + offset,
                            end.min(s.at + s.length) + offset,
                        );
                    }
                }
            }
        }
        spans
    }

    /// Inputs in priority order. Prefer the representative's analysis when another version
    /// describes the same performance. Within one analysis retain every valid span.
    pub fn derive(
        &self,
        item: &Item,
        rows: &[Row],
        inputs: &[(Timebase, Analysis)],
        catalog: &dyn Catalog,
    ) -> rusqlite::Result<Vec<Track>> {
        let mut spans: Vec<Range> = Vec::new();
        for (source, audio) in inputs {
            let mut more = self.spans(item, *source, audio);
            more.retain(|s| !spans.iter().any(|a| a.start < s.end && s.start < a.end));
            spans.extend(more);
        }
        spans.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut lines = Vec::new();
        for row in rows.iter().filter(|row| !row.removed) {
            let Some(time) = row.start else { continue };
            let Some(start) = self.position(
                item,
                SetlistTime {
                    clock: time.clock,
                    seconds: time.seconds,
                },
                false,
            ) else {
                continue;
            };
            if !(self.from..self.until).contains(&start) {
                continue;
            }
            let written = row
                .end
                .and_then(|end| self.position(item, end, true))
                .filter(|&t| t > start);
            lines.push(Line {
                row,
                start,
                written,
            });
        }
        lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut tracks = combine(&lines, &spans, self.until, catalog)?;
        for track in &mut tracks {
            track.start += self.bar_start - self.from;
            track.end += self.bar_start - self.from;
        }
        Ok(tracks)
    }
}

fn clock_map(item: &Item, source: Timebase) -> Option<Clock<'_>> {
    let version = match source {
        Timebase::Item => return Some(Clock::Own),
        Timebase::Version(id) => item.versions().iter().find(|v| v.id == id)?,
        Timebase::RemoteVod => remote_version(item)?,
    };
    Some(item.clock_map(version))
}

struct Line<'a> {
    row: &'a Row,
    start: f64,
    written: Option<f64>,
}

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

fn combine(
    lines: &[Line<'_>],
    spans: &[Range],
    until: f64,
    catalog: &dyn Catalog,
) -> rusqlite::Result<Vec<Track>> {
    if !lines.iter().any(|line| !line.row.non_song) {
        return Ok(spans
            .iter()
            .enumerate()
            .map(|(i, s)| Track {
                row: None,
                title: format!("노래 {}", i + 1),
                start: s.start,
                end: s.end,
                estimated: false,
            })
            .collect());
    }
    let mut tracks = Vec::new();
    let mut previous_end: f64 = 0.0;
    for (i, line) in lines.iter().enumerate() {
        let row = line.row;
        if row.non_song {
            continue;
        }
        let next = lines.get(i + 1).map_or(until, |l| l.start);
        let mut start = line.start;
        let matched = spans
            .iter()
            .find(|s| s.start <= start && s.end - start >= 5.0)
            .or_else(|| {
                spans
                    .iter()
                    .find(|s| start < s.start && s.start <= start + 15.0 && s.start < next)
            });
        if let Some(s) = matched
            && s.start < start
            && start - s.start <= 15.0
            && s.start >= previous_end
            && (i == 0 || s.start >= lines[i - 1].start)
        {
            start = s.start;
        }
        let (end, estimated) = if let Some(end) = line.written {
            (end.min(until), false)
        } else if let Some(span) = matched {
            (span.end.min(next), false)
        } else {
            let duration = length(row, catalog)?.map_or(360.0, |seconds| seconds + 15.0);
            ((start + duration).min(next), true)
        };
        if end <= start {
            continue;
        }
        previous_end = previous_end.max(end);
        tracks.push(Track {
            row: Some(row.key.clone()),
            title: row
                .songs
                .iter()
                .map(|s| s.title.as_str())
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
