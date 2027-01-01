//! The original captions that play with an item, one track for the whole playback.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ops::Range;

use super::file::{self, Cue};
use super::{caption_clock, caption_files};
use crate::archive::music::Timebase;
use crate::archive::{Attachment, AttachmentKind, Clock, Item, VersionId};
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
    /// For each cue, whether a cut parts it from the one before.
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

pub(crate) fn primary(language: &str) -> Option<String> {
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

pub(super) fn spoken(item: &Item, read: &impl Fn(&Attachment) -> Option<Vec<u8>>) -> String {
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

/// The captions that came with the video, with the cuts between them: the first publisher captions
/// in the spoken language with visible text on the playing clock, else the first such automatic
/// captions.
///
/// Reads only as far as that track.
pub fn published(
    item: &Item,
    bar: &Bar,
    alone: Option<VersionId>,
    read: impl Fn(&Attachment) -> Option<Vec<u8>>,
) -> Option<Track> {
    let source = remote_version(item);
    let placing = Placing {
        item,
        bar,
        alone,
        source: source.map(|v| v.id),
        clock: if caption_clock(item) == Timebase::Item {
            Clock::Own
        } else {
            source.map_or(Clock::Unplaced, |v| item.clock_map(v))
        },
    };
    let captions = |a: &Attachment| {
        let track = placing.track(&file::cues(a, &read(a)?)?);
        (!track.cues.is_empty()).then_some(track)
    };
    let spoken = spoken(item, &read);
    let publisher = caption_files(item).filter(|a| match &a.kind {
        AttachmentKind::Subtitles(Some(language)) => primary(language).as_ref() == Some(&spoken),
        _ => false,
    });
    let automatic =
        caption_files(item).filter(|a| matches!(a.kind, AttachmentKind::AutomaticCaptions(_)));
    publisher.chain(automatic).find_map(captions)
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

/// Where a track's cues show on the playing clock.
struct Placing<'a> {
    item: &'a Item,
    bar: &'a Bar,
    alone: Option<VersionId>,
    /// The version whose seconds the cues count, if the item has it.
    source: Option<VersionId>,
    /// Where the cues' seconds fall on the item's clock.
    clock: Clock<'a>,
}

impl Placing<'_> {
    /// Whether the playing clock counts the seconds of the cues' own file.
    fn plays_own_file(&self) -> bool {
        self.bar.on == On::Remote || (self.alone.is_some() && self.source == self.alone)
    }

    /// The stretches of the playing clock that show `range` of the cues' seconds, in no order.
    fn stretches(&self, range: Range<f64>) -> Vec<Range<f64>> {
        let bar = self.bar;
        let mut found = Vec::new();
        let mut push = |start: f64, end: f64| {
            if start < end {
                found.push(start..end);
            }
        };
        if self.plays_own_file() {
            push(range.start, range.end.min(bar.clock_end));
            return found;
        }
        let on_item = project(self.clock, range.clone(), true);
        if let Some(alone) = self.alone {
            let target = (self.item.versions().iter())
                .find(|v| v.id == alone)
                .map_or(Clock::Unplaced, |v| self.item.clock_map(v));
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
                } else if self.source == Some(piece.version) {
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

    /// Cues that start to show together go by where each starts on the item's clock, and one that
    /// starts where nothing places it comes last.
    fn track(&self, cues: &[Cue]) -> Track {
        let mut shown: Vec<(Range<f64>, &Cue)> = (cues.iter())
            .filter(|cue| !cue.text.trim().is_empty())
            .flat_map(|cue| {
                (self.stretches(cue.start..cue.end).into_iter()).map(move |at| (at, cue))
            })
            .collect();
        let from = |cue: &Cue| {
            (self.clock.to_item(cue.start)).map_or(f64::INFINITY, |seconds| seconds.max(0.0))
        };
        shown.sort_by(|(a, first), (b, second)| {
            (a.start.total_cmp(&b.start)).then_with(|| from(first).total_cmp(&from(second)))
        });
        let parted = (0..shown.len())
            .map(|at| at > 0 && self.parted(&shown[at - 1], &shown[at]))
            .collect();
        let cues = (shown.into_iter())
            .map(|(at, cue)| CaptionCue {
                start: at.start,
                end: at.end,
                text: cue.text.clone(),
            })
            .collect();
        Track { cues, parted }
    }

    /// Whether CC would split one cue that spans two neighbours.
    fn parted(
        &self,
        (before, first): &(Range<f64>, &Cue),
        (after, second): &(Range<f64>, &Cue),
    ) -> bool {
        if self.plays_own_file() {
            let both = before.start + TOUCH..after.end - TOUCH;
            return cuts(self.clock).any(|cut| both.contains(&cut));
        }
        !(self.stretches(first.start..second.end).iter())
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

#[cfg(test)]
#[path = "original_tests.rs"]
mod tests;
