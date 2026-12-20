//! One original track for the whole playback, independent of the reader's choice.

use serde::{Deserialize, Serialize};
use std::ops::Range;

use super::{Line, caption_files, captions, shown};
use crate::archive::music::Timebase;
use crate::archive::{Attachment, AttachmentKind, Clock, Item, Transcript, VersionId};
use crate::music::tracks::Bar;
use crate::music::{On, remote_version};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CaptionCue {
    pub start: f64,
    pub end: f64,
    pub text: String,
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

/// Read only as far as the first track with visible text on the playing clock.
/// A generated record, even one hidden in full, rules out automatic captions.
pub fn resolve(
    item: &Item,
    transcript: &Transcript,
    bar: &Bar,
    alone: Option<VersionId>,
    read: impl Fn(&Attachment) -> Option<Vec<u8>>,
) -> Vec<CaptionCue> {
    let place = |lines| placed(item, bar, alone, lines);
    let track = |a: &Attachment| {
        let lines = captions::read(item, a, &read(a)?)?;
        let cues = place(lines);
        (!cues.is_empty()).then_some(cues)
    };
    let segments = transcript
        .generated
        .as_ref()
        .map_or(&[][..], |g| &g.segments[..]);
    let edits = transcript
        .edits
        .as_ref()
        .map_or(&[][..], |e| &e.segments[..]);
    select(item, &read, track, || {
        let cues = place(shown(item, segments, edits));
        Ok::<_, std::convert::Infallible>(
            (transcript.generated.is_some() || !cues.is_empty()).then_some(cues),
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

fn placed(item: &Item, bar: &Bar, alone: Option<VersionId>, lines: Vec<Line>) -> Vec<CaptionCue> {
    let remote = remote_version(item).map(|v| v.id);
    let clock = |id| {
        item.versions()
            .iter()
            .find(|v| Some(v.id) == id)
            .map_or(Clock::Unplaced, |v| item.clock_map(v))
    };
    let mut cues = Vec::new();
    for line in lines {
        if line.text.trim().is_empty() {
            continue;
        }
        let mut push = |start: f64, end: f64| {
            if start < end {
                cues.push(CaptionCue {
                    start,
                    end,
                    text: line.text.clone(),
                });
            }
        };
        let range = line.start.seconds..line.end.seconds;
        let source = match line.start.clock {
            Timebase::Item => None,
            Timebase::Version(id) => Some(id),
            Timebase::RemoteVod => remote,
        };
        if bar.on == On::Remote && line.kind == super::LineKind::Caption {
            push(range.start, range.end.min(bar.clock_end));
            continue;
        }
        if alone.is_some() && source == alone {
            push(range.start, range.end.min(bar.clock_end));
            continue;
        }
        let on_item = if line.start.clock == Timebase::Item {
            vec![range.clone()]
        } else {
            project(clock(source), range.clone(), true)
        };
        if bar.on == On::Remote || alone.is_some() {
            let target = clock(alone.or(remote));
            // When the download itself defines the clock, its seconds already agree.
            for part in on_item {
                for local in project(target, part, false) {
                    push(local.start, local.end.min(bar.clock_end));
                }
            }
            continue;
        }
        if bar.pieces.is_empty() {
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
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}
