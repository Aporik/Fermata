//! Times the reads behind the app's screens and its background passes. Nothing here changes what a
//! later run reads, except that the first opening leaves the records of the item folders in the
//! Workspace, and later ones do not open them.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fermata_core::archive::{Archive, ChannelId, ItemId, SourceId};
use fermata_core::channels::{HomeList, channel_detail, home, home_list, list_channels};
use fermata_core::index::{SongLine, Workspace};
use fermata_core::library::{self, LibraryQuery, SearchScope};
use fermata_core::monitor::{Mode, Monitor};
use fermata_core::music::stats::{channel_stats, song_page};
use fermata_core::queue::{open_jobs, setlists};
use fermata_core::rules::{self, Condition, Kind};
use fermata_core::youtube::Backoff;
use fermata_core::youtube::account::SignedOut;
use fermata_core::youtube::catalog::members::SignedIn;
use jiff::tz::Offset;
use serde::Serialize;

use crate::youtube::Offline;
use crate::{Result, now, refresh_songs, text, workspace};

/// Runs each operation this many times.
pub struct Rounds(pub usize);

impl Rounds {
    /// Prints the median and the slowest round of `work`, with what `about` says of its result.
    fn time<T>(
        &self,
        name: &str,
        mut work: impl FnMut() -> Result<T>,
        about: impl Fn(&T) -> Result<String>,
    ) -> Result {
        let mut times = Vec::with_capacity(self.0);
        let mut said = String::new();
        for _ in 0..self.0 {
            let started = Instant::now();
            let found = work()?;
            times.push(started.elapsed());
            said = about(&found)?;
        }
        report(name, &mut times, &said);
        Ok(())
    }

    /// As [`Self::time`], with the size of the result as the app sends it to the window.
    fn payload<T: Serialize, E: Into<Box<dyn std::error::Error>>>(
        &self,
        name: &str,
        mut work: impl FnMut() -> std::result::Result<T, E>,
    ) -> Result {
        let size = |found: &T| Ok(format!("{} KB", serde_json::to_vec(found)?.len() / 1024));
        self.time(name, || work().map_err(Into::into), size)
    }
}

/// Prints one `name: median, slowest` line, then what `said` adds.
pub fn report(name: &str, times: &mut [Duration], said: &str) {
    times.sort();
    let Some(slowest) = times.last() else {
        return;
    };
    let median = (times[(times.len() - 1) / 2] + times[times.len() / 2]) / 2;
    let ms = |time: Duration| format!("{:.2} ms", time.as_secs_f64() * 1000.0);
    let comma = if said.is_empty() { "" } else { ", " };
    println!("{name}: {}, {}{comma}{said}", ms(median), ms(*slowest));
}

/// Channels with how many items each has, the largest first and equal ones by name.
pub fn by_size(archive: &Archive) -> Vec<(ChannelId, usize)> {
    let catalog = archive.catalog();
    let mut found: Vec<_> = (catalog.channels.iter())
        .map(|(id, entry)| {
            let items = catalog.items.values().filter(|item| item.owner == *id);
            (*id, items.count(), &entry.record.name)
        })
        .collect();
    found.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(b.2)));
    found
        .into_iter()
        .map(|(id, count, _)| (id, count))
        .collect()
}

pub fn run(root: &str, workspaces: &str, rounds: usize) -> Result {
    let rounds = Rounds(rounds.max(1));
    let (archive, mut workspace) = open(root, workspaces, &rounds)?;
    let sizes = by_size(&archive);
    let largest = sizes.first().ok_or("the Archive has no channel")?.0;
    let median = sizes[sizes.len() / 2].0;
    screens(&rounds, &archive, &workspace, [largest, median])?;
    searches(&rounds, &workspace)?;
    songs(&rounds, &mut workspace, largest)?;
    background(&rounds, archive, workspace, largest)
}

