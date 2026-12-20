//! The watch panel's transcript: the sources an item has, the rows of the one it shows on the bar
//! the player plays, and the person's edits of Fermata's transcript. Captions stay as served.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use super::{Line, LineKind, covers};
use crate::archive::music::{SetlistTime, Timebase};
use crate::archive::{
    Attachment, AttachmentKind, EditSegment, Item, Segment, Transcript, TranscriptEdits,
    TranscriptSegmentId, TranscriptSource, TranscriptSpan, VersionId,
};
use crate::music::On;
use crate::music::tracks::Bar;

/// How long a row the person adds lasts at most.
const ADDED_SECONDS: f64 = 10.0;

/// The key of Fermata's transcript among the sources, as the person's choice names it.
pub const GENERATED: &str = "generated";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum TranscriptSourceKind {
    /// Fermata's transcript with the person's edits.
    Generated,
    /// Publisher captions.
    Subtitles,
    /// YouTube's automatic captions.
    Automatic,
}

/// One source the tab can show.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TranscriptOption {
    /// [`GENERATED`], or the caption attachment's file name.
    pub key: String,
    pub kind: TranscriptSourceKind,
    /// The captions' language, where their file name gives one.
    pub language: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TranscriptTime {
    /// As written, on its own clock.
    pub seconds: f64,
    /// On the bar the player plays, where something places it.
    pub at: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum TranscriptRowKind {
    Generated,
    /// The person's text in place of generated segments.
    Edited,
    /// The person's segment that covers no generated one.
    Added,
    /// A generated segment that the person hid.
    Hidden,
    /// Singing that the run left out.
    Skipped,
    Caption,
}

/// What a text edit changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TranscriptTarget {
    /// A generated segment, by its times as written.
    Generated {
        start: f64,
        end: f64,
        version: Option<VersionId>,
    },
    /// One of the person's segments.
    Edited { id: TranscriptSegmentId },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TranscriptRow {
    /// Unique in the view.
    pub key: String,
    pub kind: TranscriptRowKind,
    pub start: TranscriptTime,
    pub end: TranscriptTime,
    pub text: String,
    /// What a text edit of the row changes. Only rows of Fermata's transcript have one.
    pub target: Option<TranscriptTarget>,
    /// The person's segment that `restore` removes: the row's own, or the one that hides it.
    pub edit: Option<TranscriptSegmentId>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TranscriptView {
    /// The edit record's revision, which the next edit names. 0 before the first edit.
    pub revision: u32,
    /// In the order the tab falls back through them: Fermata's transcript, publisher captions,
    /// then automatic captions. Online, captions only.
    pub sources: Vec<TranscriptOption>,
    /// The key of the shown source, `None` without any.
    pub shown: Option<String>,
    /// A run succeeded, so `다시 생성` replaces its result.
    pub generated: bool,
    /// The shown source's rows by their start on the bar, then unplaced ones.
    pub rows: Vec<TranscriptRow>,
}

/// One edit of the person's.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TranscriptEdit {
    /// Replaces a row's text. Empty text hides the row.
    Text {
        target: TranscriptTarget,
        text: String,
    },
    /// Removes the person's segment, which restores what it hid.
    Restore { id: TranscriptSegmentId },
    /// Adds a row at `at` seconds on the bar, ending at the next row, at most 10 seconds later.
    Add { at: f64, text: String },
    /// Shows [`GENERATED`] or a caption attachment by its file name.
    Choose { source: String },
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TranscriptEditError {
    /// The row the edit names is gone, such as after a rerun.
    #[error("changed")]
    Changed,
    #[error("online Watch shows captions read-only")]
    Online,
    #[error("an added row needs text")]
    Empty,
    #[error("no room for a row here")]
    NoRoom,
    #[error("the item has no such transcript source")]
    UnknownSource,
}

/// The sources of `item`, without reading any caption file. Caption attachments in a format
/// Fermata does not read are left out.
pub fn sources(item: &Item, transcript: &Transcript, on: On) -> Vec<TranscriptOption> {
    let edited = (transcript.edits.iter()).any(|edits| !edits.segments.is_empty());
    let generated = on == On::Item && (transcript.generated.is_some() || edited);
    let mut found: Vec<TranscriptOption> = (generated.then(|| TranscriptOption {
        key: GENERATED.to_owned(),
        kind: TranscriptSourceKind::Generated,
        language: None,
    }))
    .into_iter()
    .collect();
    for automatic in [false, true] {
        found.extend(
            (item.attachments().iter())
                .filter(|a| super::captions::Format::of(&a.file).is_some())
                .filter_map(|a| match &a.kind {
                    AttachmentKind::Subtitles(language) if !automatic => {
                        Some((a, TranscriptSourceKind::Subtitles, language.clone()))
                    }
                    AttachmentKind::AutomaticCaptions(language) if automatic => {
                        Some((a, TranscriptSourceKind::Automatic, Some(language.clone())))
                    }
                    _ => None,
                })
                .map(|(a, kind, language)| TranscriptOption {
                    key: a.file.clone(),
                    kind,
                    language,
                }),
        );
    }
    found
}

/// The source the tab shows: `pick` where the item has it, else the person's choice, else the
/// first source.
pub fn shown<'a>(
    sources: &'a [TranscriptOption],
    transcript: &Transcript,
    pick: Option<&str>,
) -> Option<&'a TranscriptOption> {
    let chosen = (transcript.edits.as_ref())
        .and_then(|edits| edits.source.clone())
        .map(String::from);
    let find = |key: &str| sources.iter().find(|source| source.key == key);
    (pick.and_then(find))
        .or_else(|| chosen.as_deref().and_then(find))
        .or_else(|| sources.first())
}

