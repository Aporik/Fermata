//! Builds what a channel said from what its items hold already: transcripts or captions, setlists,
//! chat and saved summaries. Fixed rules do it, without a model or the internet.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use fermata_core::archive::music::{SetlistTime, Timebase};
use fermata_core::archive::{AttachmentKind, ChannelId, Item, ItemId, TranscriptSource};
use fermata_core::index::{CachedTranscript, MemoryItem, SongLine};
use fermata_core::memory::chunk::Talk;
use fermata_core::memory::{
    MemoryMoment, MemorySourceKind, MemoryStamp, MomentKind, RawLine, SongSpan, StreamDigestInput,
    l0,
};
use fermata_core::music::tracks::Analyzed;
use fermata_core::music::{On, place};
use fermata_core::transcripts::{Line, caption_clock, captions, shown, shown_source};
use jiff::Timestamp;
use rsa::sha2::{Digest, Sha256};

use crate::asset::hex;
use crate::chat;
use crate::media::{Library, error, lock};
use crate::music::setlists::refreshed;

/// The longest a song counts as sung when nothing tells where it ends.
const LONGEST_SONG: f64 = 240.0;
/// Singing that starts this long after a song's listed start is that song.
const LATE: f64 = 60.0;

const SUMMARY: &str = "summary-generated.json";

/// Korean sentences with their start and end, or `None` while no model tells which answers count.
pub(super) type Korean = Option<Vec<(f64, f64, String)>>;

/// Reads the saved Korean of an item, on the clock that [`clock`] names.
pub(super) type ReadKorean<'a> = dyn Fn(ItemId, On) -> Korean + Send + Sync + 'a;

/// An item to look at, and the stamp it was built with.
struct Known {
    record: Item,
    transcript: String,
    stamp: Option<String>,
    watched: bool,
}

/// How far a run looks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Depth {
    /// Items whose sources changed. Their Korean is read with them.
    Changed,
    /// Also the Korean of every watched item, which reads the captions of each.
    Korean,
}

/// Brings the channel's memory up to date, each item on its own, and tells whether it got
/// through. `goes_on` ends it early between items. While the Archive is away, items keep what
/// they have, and only those without memory are built, from what the Workspace holds.
pub(super) fn sync(
    library: &Library,
    channel: ChannelId,
    korean: &ReadKorean,
    depth: Depth,
    goes_on: impl Fn() -> bool,
) -> Result<bool, String> {
    let _turn = lock(&library.remembering);
    let songs = {
        let (workspace, _) = refreshed(library, || Ok(()))?;
        workspace.song_lines_of(channel).map_err(error)?
    };
    let connected = library.connected();
    for (item, known) in known(library, channel)? {
        if !goes_on() {
            return Ok(false);
        }
        let lines = songs.get(&item).map_or(&[][..], Vec::as_slice);
        // One broken item must not keep the others out.
        if let Err(error) = refresh(library, item, &known, lines, connected, korean, depth) {
            eprintln!("memory: {error}");
        }
    }
    Ok(true)
}

/// The channel's shown items with a transcript or captions. Drops those that lost them.
fn known(library: &Library, channel: ChannelId) -> Result<BTreeMap<ItemId, Known>, String> {
    let archive = lock(&library.archive);
    let mut workspace = lock(&library.workspace);
    let mut stamps = workspace.memory_stamps(channel).map_err(error)?;
    let hidden = workspace.hidden().map_err(error)?;
    let transcripts = &archive.catalog().transcripts;
    let mut items = workspace.items_of(channel).map_err(error)?;
    items.retain(|item, _| transcripts.contains_key(item) && !hidden.contains(item));
    let ids: Vec<ItemId> = items.keys().copied().collect();
    let facts = workspace.item_facts_of(&ids).map_err(error)?;
    let found = (items.into_iter())
        .map(|(item, entry)| {
            let known = Known {
                record: entry.record,
                transcript: transcripts[&item].clone(),
                stamp: stamps.remove(&item),
                watched: facts.played(item).is_some(),
            };
            (item, known)
        })
        .collect();
    // What the person hid stays, since showing it again needs it.
    for item in stamps.into_keys().filter(|item| !hidden.contains(item)) {
        workspace.delete_memory_item(item).map_err(error)?;
    }
    Ok(found)
}

