//! Builds what a channel said from what its items hold already: captions, setlists and chat. An
//! item without captions is built from those that `backfill` fetched for it. Fixed rules do it,
//! without a model or the internet.

use std::collections::BTreeMap;

use fermata_core::archive::music::{SetlistTime, SourceKind, Timebase};
use fermata_core::archive::{AttachmentKind, ChannelId, Item, ItemId};
use fermata_core::captions::file::Cue;
use fermata_core::captions::{CaptionFile, caption_clock, preferred};
use fermata_core::index::{MemoryItem, SongLine, Workspace};
use fermata_core::memory::chunk::Talk;
use fermata_core::memory::stamps::{
    RemoteSong, StampSource, extract_fan_stamps, extract_remote_songs, song_end,
};
use fermata_core::memory::{
    MemoryLine, MemoryMoment, MemorySourceKind, MemoryStamp, RawLine, RemoteCacheStatus,
    RemoteComment, SongSpan, StreamDigestInput, l0, read_aloud,
};
use fermata_core::music::tracks::Analyzed;
use fermata_core::music::{On, place};
use rsa::sha2::{Digest, Sha256};

use crate::asset::hex;
use crate::chat;
use crate::media::{Library, error, lock};
use crate::music::setlists::refreshed;

/// Singing that starts this long after a song's listed start is that song.
const LATE: f64 = 60.0;

/// Korean sentences with their start and end, or `None` while no model tells which answers count.
pub(super) type Korean = Option<Vec<(f64, f64, String)>>;

/// Reads the saved Korean of an item, on the clock that [`clock`] names.
pub(super) type ReadKorean<'a> = dyn Fn(ItemId, On) -> Korean + Send + Sync + 'a;

/// An item to look at, and the stamp it was built with.
struct Known {
    record: Item,
    source: Source,
    stamp: Option<MemoryStamp>,
    watched: bool,
}

/// Where an item's captions come from, with their stamp.
enum Source {
    Archive(String),
    /// Fetched for an item that the Archive has none of.
    Fetched(String),
}

impl Source {
    /// What the Archive has always comes before what was fetched.
    fn of(saved: Option<&String>, fetched: impl FnOnce() -> Option<String>) -> Option<Self> {
        (saved.cloned().map(Self::Archive)).or_else(|| fetched().map(Self::Fetched))
    }

    fn stamp(&self) -> &String {
        let (Self::Archive(stamp) | Self::Fetched(stamp)) = self;
        stamp
    }
}