/// The caption attachment a source names.
pub fn attachment<'a>(item: &'a Item, source: &TranscriptOption) -> Option<&'a Attachment> {
    (source.kind != TranscriptSourceKind::Generated)
        .then(|| item.attachments().iter().find(|a| a.file == source.key))
        .flatten()
}

/// The view of `item` on `bar`. `captions` holds the shown caption source's rows, read by
/// [`super::captions::read`].
pub fn view(
    item: &Item,
    transcript: &Transcript,
    sources: Vec<TranscriptOption>,
    shown: Option<TranscriptOption>,
    captions: Vec<Line>,
    bar: &Bar,
) -> TranscriptView {
    let rows = match shown.as_ref().map(|source| source.kind) {
        Some(TranscriptSourceKind::Generated) => generated_rows(item, transcript, bar, true),
        Some(_) => sorted(
            (captions.into_iter().enumerate())
                .map(|(index, line)| {
                    row(
                        item,
                        bar,
                        format!("c{index}"),
                        TranscriptRowKind::Caption,
                        &line,
                    )
                })
                .collect(),
        ),
        None => Vec::new(),
    };
    TranscriptView {
        revision: revision(transcript),
        shown: shown.map(|source| source.key),
        sources,
        generated: transcript.generated.is_some(),
        rows,
    }
}

/// The record's revision as the panel names it.
pub fn revision(transcript: &Transcript) -> u32 {
    (transcript.edits.as_ref()).map_or(0, |edits| {
        u32::try_from(edits.revision()).unwrap_or(u32::MAX)
    })
}

/// The edit record after `edit`, which [`crate::archive::Archive::save_transcript_edits`]
/// saves. `sources` are those of the clock `bar` plays. Online Watch is read-only.
pub fn apply(
    item: &Item,
    transcript: &Transcript,
    sources: &[TranscriptOption],
    edit: TranscriptEdit,
    bar: &Bar,
) -> Result<TranscriptEdits, TranscriptEditError> {
    if bar.on != On::Item {
        return Err(TranscriptEditError::Online);
    }
    let mut draft = (transcript.edits.clone()).unwrap_or_else(|| TranscriptEdits::new(item.id()));
    let generated = (transcript.generated.as_ref()).map_or(&[][..], |g| &g.segments[..]);
    match edit {
        TranscriptEdit::Choose { source } => {
            if !sources.iter().any(|found| found.key == source) {
                return Err(TranscriptEditError::UnknownSource);
            }
            draft.source = Some(TranscriptSource::from(source));
        }
        TranscriptEdit::Text {
            target:
                TranscriptTarget::Generated {
                    start,
                    end,
                    version,
                },
            text,
        } => {
            let span = TranscriptSpan::new(start, end, version);
            // A row the person already changed is no longer the generated one the edit saw.
            let segment = (generated.iter())
                .find(|segment| segment.span() == span)
                .filter(|_| !(draft.segments.iter()).any(|edit| covers(item, edit.span(), span)))
                .ok_or(TranscriptEditError::Changed)?;
            let text = text.trim();
            if text != segment.text.trim() {
                draft.segments.push(EditSegment::new(span, text));
            }
        }
        TranscriptEdit::Text {
            target: TranscriptTarget::Edited { id },
            text,
        } => {
            let text = text.trim().to_owned();
            let segment = draft.segment_mut(id).ok_or(TranscriptEditError::Changed)?;
            let span = segment.span();
            if !text.is_empty() || hides_any(item, span, generated) {
                segment.text = text;
            } else {
                draft.remove_segment(id);
            }
        }
        TranscriptEdit::Restore { id } => {
            if !draft.remove_segment(id) {
                return Err(TranscriptEditError::Changed);
            }
        }
        TranscriptEdit::Add { at, text } => {
            let text = text.trim();
            if text.is_empty() {
                return Err(TranscriptEditError::Empty);
            }
            let rows = generated_rows(item, transcript, bar, false);
            let span = added(bar, &rows, at).ok_or(TranscriptEditError::NoRoom)?;
            draft.segments.push(EditSegment::new(span, text));
        }
    }
    Ok(draft)
}

