//! One original track for the whole playback, independent of the reader's choice.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ops::Range;

use super::{Line, LineKind, caption_files, captions, shown, start_of};
use crate::archive::music::Timebase;
use crate::archive::{
    Attachment, AttachmentKind, Clock, Item, Transcript, TranscriptSpan, VersionId,
};
use crate::music::tracks::Bar;
use crate::music::{On, remote_version};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CaptionCue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// The cues of one track, and which of them [`crate::translation::sentences`] must not join.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub cues: Vec<CaptionCue>,
    /// For each cue, whether a cut or a skipped song parts it from the one before.
    pub parted: Vec<bool>,
}

impl Track {
    /// Another one for a list whose sentences or rows can differ.
    pub fn revision(&self) -> String {
        let shape = serde_json::to_vec(&(&self.cues, &self.parted)).expect("captions serialize");
        (Sha256::digest(shape)[..8].iter())
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

#[derive(Deserialize)]
struct Info {
    language: Option<String>,
    automatic_captions: Option<serde_json::Value>,
}

fn primary(language: &str) -> Option<String> {
    let tag = language
        .trim()
        .split(['-', '_'])
        .next()?
        .to_ascii_lowercase();
    match tag.as_str() {
        "" | "und" => None,
        "jpn" => Some("ja".into()),
        _ => Some(tag),
    }
}

fn spoken(item: &Item, read: &impl Fn(&Attachment) -> Option<Vec<u8>>) -> String {
    let info = item
        .attachments()
        .iter()
        .rev()
        .find(|a| a.kind == AttachmentKind::Info)
        .and_then(read)
        .and_then(|bytes| serde_json::from_slice::<Info>(&bytes).ok());
    info.as_ref()
        .and_then(|info| primary(info.language.as_deref()?))
        .or_else(|| {
            item.attachments().iter().find_map(|a| match &a.kind {
                AttachmentKind::AutomaticCaptions(language) => primary(language),
                _ => None,
            })
        })
        .or_else(|| {
            // A missed automatic download can still leave the original language in info.json.
            let tracks = info.as_ref()?.automatic_captions.as_ref()?.as_object()?;
            tracks.iter().find_map(|(key, formats)| {
                let language = key.strip_suffix("-orig")?;
                if formats.as_array()?.is_empty() {
                    return None;
                }
                primary(language)
            })
        })
        .unwrap_or_else(|| "ja".into())
}

#[cfg(test)]
/// Read only as far as the first track with visible text on the playing clock.
/// A generated record, even one hidden in full, rules out automatic captions.
pub fn resolve(
    item: &Item,
    transcript: &Transcript,
    bar: &Bar,
    alone: Option<VersionId>,
    read: impl Fn(&Attachment) -> Option<Vec<u8>>,
) -> Vec<CaptionCue> {
    track(item, transcript, bar, alone, read).cues
}

/// [`resolve`] with the cuts and skipped songs between its cues.
pub fn track(
    item: &Item,
    transcript: &Transcript,
    bar: &Bar,
    alone: Option<VersionId>,
    read: impl Fn(&Attachment) -> Option<Vec<u8>>,
) -> Track {
    let placing = Placing {
        item,
        bar,
        alone,
        remote: remote_version(item).map(|v| v.id),
    };
    let captions = |a: &Attachment| {
        let lines = captions::read(item, a, &read(a)?)?;
        let track = placing.track(lines, &[]);
        (!track.cues.is_empty()).then_some(track)
    };
    let (segments, skipped) = (transcript.generated.as_ref())
        .map_or((&[][..], &[][..]), |g| (&g.segments[..], &g.skipped[..]));
    let edits = transcript
        .edits
        .as_ref()
        .map_or(&[][..], |e| &e.segments[..]);
    select(item, &read, captions, || {
        let track = placing.track(shown(item, segments, edits), skipped);
        Ok::<_, std::convert::Infallible>(
            (transcript.generated.is_some() || !track.cues.is_empty()).then_some(track),
        )
    })
    .unwrap()
    .unwrap_or_default()
}

/// Both CC and summaries use this priority. Each consumer places whole tracks on its clock.
/// A present but hidden generated transcript stops the fallback to automatic captions.
pub(crate) fn select<T, E>(
    item: &Item,
    read: &impl Fn(&Attachment) -> Option<Vec<u8>>,
    track: impl Fn(&Attachment) -> Option<T>,
    generated: impl FnOnce() -> Result<Option<T>, E>,
) -> Result<Option<T>, E> {
    let spoken = spoken(item, read);
    if let Some(found) = caption_files(item).find_map(|a| match &a.kind {
        AttachmentKind::Subtitles(Some(language))
            if primary(language).as_ref() == Some(&spoken) =>
        {
            track(a)
        }
        _ => None,
    }) {
        return Ok(Some(found));
    }
    if let Some(found) = generated()? {
        return Ok(Some(found));
    }
    Ok(caption_files(item)
        .filter(|a| matches!(a.kind, AttachmentKind::AutomaticCaptions(_)))
        .find_map(track))
}

/// Split at cuts instead of stretching a cue across missing seconds.
fn project(clock: Clock<'_>, range: Range<f64>, to_item: bool) -> Vec<Range<f64>> {
    if clock == Clock::Own {
        return vec![range];
    }
    clock
        .measured()
        .iter()
        .filter_map(|span| {
            let (from, to) = if to_item {
                (span.at, span.broadcast)
            } else {
                (span.broadcast, span.at)
            };
            let start = range.start.max(from);
            let end = range.end.min(from + span.length);
            (start < end).then_some(to + (start - from)..to + (end - from))
        })
        .collect()
}

/// Times closer than this touch.
const TOUCH: f64 = 0.001;

/// Where a track's rows show on the playing clock.
struct Placing<'a> {
    item: &'a Item,
    bar: &'a Bar,
    alone: Option<VersionId>,
    remote: Option<VersionId>,
}

impl Placing<'_> {
    fn clock(&self, id: Option<VersionId>) -> Clock<'_> {
        (self.item.versions().iter())
            .find(|v| Some(v.id) == id)
            .map_or(Clock::Unplaced, |v| self.item.clock_map(v))
    }

    fn version(&self, clock: Timebase) -> Option<VersionId> {
        match clock {
            Timebase::Item => None,
            Timebase::Version(id) => Some(id),
            Timebase::RemoteVod => self.remote,
        }
    }

    /// Whether the playing clock counts the seconds of the row's own file.
    fn plays_own_file(&self, clock: Timebase, kind: LineKind) -> bool {
        (self.bar.on == On::Remote && kind == LineKind::Caption)
            || (self.alone.is_some() && self.version(clock) == self.alone)
    }

    /// The stretches of the playing clock that show `range` of `clock`, in no order.
    fn stretches(&self, clock: Timebase, kind: LineKind, range: Range<f64>) -> Vec<Range<f64>> {
        let bar = self.bar;
        let mut found = Vec::new();
        let mut push = |start: f64, end: f64| {
            if start < end {
                found.push(start..end);
            }
        };
        if self.plays_own_file(clock, kind) {
            push(range.start, range.end.min(bar.clock_end));
            return found;
        }
        let source = self.version(clock);
        let on_item = if clock == Timebase::Item {
            vec![range.clone()]
        } else {
            project(self.clock(source), range.clone(), true)
        };
        if bar.on == On::Remote || self.alone.is_some() {
            let target = self.clock(self.alone.or(self.remote));
            // When the download itself defines the clock, its seconds already agree.
            for part in on_item {
                for local in project(target, part, false) {
                    push(local.start, local.end.min(bar.clock_end));
                }
            }
        } else if bar.pieces.is_empty() {
            for part in on_item {
                push(part.start.max(0.0), part.end.min(bar.clock_end));
            }
        } else {
            for piece in &bar.pieces {
                if piece.start < bar.clock_end {
                    for part in &on_item {
                        push(
                            part.start.max(piece.start),
                            part.end.min(piece.end).min(bar.clock_end),
                        );
                    }
                } else if source == Some(piece.version) {
                    // Beyond the broadcast only the piece's own clock counts.
                    let shift = piece.start - piece.at;
                    push(
                        (range.start + shift).max(piece.start),
                        (range.end + shift).min(piece.end),
                    );
                }
            }
        }
        found
    }

    fn track(&self, lines: Vec<Line>, skipped: &[TranscriptSpan]) -> Track {
        let mut shown: Vec<(Range<f64>, &Line)> = (lines.iter())
            .filter(|line| !line.text.trim().is_empty())
            .flat_map(|line| {
                let range = line.start.seconds..line.end.seconds;
                (self
                    .stretches(line.start.clock, line.kind, range)
                    .into_iter())
                .map(move |at| (at, line))
            })
            .collect();
        shown.sort_by(|(a, _), (b, _)| a.start.total_cmp(&b.start));
        let songs: Vec<Range<f64>> = (skipped.iter())
            .flat_map(|span| {
                let clock = start_of(*span).clock;
                self.stretches(clock, LineKind::Generated, span.start()..span.end())
            })
            .collect();
        let parted = (0..shown.len())
            .map(|at| at > 0 && self.parted(&shown[at - 1], &shown[at], &songs))
            .collect();
        let cues = (shown.into_iter())
            .map(|(at, line)| CaptionCue {
                start: at.start,
                end: at.end,
                text: line.text.clone(),
            })
            .collect();
        Track { cues, parted }
    }

    /// Whether a skipped song lies between two neighbours, or CC would split one row that spans
    /// both. Rows on different clocks count as parted.
    fn parted(
        &self,
        (before, first): &(Range<f64>, &Line),
        (after, second): &(Range<f64>, &Line),
        songs: &[Range<f64>],
    ) -> bool {
        let clock = first.start.clock;
        let gap = before.end - TOUCH..after.start + TOUCH;
        let sung = (songs.iter()).any(|song| song.start <= gap.end && gap.start <= song.end);
        if sung || clock != second.start.clock {
            return true;
        }
        if self.plays_own_file(clock, first.kind) {
            let both = before.start + TOUCH..after.end - TOUCH;
            return cuts(self.clock(self.version(clock))).any(|cut| both.contains(&cut));
        }
        let both = first.start.seconds..second.end.seconds;
        !(self.stretches(clock, first.kind, both).iter())
            .any(|at| at.start <= before.start + TOUCH && after.end <= at.end + TOUCH)
    }
}

/// Seconds into a file where the broadcast jumps.
fn cuts(clock: Clock<'_>) -> impl Iterator<Item = f64> {
    let spans = match clock {
        Clock::Mapped(spans) => spans,
        Clock::Own | Clock::Unplaced => &[],
    };
    (spans.windows(2))
        .filter(|pair| {
            let [before, after] = [&pair[0], &pair[1]].map(|span| span.broadcast - span.at);
            (after - before).abs() > TOUCH
        })
        .map(|pair| pair[1].at)
}