fn refresh(
    library: &Library,
    item: ItemId,
    known: &Known,
    lines: &[SongLine],
    connected: bool,
    korean: &ReadKorean,
    depth: Depth,
) -> Result<(), String> {
    let record = &known.record;
    let stamp = |inputs: String| MemoryStamp {
        transcript: known.transcript.clone(),
        inputs,
    };
    let built = |stamp: MemoryStamp| {
        (known.stamp.as_ref()).is_some_and(|built| built.starts_with(&stamp.to_string()))
    };
    if !connected && built(stamp(String::new())) {
        return Ok(());
    }
    let songs = song_spans(record, lines, &singing(library, record)?);
    let mut inputs = if connected {
        fingerprint(library, record, &songs)
    } else {
        // Differs from every fingerprint, so the Archive's return builds the item again.
        "away".to_owned()
    };
    inputs.push('|');
    let current = built(stamp(inputs.clone()));
    if current && depth == Depth::Changed {
        return Ok(());
    }
    // Only what was watched can have Korean.
    let sentences = (known.watched)
        .then(|| korean(item, clock(record)))
        .flatten();
    match &sentences {
        // Without a model to tell, the Korean that is there stays.
        None if current => return Ok(()),
        None => {}
        Some(sentences) if sentences.is_empty() => {}
        Some(sentences) => {
            let _ = write!(inputs, "ko-{}", digest(&sentences));
        }
    }
    let stamp = stamp(inputs);
    if known.stamp.as_deref() == Some(&stamp.to_string()) {
        return Ok(());
    }
    let transcript = {
        let archive = lock(&library.archive);
        if archive.catalog().transcripts.get(&item) != Some(&known.transcript) {
            // It changed since. The next sync has its new stamp.
            return Ok(());
        }
        lock(&library.workspace).transcript(item).map_err(error)?
    };
    let source = transcript.and_then(|transcript| source(record, transcript));
    let Some((source_kind, mut rows)) = source else {
        return lock(&library.workspace)
            .delete_memory_item(item)
            .map_err(error);
    };
    attach(&mut rows, sentences.unwrap_or_default());
    let talk = Talk::new(rows, &songs);
    let (chat, topics) = if connected {
        (chat::counts(library, item), topics(library, item))
    } else {
        Default::default()
    };
    let digest = l0::digest(&StreamDigestInput {
        lines: &talk.lines,
        songs: &songs,
        chat: &chat,
        known: &topics,
    });
    let new = MemoryItem {
        item,
        stamp: &stamp,
        source_kind,
        songs: &songs,
        talk: &talk,
        digest: &digest,
    };
    lock(&library.workspace)
        .put_memory_item(&new, Timestamp::now())
        .map_err(error)?;
    Ok(())
}

/// The clock that an item's memory counts on. One without saved media has only the online
/// video's.
pub(super) fn clock(record: &Item) -> On {
    if record.versions().is_empty() {
        On::Remote
    } else {
        On::Item
    }
}

/// Seconds of `time` on the item's [`clock`].
fn placed(record: &Item, time: SetlistTime, end: bool) -> Option<f64> {
    place(record, time, clock(record), end)
        // Times of an item that never had media are the item's own.
        .or_else(|| {
            (record.versions().is_empty() && time.clock == Timebase::Item).then_some(time.seconds)
        })
}

/// Where a setlist line starts on the item's [`clock`].
pub(super) fn song_start(record: &Item, line: &SongLine) -> Option<f64> {
    match clock(record) {
        On::Item => line.start,
        On::Remote => line.remote.or(line.start),
    }
}

/// The shown rows of the best source that has any, whatever the person chose for `스크립트`.
fn source(record: &Item, transcript: CachedTranscript) -> Option<(MemorySourceKind, Vec<RawLine>)> {
    let rows = |lines: Vec<Line>| -> Vec<RawLine> {
        (lines.into_iter())
            .filter_map(|line| {
                Some(RawLine {
                    start_s: placed(record, line.start, false)?,
                    end_s: placed(record, line.end, true)?,
                    text: line.text,
                    text_ko: None,
                })
            })
            .filter(|line| !line.text.trim().is_empty())
            .collect()
    };
    let generated = transcript.generated.unwrap_or_default();
    let own = rows(shown(record, &generated, &transcript.edits));
    let mut files: BTreeMap<String, Vec<RawLine>> = (transcript.captions.into_iter())
        .map(|(file, cues)| (file, rows(captions::rows(record, cues))))
        .collect();
    let has_rows = |file: &str| files.get(file).is_some_and(|rows| !rows.is_empty());
    match shown_source(record, None, !own.is_empty(), has_rows)? {
        TranscriptSource::Generated => Some((MemorySourceKind::Transcript, own)),
        TranscriptSource::Caption(file) => {
            let automatic = (record.attachments().iter())
                .filter(|attachment| attachment.file == file)
                .any(|one| matches!(one.kind, AttachmentKind::AutomaticCaptions(_)));
            let kind = if automatic {
                MemorySourceKind::AutoCaption
            } else {
                MemorySourceKind::PublisherCaption
            };
            Some((kind, files.remove(&file)?))
        }
    }
}