/// A new row's times: from `at` on the bar to the next row's start, at most 10 seconds later,
/// within the clock or the stretch past its end that plays `at`.
fn added(bar: &Bar, rows: &[TranscriptRow], at: f64) -> Option<TranscriptSpan> {
    if !at.is_finite() || at < 0.0 {
        return None;
    }
    // A row that starts within a millisecond of `at` is the one the new row replaces.
    let next = (rows.iter())
        .filter_map(|row| row.start.at)
        .filter(|start| *start >= at + 0.001)
        .fold(at + ADDED_SECONDS, f64::min);
    let until = if at < bar.clock_end {
        bar.clock_end
    } else {
        (bar.pieces.iter())
            .find(|piece| piece.start <= at && at < piece.end)
            .map_or(at, |piece| piece.end)
    };
    let written = bar.written(at);
    let version = match written.clock {
        Timebase::Item => None,
        Timebase::Version(id) => Some(id),
        Timebase::RemoteVod => return None,
    };
    let end = written.seconds + next.min(until) - at;
    let span = TranscriptSpan::new(written.seconds, end, version);
    (span.start() < span.end()).then_some(span)
}

fn hides_any(item: &Item, span: TranscriptSpan, generated: &[Segment]) -> bool {
    (generated.iter()).any(|segment| covers(item, span, segment.span()))
}

/// Rows of Fermata's transcript with the person's edits, and its skipped singing. Hidden rows
/// only where `hidden`.
fn generated_rows(
    item: &Item,
    transcript: &Transcript,
    bar: &Bar,
    hidden: bool,
) -> Vec<TranscriptRow> {
    let edits = (transcript.edits.as_ref()).map_or(&[][..], |edits| &edits.segments[..]);
    let mut rows = Vec::new();
    if let Some(generated) = &transcript.generated {
        for (index, segment) in generated.segments.iter().enumerate() {
            let span = segment.span();
            let covering: Vec<&EditSegment> = (edits.iter())
                .filter(|edit| covers(item, edit.span(), span))
                .collect();
            let line = Line::new(LineKind::Generated, span, &segment.text);
            if covering.is_empty() {
                let mut found = row(
                    item,
                    bar,
                    format!("g{index}"),
                    TranscriptRowKind::Generated,
                    &line,
                );
                found.target = Some(TranscriptTarget::Generated {
                    start: span.start(),
                    end: span.end(),
                    version: span.version(),
                });
                rows.push(found);
            } else if hidden && covering.iter().all(|edit| edit.text.trim().is_empty()) {
                let mut found = row(
                    item,
                    bar,
                    format!("h{index}"),
                    TranscriptRowKind::Hidden,
                    &line,
                );
                found.edit = covering.first().map(|edit| edit.id());
                rows.push(found);
            }
        }
        for (index, span) in generated.skipped.iter().enumerate() {
            let line = Line::new(LineKind::Generated, *span, "");
            rows.push(row(
                item,
                bar,
                format!("s{index}"),
                TranscriptRowKind::Skipped,
                &line,
            ));
        }
    }
    let generated = (transcript.generated.as_ref()).map_or(&[][..], |g| &g.segments[..]);
    for edit in edits.iter().filter(|edit| !edit.text.trim().is_empty()) {
        let kind = if hides_any(item, edit.span(), generated) {
            TranscriptRowKind::Edited
        } else {
            TranscriptRowKind::Added
        };
        let line = Line::new(LineKind::Edited(edit.id()), edit.span(), &edit.text);
        let mut found = row(item, bar, format!("e{}", edit.id()), kind, &line);
        found.target = Some(TranscriptTarget::Edited { id: edit.id() });
        found.edit = Some(edit.id());
        rows.push(found);
    }
    sorted(rows)
}

fn row(item: &Item, bar: &Bar, key: String, kind: TranscriptRowKind, line: &Line) -> TranscriptRow {
    let time = |time: SetlistTime, end| TranscriptTime {
        seconds: time.seconds,
        at: bar.place(item, time, end),
    };
    TranscriptRow {
        key,
        kind,
        start: time(line.start, false),
        end: time(line.end, true),
        text: line.text.clone(),
        target: None,
        edit: None,
    }
}

/// By start on the bar, then unplaced rows by their own seconds.
fn sorted(mut rows: Vec<TranscriptRow>) -> Vec<TranscriptRow> {
    rows.sort_by(|a, b| match (a.start.at, b.start.at) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.start.seconds.total_cmp(&b.start.seconds),
    });
    rows
}