/// Opens and indexes the Archive as a launch does.
fn open(root: &str, workspaces: &str, rounds: &Rounds) -> Result<(Archive, Workspace)> {
    let mut times = [(); 5].map(|()| Vec::new());
    let mut opened = None;
    for _ in 0..rounds.0 {
        // The Archive's lock allows one at a time.
        drop(opened.take());
        let started = Instant::now();
        let mut archive = Archive::open_indexed(root, |id| workspace(id, workspaces).ok())?;
        times[1].push(started.elapsed());
        let mut workspace = workspace(archive.id(), workspaces)?;
        let indexing = Instant::now();
        archive.reindex(&mut workspace)?;
        times[2].push(indexing.elapsed());
        let saving = Instant::now();
        archive.save_scan(&mut workspace)?;
        times[4].push(saving.elapsed());
        times[0].push(started.elapsed());
        let again = Instant::now();
        archive.reindex(&mut workspace)?;
        times[3].push(again.elapsed());
        opened = Some((archive, workspace));
    }
    let (archive, workspace) = opened.ok_or("no round ran")?;
    let items = format!("{} items", archive.catalog().items.len());
    let [both, scan, index, again, save] = &mut times;
    report("open and index", both, &items);
    report("open: scan", scan, "");
    report("open: index", index, "");
    report("open: save the scan", save, "");
    report("reindex unchanged", again, "");
    Ok((archive, workspace))
}

fn screens(
    rounds: &Rounds,
    archive: &Archive,
    workspace: &Workspace,
    [largest, median]: [ChannelId; 2],
) -> Result {
    rounds.payload("list channels", || list_channels(archive, workspace))?;
    rounds.payload("home", || home(archive, workspace))?;
    for (name, list) in [
        ("home list unfinished", HomeList::Unfinished),
        ("home list new", HomeList::New),
        ("home list saved", HomeList::Saved),
    ] {
        rounds.payload(name, || home_list(archive, workspace, list))?;
    }
    rounds.payload("channel detail, largest", || {
        channel_detail(archive, workspace, largest)
    })?;
    let detail = channel_detail(archive, workspace, largest)?;
    let to_json = || Ok(serde_json::to_vec(&detail)?);
    let count = |_: &_| Ok(format!("{} items", detail.items.len()));
    rounds.time("channel detail, largest, to JSON", to_json, count)?;
    rounds.payload("channel detail, median", || {
        channel_detail(archive, workspace, median)
    })?;
    let ids = spaced(archive, 30);
    rounds.payload("items by 30 IDs", || library::items(workspace, &ids))?;
    rounds.payload("on air", || library::on_air(workspace))?;
    rounds.payload("own tags", || library::own_tags(workspace))?;
    rounds.payload("playlists", || library::playlists(workspace, None))?;
    let playlists = workspace.playlists()?;
    let longest = (playlists.values()).max_by_key(|entry| entry.record.entries().len());
    if let Some(entry) = longest {
        let id = entry.record.id();
        rounds.payload("one playlist", || library::playlist(workspace, id))?;
    }
    Ok(())
}

/// `count` items spread over the Archive in the order of their videos, the same after each seed.
fn spaced(archive: &Archive, count: usize) -> Vec<ItemId> {
    let mut items: Vec<_> = (archive.catalog().items.values())
        .map(|entry| (entry.record.source().map(|s| &s.id), entry.record.id()))
        .collect();
    items.sort();
    let step = items.len().div_ceil(count).max(1);
    items.into_iter().step_by(step).map(|(_, id)| id).collect()
}

fn searches(rounds: &Rounds, workspace: &Workspace) -> Result {
    let library = |name: &str, query: LibraryQuery| {
        let size = serde_json::to_vec(&library::search(workspace, &query)?)?.len() / 1024;
        rounds.time(
            name,
            || Ok(library::search(workspace, &query)?),
            |found| Ok(format!("{size} KB, {} items match", found.counts.all)),
        )
    };
    library("search library, no text", LibraryQuery::new(""))?;
    library(
        "search library, one word",
        LibraryQuery::new(text::COMMON_WORD),
    )?;
    let mut tagged = LibraryQuery::new("");
    tagged.tag = Some(text::tag(7));
    library("search library, one tag", tagged)?;
    for (name, word) in [
        ("search transcripts, common word", text::SPOKEN_WORD),
        ("search transcripts, absent word", text::ABSENT_WORD),
    ] {
        let scope = SearchScope::new(word);
        let search = || Ok(library::search_transcripts(workspace, &scope)?);
        rounds.time(name, search, |found| Ok(format!("{} hits", found.count)))?;
    }
    Ok(())
}

fn songs(rounds: &Rounds, workspace: &mut Workspace, largest: ChannelId) -> Result {
    refresh_songs(workspace)?;
    let refresh = || refresh_songs(workspace).map(drop);
    rounds.time("refresh song lines, unchanged", refresh, |()| {
        Ok(String::new())
    })?;
    let catalog = refresh_songs(workspace)?;
    let scope = SearchScope::new(text::song(0).0);
    let search = || Ok(library::search_songs(workspace, &scope)?);
    rounds.time("search song lines", search, |found| {
        Ok(format!("{} lines", found.count))
    })?;
    if let Some(key) = most_sung(workspace)? {
        rounds.payload("song page, most sung", || {
            song_page(workspace, &catalog, &key, now(), Offset::UTC)
        })?;
    }
    rounds.payload("channel statistics, largest", || {
        channel_stats(workspace, largest, now(), Offset::UTC)
    })
}

