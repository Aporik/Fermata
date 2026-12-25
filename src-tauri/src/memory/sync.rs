//! Builds what a channel said from what its items hold already: transcripts or captions, setlists,
//! chat and saved summaries. An item without a transcript or captions is built from those that
//! `backfill` fetched for it. Fixed rules do it, without a model or the internet.

use std::collections::BTreeMap;
use std::path::Path;

use fermata_core::archive::music::{SetlistTime, SourceKind, Timebase};
use fermata_core::archive::{AttachmentKind, ChannelId, Item, ItemEntry, ItemId, TranscriptSource};
use fermata_core::index::{CachedTranscript, MemoryItem, SongLine, Workspace};
use fermata_core::memory::chunk::Talk;
use fermata_core::memory::stamps::{
    RemoteSong, StampSource, extract_fan_stamps, extract_remote_songs,
};
use fermata_core::memory::{
    MemoryLine, MemoryMoment, MemorySourceKind, MemoryStamp, MomentKind, RawLine,
    RemoteCacheStatus, RemoteComment, SongSpan, StreamDigestInput, l0, read_aloud,
};
use fermata_core::music::tracks::Analyzed;
use fermata_core::music::{On, place};
use fermata_core::transcripts::{Line, caption_clock, captions, shown, shown_source};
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
    /// It is built from fetched captions.
    remote: bool,
    stamp: Option<MemoryStamp>,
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

/// Builds one item of the channel at once, such as after its captions were fetched.
pub(super) fn sync_item(
    library: &Library,
    channel: ChannelId,
    item: ItemId,
    korean: &ReadKorean,
) -> Result<(), String> {
    let _turn = lock(&library.remembering);
    let songs = {
        let (workspace, _) = refreshed(library, || Ok(()))?;
        workspace.song_lines_by_id(&[item]).map_err(error)?
    };
    let Some(known) = known(library, channel)?.remove(&item) else {
        return Ok(());
    };
    let lines = songs.get(&item).map_or(&[][..], Vec::as_slice);
    let connected = library.connected();
    refresh(
        library,
        item,
        &known,
        lines,
        connected,
        korean,
        Depth::Changed,
    )
}