/// Gives each sentence to the row it shares most time with.
fn attach(rows: &mut [RawLine], sentences: Vec<(f64, f64, String)>) {
    for (start, end, korean) in sentences {
        let shared = |row: &RawLine| row.end_s.min(end) - row.start_s.max(start);
        let best = (rows.iter_mut()).max_by(|a, b| shared(a).total_cmp(&shared(b)));
        let Some(row) = best.filter(|row| shared(row) > 0.0) else {
            continue;
        };
        match &mut row.text_ko {
            Some(text) => {
                text.push(' ');
                text.push_str(&korean);
            }
            None => row.text_ko = Some(korean),
        }
    }
}

/// Where analysis heard singing, from the audio it trusts most.
fn singing(library: &Library, record: &Item) -> Result<Vec<(f64, f64)>, String> {
    let audio = lock(&library.workspace)
        .track_audio(record, record.duration.map(f64::from))
        .map_err(error)?;
    let Some((analyzed, analysis)) = audio.into_iter().next() else {
        return Ok(Vec::new());
    };
    let clock = match analyzed {
        Analyzed::Version(version) => Timebase::Version(version),
        Analyzed::Remote => Timebase::RemoteVod,
    };
    let at = |seconds, end| placed(record, SetlistTime { clock, seconds }, end);
    Ok((analysis.spans.iter())
        .filter_map(|span| Some((at(span.start, false)?, at(span.end, true)?)))
        .collect())
}

/// Each song from its listed start to the next one's. Before that it ends with the singing, or
/// after [`LONGEST_SONG`] when nothing was heard there.
fn song_spans(record: &Item, lines: &[SongLine], singing: &[(f64, f64)]) -> Vec<SongSpan> {
    let mut starts: Vec<(f64, &SongLine)> = (lines.iter())
        .filter_map(|line| Some((song_start(record, line)?, line)))
        .collect();
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut spans = Vec::new();
    for &(start, line) in &starts {
        let next = (starts.iter().map(|(at, _)| *at)).find(|at| *at > start);
        let next = next.unwrap_or(f64::INFINITY);
        let sung = (singing.iter())
            .find(|(from, to)| *to > start && *from < next.min(start + LATE))
            .map(|(_, to)| *to);
        let end_s = sung.unwrap_or(start + LONGEST_SONG).min(next);
        spans.extend(line.distinct().map(|song| SongSpan {
            song_key: song.key.clone(),
            start_s: start,
            end_s,
        }));
    }
    spans
}

/// Names everything beside the transcript that the item's memory is made of.
fn fingerprint(library: &Library, record: &Item, songs: &[SongSpan]) -> String {
    let songs: Vec<_> = (songs.iter())
        .map(|song| (&song.song_key, song.start_s, song.end_s))
        .collect();
    let versions: Vec<_> = (record.versions().iter())
        .map(|version| (version.id, &version.map))
        .collect();
    let chats: Vec<_> = (record.attachments().iter())
        .filter(|attachment| attachment.kind == AttachmentKind::LiveChat)
        .collect();
    let folder = lock(&library.archive).item_folder(record.id());
    let summary = folder.ok().and_then(|folder| stat(&folder.join(SUMMARY)));
    let remote = caption_clock(record) == Timebase::RemoteVod;
    digest(&(songs, versions, chats, summary, remote))
}

/// A file's size and when it was last written.
fn stat(path: &Path) -> Option<(u64, Option<u128>)> {
    let found = path.metadata().ok()?;
    let written = found.modified().ok();
    let since = written.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    Some((found.len(), since.map(|since| since.as_nanos())))
}

fn digest(of: &impl serde::Serialize) -> String {
    let bytes = serde_json::to_vec(of).expect("records serialize");
    hex(&Sha256::digest(bytes)[..8])
}

/// The topics of the saved summary, each where its first segment starts.
fn topics(library: &Library, item: ItemId) -> Vec<MemoryMoment> {
    let Ok(Some(reading)) = lock(&library.archive).read_summary(item, &[]) else {
        return Vec::new();
    };
    let record = reading.record;
    (record.topics.into_iter())
        .filter_map(|topic| {
            let segment = (record.segments.iter())
                .filter(|segment| topic.segments.contains(&segment.id))
                .min_by(|a, b| a.start.total_cmp(&b.start))?;
            Some(MemoryMoment {
                kind: MomentKind::SummaryTopic,
                t_s: segment.start,
                label: topic.label,
                quote: segment.heading.clone(),
                quote_ko: None,
                song_key: None,
            })
        })
        .collect()
}