/// What [`read`] finds of an item.
enum ReadOutcome {
    Rows {
        kind: MemorySourceKind,
        rows: Vec<RawLine>,
        /// Those that were fetched with the captions.
        comments: Vec<RemoteComment>,
    },
    /// Its source says nothing.
    Empty,
    /// Its source is no longer the one that [`Known`] names. The next sync has its new stamp.
    Changed,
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

/// Builds one item at once, such as after its captions were fetched.
pub(super) fn sync_item(
    library: &Library,
    item: ItemId,
    korean: &ReadKorean,
) -> Result<(), String> {
    let _turn = lock(&library.remembering);
    let songs = {
        let (workspace, _) = refreshed(library, || Ok(()))?;
        workspace.song_lines_by_id(&[item]).map_err(error)?
    };
    let Some(known) = known_item(library, item)? else {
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

/// The item if it is shown and has captions, fetched ones included.
fn known_item(library: &Library, item: ItemId) -> Result<Option<Known>, String> {
    let archive = lock(&library.archive);
    let workspace = lock(&library.workspace);
    let entry = workspace.items_by_id(&[item]).map_err(error)?.remove(&item);
    let hidden = workspace.hidden_of(&[item]).map_err(error)?;
    let Some(entry) = entry.filter(|_| hidden.is_empty()) else {
        return Ok(None);
    };
    let fetched = workspace.remote_captions(item).map_err(error)?;
    let saved = archive.catalog().captions.get(&item);
    let Some(source) = Source::of(saved, || fetched) else {
        return Ok(None);
    };
    let facts = workspace.item_facts_of(&[item]).map_err(error)?;
    Ok(Some(Known {
        record: entry.record,
        source,
        stamp: workspace.memory_stamp(item).map_err(error)?,
        watched: facts.played(item).is_some(),
    }))
}

/// The channel's shown items with captions, fetched ones included. Drops those that lost them.
fn known(library: &Library, channel: ChannelId) -> Result<BTreeMap<ItemId, Known>, String> {
    let archive = lock(&library.archive);
    let mut workspace = lock(&library.workspace);
    let mut stamps = workspace.memory_stamps(channel).map_err(error)?;
    let hidden = workspace.hidden().map_err(error)?;
    let saved = &archive.catalog().captions;
    let fetched = workspace
        .channel_remote_cache_stamps(channel)
        .map_err(error)?;
    let source = |item: &ItemId| {
        Source::of(saved.get(item), || {
            let (status, stamp) = fetched.get(item)?;
            (*status == RemoteCacheStatus::Ok).then(|| MemoryStamp::remote(stamp))
        })
    };
    let mut items = workspace.items_of(channel).map_err(error)?;
    items.retain(|item, _| !hidden.contains(item) && source(item).is_some());
    let ids: Vec<ItemId> = items.keys().copied().collect();
    let facts = workspace.item_facts_of(&ids).map_err(error)?;
    let found = (items.into_iter())
        .filter_map(|(item, entry)| {
            let known = Known {
                record: entry.record,
                source: source(&item)?,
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
    if !connected && built(&|built| built.matches_captions(known.source.stamp())) {
        return Ok(());
    }
    let mut songs = song_spans(record, lines, &singing(&lock(&library.workspace), record)?);
    let inputs = if connected {
        fingerprint(library, known, &songs)
    } else {
        // Differs from every fingerprint, so the Archive's return builds the item again.
        "away".to_owned()
    };
    let mut stamp = MemoryStamp::new(known.source.stamp().clone(), inputs, None);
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
    let (source_kind, mut rows, comments) = match read(library, item, known)? {
        ReadOutcome::Rows {
            kind,
            rows,
            comments,
        } => (kind, rows, comments),
        ReadOutcome::Empty => {
            return lock(&library.workspace)
                .delete_memory_item(item)
                .map_err(error);
        }
        ReadOutcome::Changed => return Ok(()),
    };
    // A setlist tells better than comments.
    let fetched_songs = if lines.is_empty() {
        remote_songs(record, &comments)
    } else {
        Vec::new()
    };
    songs.extend(fetched_songs.iter().map(|song| SongSpan {
        song_key: song.key.clone(),
        start_s: song.start_s,
        end_s: song.end_s,
    }));
    attach(&mut rows, sentences.unwrap_or_default());
    let talk = Talk::new(rows, &songs);
    let mut moments = fan_stamps(library, record, &comments, &talk.lines, &songs, connected);
    let (chat, said) = if connected {
        chat::memory_chat(library, item)?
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
        remote_songs: &fetched_songs,
        talk: &talk,
        digest: &digest,
        read_aloud: &read_aloud,
    };
    lock(&library.workspace)
        .put_memory_item(&new)
        .map_err(error)?;
    Ok(())
}

fn read(library: &Library, item: ItemId, known: &Known) -> Result<ReadOutcome, String> {
    let record = &known.record;
    let archive = lock(&library.archive);
    let saved = archive.catalog().captions.get(&item);
    let workspace = lock(&library.workspace);
    let (found, comments) = match &known.source {
        Source::Archive(stamp) => {
            if saved != Some(stamp) {
                return Ok(ReadOutcome::Changed);
            }
            let captions = workspace.captions(item).map_err(error)?;
            drop((archive, workspace));
            (source(record, captions), Vec::new())
        }
        Source::Fetched(stamp) => {
            let fetched = workspace.remote_caption_cache(item).map_err(error)?;
            let fetched =
                fetched.filter(|one| saved.is_none() && MemoryStamp::remote(&one.stamp) == *stamp);
            drop((archive, workspace));
            let Some(fetched) = fetched else {
                return Ok(ReadOutcome::Changed);
            };
            let rows = rows(record, fetched.cues);
            let found = (!rows.is_empty()).then_some((MemorySourceKind::RemoteCaption, rows));
            (found, fetched.comments)
        }
    };
    Ok(match found {
        Some((kind, rows)) => ReadOutcome::Rows {
            kind,
            rows,
            comments,
        },
        None => ReadOutcome::Empty,
    })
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

/// The cues that the item's [`clock`] places, in the order of their starts on it.
fn rows(record: &Item, cues: Vec<Cue>) -> Vec<RawLine> {
    let place = online(record, caption_clock(record));
    let mut rows: Vec<_> = (cues.into_iter())
        .filter(|cue| !cue.text.trim().is_empty())
        .filter_map(|cue| {
            Some(RawLine {
                start_s: place(cue.start, false)?,
                end_s: place(cue.end, true)?,
                text: cue.text,
                text_ko: None,
            })
        })
        .collect();
    rows.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    rows
}

/// The rows of the caption file that comes first among those with any.
fn source(record: &Item, captions: Vec<CaptionFile>) -> Option<(MemorySourceKind, Vec<RawLine>)> {
    let mut files: BTreeMap<String, Vec<RawLine>> = (captions.into_iter())
        .map(|one| (one.name, rows(record, one.cues)))
        .collect();
    let has_rows = |name: &str| files.get(name).is_some_and(|rows| !rows.is_empty());
    let found = preferred(record, has_rows)?;
    let kind = if matches!(found.kind, AttachmentKind::AutomaticCaptions(_)) {
        MemorySourceKind::AutoCaption
    } else {
        MemorySourceKind::PublisherCaption
    };
    Some((kind, files.remove(&found.file)?))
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
/// where [`song_end`] says when nothing was heard there.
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
        let end_s = song_end(start, sung, next);
        spans.extend(line.distinct().map(|song| SongSpan {
            song_key: song.key.clone(),
            start_s: start,
            end_s,
        }));
    }
    spans
}

/// Names everything beside the captions that the item's memory is made of.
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
    let setlists = (lock(&library.archive)
        .catalog()
        .music
        .sources
        .get(&record.id()))
    .map(|sources| sources.sources().to_vec());
    let remote = caption_clock(record) == Timebase::RemoteVod;
    // Fetched songs end with the video. Their comments are part of the captions' stamp.
    let length = matches!(known.source, Source::Fetched(_)).then_some(record.duration);
    digest(&(songs, versions, chats, remote, setlists, length))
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