/// The channel's shown items with a transcript or captions, fetched ones included. Drops those
/// that lost them. What the Archive has always comes before what was fetched.
fn known(library: &Library, channel: ChannelId) -> Result<BTreeMap<ItemId, Known>, String> {
    let archive = lock(&library.archive);
    let mut workspace = lock(&library.workspace);
    let mut stamps = workspace.memory_stamps(channel).map_err(error)?;
    let hidden = workspace.hidden().map_err(error)?;
    let transcripts = &archive.catalog().transcripts;
    let mut items = workspace.items_of(channel).map_err(error)?;
    let fetched = workspace
        .channel_remote_cache_stamps(channel)
        .map_err(error)?;
    let source = |item: &ItemId| {
        let saved = transcripts.get(item).map(|stamp| (stamp.clone(), false));
        saved.or_else(|| {
            let (status, stamp) = fetched.get(item)?;
            (*status == RemoteCacheStatus::Ok).then(|| (MemoryStamp::remote(stamp), true))
        })
    };
    items.retain(|item, _| !hidden.contains(item) && source(item).is_some());
    let ids: Vec<ItemId> = items.keys().copied().collect();
    let facts = workspace.item_facts_of(&ids).map_err(error)?;
    let found = (items.into_iter())
        .filter_map(|(item, entry)| {
            let (transcript, remote) = source(&item)?;
            let known = Known {
                record: entry.record,
                transcript,
                remote,
                stamp: stamps.remove(&item),
                watched: facts.played(item).is_some(),
            };
            Some((item, known))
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
    let built = |same: &dyn Fn(&MemoryStamp) -> bool| known.stamp.as_ref().is_some_and(same);
    if !connected && built(&|built| built.matches_transcript(&known.transcript)) {
        return Ok(());
    }
    let mut songs = song_spans(record, lines, &singing(&lock(&library.workspace), record)?);
    let inputs = if connected {
        fingerprint(library, known, &songs)
    } else {
        // Differs from every fingerprint, so the Archive's return builds the item again.
        "away".to_owned()
    };
    let mut stamp = MemoryStamp::new(known.transcript.clone(), inputs, None);
    let current = built(&|built| built.same_sources(&stamp));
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
        Some(sentences) => stamp.korean = Some(digest(sentences)),
    }
    if built(&|built| built.same_all(&stamp)) {
        return Ok(());
    }
    let Some((source, comments)) = read(library, item, known)? else {
        // It changed since. The next sync has its new stamp.
        return Ok(());
    };
    if known.remote && lines.is_empty() {
        songs = (remote_songs(record, &comments).into_iter())
            .map(|song| SongSpan {
                song_key: song.key,
                start_s: song.start_s,
                end_s: song.end_s,
            })
            .collect();
    }
    let Some((source_kind, mut rows)) = source else {
        return lock(&library.workspace)
            .delete_memory_item(item)
            .map_err(error);
    };
    attach(&mut rows, sentences.unwrap_or_default());
    let talk = Talk::new(rows, &songs);
    let mut moments = fan_stamps(library, record, &comments, &talk.lines, &songs, connected);
    let (chat, said) = if connected {
        moments.extend(topics(library, item));
        chat::memory_chat(library, item)
    } else {
        Default::default()
    };
    let read_aloud = read_aloud::match_chat(&talk.lines, &said);
    moments.extend(read_aloud::qa_moments(&talk.lines, &read_aloud));
    let digest = l0::digest(&StreamDigestInput {
        lines: &talk.lines,
        songs: &songs,
        chat: &chat,
        known: &moments,
    });
    let new = MemoryItem {
        item,
        stamp: &stamp,
        source_kind,
        songs: &songs,
        talk: &talk,
        digest: &digest,
        read_aloud: &read_aloud,
    };
    lock(&library.workspace)
        .put_memory_item(&new)
        .map_err(error)?;
    Ok(())
}

/// The item's rows with their kind, if it has any, and the comments fetched with them. `None` when
/// its source is no longer the one that `known` names.
#[expect(clippy::type_complexity, reason = "read in one place")]
fn read(
    library: &Library,
    item: ItemId,
    known: &Known,
) -> Result<Option<(Option<(MemorySourceKind, Vec<RawLine>)>, Vec<RemoteComment>)>, String> {
    let record = &known.record;
    let archive = lock(&library.archive);
    let saved = archive.catalog().transcripts.get(&item);
    let workspace = lock(&library.workspace);
    if !known.remote {
        if saved != Some(&known.transcript) {
            return Ok(None);
        }
        let transcript = workspace.transcript(item).map_err(error)?;
        drop((archive, workspace));
        let source = transcript.and_then(|transcript| source(record, transcript));
        return Ok(Some((source, Vec::new())));
    }
    if saved.is_some() {
        return Ok(None);
    }
    let fetched = workspace.remote_caption_cache(item).map_err(error)?;
    drop((archive, workspace));
    let fetched = fetched.filter(|one| MemoryStamp::remote(&one.stamp) == known.transcript);
    Ok(fetched.map(|fetched| {
        let rows = rows(record, captions::rows(record, fetched.cues));
        let source = (!rows.is_empty()).then_some((MemorySourceKind::RemoteCaption, rows));
        (source, fetched.comments)
    }))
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

fn rows(record: &Item, lines: Vec<Line>) -> Vec<RawLine> {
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
}

/// The shown rows of the best source that has any, whatever the person chose for `스크립트`.
fn source(record: &Item, transcript: CachedTranscript) -> Option<(MemorySourceKind, Vec<RawLine>)> {
    let rows = |lines| rows(record, lines);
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
pub(super) fn singing(workspace: &Workspace, record: &Item) -> Result<Vec<(f64, f64)>, String> {
    let audio = workspace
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
pub(super) fn song_spans(
    record: &Item,
    lines: &[SongLine],
    singing: &[(f64, f64)],
) -> Vec<SongSpan> {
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
fn fingerprint(library: &Library, known: &Known, songs: &[SongSpan]) -> String {
    let record = &known.record;
    let songs: Vec<_> = (songs.iter())
        .map(|song| (&song.song_key, song.start_s, song.end_s))
        .collect();
    let versions: Vec<_> = (record.versions().iter())
        .map(|version| (version.id, &version.map))
        .collect();
    let chats: Vec<_> = (record.attachments().iter())
        .filter(|attachment| attachment.kind == AttachmentKind::LiveChat)
        .collect();
    let (folder, setlists) = {
        let archive = lock(&library.archive);
        let setlists = (archive.catalog().music.sources.get(&record.id()))
            .map(|sources| sources.sources().to_vec());
        (archive.item_folder(record.id()), setlists)
    };
    let summary = folder.ok().and_then(|folder| stat(&folder.join(SUMMARY)));
    let remote = caption_clock(record) == Timebase::RemoteVod;
    // Fetched songs end with the video. Their comments are part of the transcript's stamp.
    let length = known.remote.then_some(record.duration);
    digest(&(songs, versions, chats, summary, remote, setlists, length))
}

/// A file's size and when it was last written.
fn stat(path: &Path) -> Option<(u64, Option<u128>)> {
    let found = path.metadata().ok()?;
    let written = found.modified().ok();
    let since = written.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    Some((found.len(), since.map(|since| since.as_nanos())))
}

pub(super) fn digest(of: &impl serde::Serialize) -> String {
    let bytes = serde_json::to_vec(of).expect("records serialize");
    hex(&Sha256::digest(bytes)[..8])
}

/// Seconds of the online video that captions, chapters and comments count on.
fn online(record: &Item, clock: Timebase) -> impl Fn(f64, bool) -> Option<f64> {
    move |seconds, end| placed(record, SetlistTime { clock, seconds }, end)
}

fn fetched_sources(comments: &[RemoteComment]) -> Vec<StampSource<'_>> {
    (comments.iter())
        .map(|comment| StampSource {
            text: &comment.text,
            stamps: &[],
            kind: if comment.is_chapters {
                SourceKind::Chapters
            } else {
                SourceKind::Comment
            },
            pinned: comment.pinned,
            uploader: comment.uploader,
        })
        .collect()
}

/// The topics that saved chapters and comments give a time, else fetched ones.
fn fan_stamps(
    library: &Library,
    record: &Item,
    comments: &[RemoteComment],
    lines: &[MemoryLine],
    songs: &[SongSpan],
    connected: bool,
) -> Vec<MemoryMoment> {
    let archive = lock(&library.archive);
    let saved = connected.then(|| archive.catalog().music.sources.get(&record.id()));
    let mut sources: Vec<StampSource> = (saved.flatten().into_iter())
        .flat_map(|saved| {
            (saved.sources().iter().filter(|state| !state.absent)).filter_map(|state| {
                let latest = saved.snapshots().get(&state.latest)?;
                Some(StampSource {
                    text: &latest.text,
                    stamps: &latest.stamps,
                    kind: latest.kind,
                    pinned: state.pinned,
                    uploader: state.uploader,
                })
            })
        })
        .collect();
    let mut clock = Timebase::RemoteVod;
    if sources.is_empty() {
        sources = fetched_sources(comments);
        clock = caption_clock(record);
    }
    let place = online(record, clock);
    extract_fan_stamps(&sources, lines, songs, |at| place(at, false))
}

/// The songs that fetched chapters and comments list, on the item's [`clock`].
fn remote_songs(record: &Item, comments: &[RemoteComment]) -> Vec<RemoteSong> {
    let place = online(record, caption_clock(record));
    let songs = extract_remote_songs(&fetched_sources(comments), record.duration.map(f64::from));
    (songs.into_iter())
        .filter_map(|song| {
            let start_s = place(song.start_s, false)?;
            let end_s = place(song.end_s, true).unwrap_or(start_s + song.end_s - song.start_s);
            Some(RemoteSong {
                start_s,
                end_s,
                ..song
            })
        })
        .collect()
}

/// The [`remote_songs`] of those of `items` that are built from fetched captions and have no
/// `lines` of a setlist.
pub(super) fn fetched_songs(
    workspace: &Workspace,
    items: &BTreeMap<ItemId, ItemEntry>,
    lines: &BTreeMap<ItemId, Vec<SongLine>>,
) -> Result<BTreeMap<ItemId, Vec<RemoteSong>>, String> {
    let unlisted: Vec<ItemId> = (items.keys().copied())
        .filter(|item| lines.get(item).is_none_or(Vec::is_empty))
        .collect();
    let comments = workspace.remote_comments(&unlisted).map_err(error)?;
    Ok((comments.into_iter())
        .filter_map(|(item, comments)| {
            Some((item, remote_songs(&items.get(&item)?.record, &comments)))
        })
        .collect())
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