/// The key of the song on the most lines, and of equal ones the first by title.
fn most_sung(workspace: &Workspace) -> Result<Option<String>> {
    let lines = workspace.song_lines()?;
    let mut songs: Vec<_> = (lines.values().flatten())
        .flat_map(SongLine::distinct)
        .map(|song| (&song.title, &song.artist, &song.key))
        .collect();
    songs.sort();
    let most = songs
        .chunk_by(|a, b| a == b)
        .rev()
        .max_by_key(|same| same.len());
    Ok(most.map(|same| same[0].2.clone()))
}

fn background(
    rounds: &Rounds,
    archive: Archive,
    mut workspace: Workspace,
    largest: ChannelId,
) -> Result {
    let quiet = |(): &()| Ok(String::new());
    let sync = |workspace: &mut Workspace| Ok(setlists::sync(&archive, workspace, now())?);
    sync(&mut workspace)?;
    rounds.time("setlist sync, unchanged", || sync(&mut workspace), quiet)?;
    let queue = || Ok((open_jobs(&workspace)?, workspace.hidden()?));
    let count = |(jobs, _): &(Vec<_>, _)| Ok(format!("{} open jobs", jobs.len()));
    rounds.time("downloads, open jobs", queue, count)?;
    rounds.time(
        "downloads, plans of every channel",
        || {
            let mut items = 0;
            for id in archive.catalog().channels.keys() {
                workspace.rules(*id)?;
                for batch in workspace.batches(*id)? {
                    rules::progress(&workspace, &batch)?;
                    items += batch.items.len();
                }
            }
            Ok(items)
        },
        |items| Ok(format!("{items} items in batches")),
    )?;
    for (name, kinds) in [
        ("rules preview, largest channel", Vec::new()),
        ("rules preview, its Shorts", vec![Kind::Shorts]),
    ] {
        let condition = Condition {
            kinds,
            ..Condition::default()
        };
        let preview = || Ok(rules::preview(&archive, &workspace, largest, &condition)?);
        rounds.time(name, preview, |found| {
            Ok(format!(
                "{} match, {} to queue",
                found.matched.len(),
                found.queueable.len()
            ))
        })?;
    }
    monitor(rounds, archive, workspace)
}

/// Times a step that finds nothing due, which is what the monitor does before each request and
/// after it. First every poll due at the start is put off, as when a manual scan holds the
/// channel, so nothing is sent.
fn monitor(rounds: &Rounds, archive: Archive, workspace: Workspace) -> Result {
    let sources = workspace.subscribed_channels()?.len();
    let (archive, workspace) = (Mutex::new(archive), Mutex::new(workspace));
    let backoff = Mutex::new(Backoff::default());
    let signed = SignedIn::new(Arc::new(SignedOut));
    let mut monitor = Monitor::new(Mode::Foreground);
    let mut step = || -> Result<bool> {
        let mut due = false;
        let hold = |_| -> Option<()> {
            due = true;
            None
        };
        let (archive, workspace) = (&archive, &workspace);
        let stepped = monitor.step(
            now(),
            &mut Offline,
            archive,
            workspace,
            &backoff,
            &signed,
            hold,
        );
        match stepped.error {
            Some(error) => Err(error.into()),
            None => Ok(due),
        }
    };
    while step()? {}
    rounds.time("monitor step, nothing due", step, |_| {
        Ok(format!("{sources} channels"))
    })
}

/// The first YouTube channel of the Fermata channel `id`.
pub fn source_of(archive: &Archive, id: ChannelId) -> Result<SourceId> {
    let channel = &archive.catalog().channels[&id].record;
    Ok(channel
        .sources()
        .first()
        .ok_or("the channel has no source")?
        .clone())
}

/// Opens the Archive with the Workspace file of an earlier seed.
pub fn open_seeded(root: &str, workspaces: &str) -> Result<(Archive, Workspace)> {
    let mut archive = Archive::open(Path::new(root))?;
    let mut workspace = workspace(archive.id(), workspaces)?;
    archive.reindex(&mut workspace)?;
    Ok((archive, workspace))
}
