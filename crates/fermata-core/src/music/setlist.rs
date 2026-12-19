//! The setlist an item shows, its candidates and rows, and the edits the watch panel makes. All
//! of it derives on read from the Archive records and the catalog layers.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::catalog::{Catalog, resolve};
use super::display::tidy;
use super::parse::parse;
use super::placement::{On, place};
use super::refine::{Refined, Status, refine};
use super::tracks::Bar;
use crate::archive::Item;
use crate::archive::music::{
    AuthoredList, AuthoredRow, AuthoredRowId, Choice, Correction, Setlist, SetlistSources,
    SetlistTime, Snapshot, SongKind, SongLink, SourceKind, SourceState, Timebase,
};
use crate::youtube::setlists::suggests_singing;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// The edit revision an edit must name. Zero before the first edit.
    pub revision: u32,
    /// The effective `singing` tag.
    pub singing: bool,
    /// Collected candidates best first, then authored lists.
    pub candidates: Vec<Candidate>,
    pub shown: Option<Choice>,
    /// The shown candidate's rows by start, removed ones included.
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub choice: Choice,
    pub label: Label,
    /// Shared by every revision of one collected source, so a changed text can be recognized.
    pub source: String,
    /// As collected, or an authored list written out one row per line.
    pub text: String,
    pub times: Vec<TextTime>,
    /// Rows of an authored list.
    pub rows: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Label {
    Comment { author: Option<String> },
    Chapters,
    Authored,
}

/// A time written in a candidate's text, as a half-open range of UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextTime {
    pub start: u32,
    pub end: u32,
    /// On the view's clock, where something places it.
    pub at: Option<f64>,
}

/// One timestamp line of a snapshot, or one authored row.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RowKey {
    Line { snapshot: String, line: u32 },
    Authored { id: AuthoredRowId },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub key: RowKey,
    pub start: Option<RowTime>,
    /// The written end of a range, which a chapter never gives.
    #[serde(skip)]
    pub(super) end: Option<SetlistTime>,
    /// Milliseconds of the automatically matched recording, while the row keeps that link.
    #[serde(skip)]
    pub(super) length_ms: Option<u32>,
    /// The collected time a corrected start replaces.
    pub original: Option<RowTime>,
    /// One per linked song, else the line's own title and artist.
    pub songs: Vec<Song>,
    pub non_song: bool,
    pub links: Vec<SongLink>,
    pub removed: bool,
    /// The source lines, empty for an authored row.
    pub raw: String,
    /// The channel's first performance of a song on this line, in broadcast order.
    pub first: bool,
    /// A collected song line no catalog layer matched and whose links the person never set, so
    /// the online lookup may try its title and artist. Never an ambiguous or authored line.
    #[serde(skip)]
    pub(crate) missed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Song {
    pub title: String,
    pub artist: Option<String>,
    /// What its song page and counts go by: the link, else the normalized title and artist.
    pub key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RowTime {
    #[serde(skip)]
    pub(super) clock: Timebase,
    /// As written, in its own clock.
    pub seconds: f64,
    /// On the view's clock, where something places it.
    pub at: Option<f64>,
}

impl Row {
    /// A song line the list shows, which search and counts see.
    pub fn visible_song(&self) -> bool {
        !self.removed && !self.non_song
    }

    /// One key per distinct song.
    pub fn song_keys(&self) -> Vec<String> {
        let keys: BTreeSet<&String> = self.songs.iter().map(|song| &song.key).collect();
        keys.into_iter().cloned().collect()
    }

    /// The start on the clock `on`, where something places it there.
    pub fn start_on(&self, item: &Item, on: On) -> Option<f64> {
        let time = self.start?;
        place(
            item,
            SetlistTime {
                clock: time.clock,
                seconds: time.seconds,
            },
            on,
            false,
        )
    }
}

/// The song page key of a link.
pub fn link_key(link: &SongLink) -> String {
    let kind = match link.kind {
        SongKind::Work => "work",
        SongKind::ArtistTitle => "artist_title",
        SongKind::User => "user",
    };
    format!("{kind}:{}", link.id)
}

/// The song page key of an unlinked song.
pub fn text_key(title: &str, artist: Option<&str>) -> String {
    let artist = artist.map(super::key).unwrap_or_default();
    format!("text:{}\u{1f}{artist}", super::key(title))
}

/// The edits the watch panel makes. Each applies to the latest record.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Edit {
    Choose {
        choice: Choice,
    },
    /// Hides a collected text for good, or removes an authored list.
    Delete {
        choice: Choice,
    },
    Change {
        row: RowKey,
        change: Change,
    },
    /// Adds to the shown authored list. Any other shown list is copied first. Without `from`,
    /// starts a new list.
    Add {
        from: Option<Choice>,
        row: NewRow,
    },
    /// Leaves editing, dropping the shown authored list once it is empty.
    Done,
    /// Sets the `singing` tag, keeping an explicit off too.
    Singing {
        on: bool,
    },
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub start: Option<Start>,
    pub non_song: Option<bool>,
    /// Empty unlinks.
    pub links: Option<Vec<SongLink>>,
    pub removed: Option<bool>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Start {
    /// Back to the collected time.
    Original,
    /// Seconds on the player's clock.
    At { seconds: f64 },
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct NewRow {
    /// Seconds on the player's clock.
    pub start: Option<f64>,
    pub title: String,
    pub artist: Option<String>,
    pub non_song: bool,
    pub links: Vec<SongLink>,
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    /// The edit names a list or row that is gone or replaced.
    #[error("the setlist changed")]
    Changed,
    #[error("the edit is not valid")]
    Invalid,
    #[error(transparent)]
    Catalog(#[from] rusqlite::Error),
}

fn row_time(item: &Item, time: SetlistTime, bar: &Bar) -> RowTime {
    RowTime {
        clock: time.clock,
        seconds: time.seconds,
        at: bar.place(item, time, false),
    }
}

/// Orders collected sources as the release describes.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Rank<'a> {
    absent: bool,
    ambiguous: bool,
    place: u8,
    timed: Reverse<usize>,
    first: Timestamp,
    id: &'a str,
    /// A source's latest text before a corrected earlier one.
    earlier: bool,
}

struct Collected<'a> {
    hash: &'a str,
    snapshot: &'a Snapshot,
    rank: Rank<'a>,
}

fn collected<'a>(setlist: &'a Setlist, sources: &'a SetlistSources) -> Vec<Collected<'a>> {
    let corrected: BTreeSet<&str> = (setlist.corrections.iter())
        .map(|c| c.snapshot.as_str())
        .collect();
    let mut found = Vec::new();
    for state in sources.sources() {
        let Some(latest) = sources.snapshots().get(&state.latest) else {
            continue;
        };
        let first = (sources.snapshots().values())
            .filter(|s| s.kind == latest.kind && s.id == latest.id)
            .map(|s| s.observed)
            .min()
            .unwrap_or(latest.observed);
        let hashes = std::iter::once(state.latest.as_str()).chain(
            corrected
                .iter()
                .copied()
                .filter(|&hash| hash != state.latest)
                .filter(|&hash| {
                    sources
                        .snapshots()
                        .get(hash)
                        .is_some_and(|s| s.kind == latest.kind && s.id == latest.id)
                }),
        );
        for hash in hashes {
            if setlist.deleted.contains(hash) {
                continue;
            }
            let snapshot = &sources.snapshots()[hash];
            found.push(Collected {
                hash,
                snapshot,
                rank: rank(state, snapshot, first, hash != state.latest),
            });
        }
    }
    found.sort_by(|a, b| a.rank.cmp(&b.rank));
    found
}

fn rank<'a>(
    state: &SourceState,
    snapshot: &'a Snapshot,
    first: Timestamp,
    earlier: bool,
) -> Rank<'a> {
    let (place, high) = match snapshot.kind {
        SourceKind::Chapters => (0, true),
        SourceKind::Comment if state.pinned => (1, true),
        SourceKind::Comment if state.uploader => (2, true),
        SourceKind::Comment => (3, false),
    };
    let timed = parse(&snapshot.text, &snapshot.stamps, snapshot.kind)
        .iter()
        .filter(|entry| entry.start.is_some())
        .count();
    Rank {
        absent: state.absent,
        ambiguous: !high,
        place,
        timed: Reverse(timed),
        first,
        id: &snapshot.id,
        earlier,
    }
}

/// What the item shows, with times placed on `bar`. `catalog` matches lines that carry no link of
/// the person's and resolves the links of every line.
pub fn view(
    item: &Item,
    sources: Option<&SetlistSources>,
    setlist: Option<&Setlist>,
    catalog: &dyn Catalog,
    bar: &Bar,
) -> rusqlite::Result<View> {
    let empty = Setlist::new(item.id());
    let setlist = setlist.unwrap_or(&empty);
    let sources = sources.filter(|s| s.item() == item.id());
    let found = sources.map_or_else(Vec::new, |s| collected(setlist, s));
    let shown = shown(setlist, sources, &found);
    let mut candidates: Vec<Candidate> = (found.iter())
        .map(|c| collected_candidate(item, c, bar))
        .collect();
    for list in &setlist.authored {
        candidates.push(authored_candidate(item, list, catalog, bar)?);
    }
    let rows = match &shown {
        Some(Choice::Snapshot(hash)) => {
            let snapshot = &sources.expect("a shown snapshot has sources").snapshots()[hash];
            collected_rows(item, setlist, hash, snapshot, catalog, bar)?
                .into_iter()
                .map(|line| line.row)
                .collect()
        }
        Some(Choice::Authored(id)) => match setlist.authored.iter().find(|list| list.id() == *id) {
            Some(list) => authored_rows(item, list, catalog, bar)?,
            None => Vec::new(),
        },
        None => Vec::new(),
    };
    Ok(View {
        revision: u32::try_from(setlist.revision()).unwrap_or(u32::MAX),
        singing: setlist
            .singing
            .unwrap_or_else(|| suggests_singing(&item.title)),
        candidates,
        shown,
        rows,
    })
}

/// The explicit choice, else the best corrected candidate, else the best collected one, else the
/// latest authored list.
fn shown(
    setlist: &Setlist,
    sources: Option<&SetlistSources>,
    found: &[Collected],
) -> Option<Choice> {
    let listed = |choice: &Choice| match choice {
        Choice::Snapshot(hash) => found.iter().any(|c| c.hash == hash),
        Choice::Authored(_) => true,
    };
    if let Some(choice) = setlist.selected(sources).filter(listed) {
        return Some(choice);
    }
    let corrected = |c: &&Collected| setlist.corrections.iter().any(|x| x.snapshot == c.hash);
    (found.iter().find(corrected))
        .or_else(|| found.iter().find(|c| !c.rank.earlier))
        .map(|c| Choice::Snapshot(c.hash.to_owned()))
        .or_else(|| (setlist.authored.last()).map(|list| Choice::Authored(list.id())))
}

fn collected_candidate(item: &Item, c: &Collected, bar: &Bar) -> Candidate {
    let snapshot = c.snapshot;
    let label = match snapshot.kind {
        SourceKind::Chapters => Label::Chapters,
        SourceKind::Comment => Label::Comment {
            author: snapshot.author_handle.clone(),
        },
    };
    let times = (super::parse::times(&snapshot.text).into_iter())
        .map(|(start, end, seconds)| TextTime {
            start: u32::try_from(start).unwrap_or(u32::MAX),
            end: u32::try_from(end).unwrap_or(u32::MAX),
            at: bar.place(
                item,
                SetlistTime {
                    clock: Timebase::RemoteVod,
                    seconds: f64::from(seconds),
                },
                false,
            ),
        })
        .collect();
    Candidate {
        choice: Choice::Snapshot(c.hash.to_owned()),
        label,
        source: format!("{:?}:{}", snapshot.kind, snapshot.id),
        text: snapshot.text.clone(),
        times,
        rows: 0,
    }
}

fn format_clock(seconds: f64, long: bool) -> String {
    let whole = seconds.max(0.0).floor() as u64;
    let (h, m, s) = (whole / 3600, whole / 60 % 60, whole % 60);
    if long {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// One row per line: the time as `M:SS`, or `H:MM:SS` throughout once any reaches an hour, then
/// `title / artist`, with linked songs joined by ` + `.
fn authored_candidate(
    item: &Item,
    list: &AuthoredList,
    catalog: &dyn Catalog,
    bar: &Bar,
) -> rusqlite::Result<Candidate> {
    let rows = authored_rows(item, list, catalog, bar)?;
    let long = (rows.iter())
        .filter_map(|row| row.start)
        .any(|time| time.at.unwrap_or(time.seconds) >= 3600.0);
    let mut text = String::new();
    let mut times = Vec::new();
    for row in &rows {
        if !text.is_empty() {
            text.push('\n');
        }
        if let Some(time) = row.start {
            let start = text.encode_utf16().count();
            text.push_str(&format_clock(time.at.unwrap_or(time.seconds), long));
            times.push(TextTime {
                start: u32::try_from(start).unwrap_or(u32::MAX),
                end: u32::try_from(text.encode_utf16().count()).unwrap_or(u32::MAX),
                at: time.at,
            });
            text.push(' ');
        }
        let songs: Vec<String> = (row.songs.iter())
            .map(|song| match &song.artist {
                Some(artist) => format!("{} / {artist}", song.title),
                None => song.title.clone(),
            })
            .collect();
        text.push_str(&songs.join(" + "));
    }
    Ok(Candidate {
        choice: Choice::Authored(list.id()),
        label: Label::Authored,
        source: list.id().to_string(),
        text,
        times,
        rows: u32::try_from(list.rows.len()).unwrap_or(u32::MAX),
    })
}

fn by_start(rows: &mut [Row]) {
    // An untimed row stays after the row it followed.
    let mut last = f64::NEG_INFINITY;
    let keys: Vec<f64> = (rows.iter())
        .map(|row| {
            if let Some(time) = row.start {
                last = time.at.unwrap_or(time.seconds);
            }
            last
        })
        .collect();
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| keys[a].total_cmp(&keys[b]));
    let sorted: Vec<Row> = order.into_iter().map(|i| rows[i].clone()).collect();
    rows.clone_from_slice(&sorted);
}

fn authored_rows(
    item: &Item,
    list: &AuthoredList,
    catalog: &dyn Catalog,
    bar: &Bar,
) -> rusqlite::Result<Vec<Row>> {
    let mut rows: Vec<Row> = (list.rows.iter())
        .map(|row| {
            Ok(Row {
                key: RowKey::Authored { id: row.id() },
                start: row.start.map(|time| row_time(item, time, bar)),
                end: row.end,
                length_ms: None,
                original: None,
                songs: songs(
                    catalog,
                    &row.links,
                    &row.title,
                    row.artist.as_deref(),
                    row.non_song,
                )?,
                non_song: row.non_song,
                links: row.links.clone(),
                removed: false,
                raw: String::new(),
                first: false,
                missed: false,
            })
        })
        .collect::<rusqlite::Result<_>>()?;
    by_start(&mut rows);
    Ok(rows)
}

/// One per resolved link, else the line's own title and artist.
fn songs(
    catalog: &dyn Catalog,
    links: &[SongLink],
    title: &str,
    artist: Option<&str>,
    non_song: bool,
) -> rusqlite::Result<Vec<Song>> {
    if links.is_empty() || non_song {
        let artist = artist.filter(|_| !non_song);
        return Ok(vec![Song {
            title: title.to_owned(),
            artist: artist.map(str::to_owned),
            key: text_key(title, artist),
        }]);
    }
    (links.iter())
        .map(|link| {
            let link = resolve(catalog, link)?;
            Ok(Song {
                key: link_key(&link),
                title: link.title,
                artist: Some(link.artist),
            })
        })
        .collect()
}

fn line(entry_line: usize) -> u32 {
    u32::try_from(entry_line).unwrap_or(u32::MAX)
}

/// A collected row, its automatic match and its start as saved.
struct Line {
    row: Row,
    refined: Refined,
    start: Option<SetlistTime>,
}

/// The snapshot's rows with the person's corrections.
fn collected_rows(
    item: &Item,
    setlist: &Setlist,
    hash: &str,
    snapshot: &Snapshot,
    catalog: &dyn Catalog,
    bar: &Bar,
) -> rusqlite::Result<Vec<Line>> {
    let lines: Vec<&str> = snapshot.text.split('\n').collect();
    let refined = refine(
        parse(&snapshot.text, &snapshot.stamps, snapshot.kind),
        catalog,
    )?;
    let mut rows: Vec<Line> = refined
        .into_iter()
        .map(|refined| -> rusqlite::Result<Line> {
            let entry = &refined.entry;
            let correction =
                (setlist.corrections.iter()).find(|c| c.snapshot == hash && c.line == entry.line);
            let written = entry.start.map(|seconds| SetlistTime {
                clock: Timebase::RemoteVod,
                seconds: f64::from(seconds),
            });
            let corrected = correction.and_then(|c| c.start);
            let non_song =
                (correction.and_then(|c| c.non_song)).unwrap_or(refined.status == Status::NonSong);
            let corrected_links = correction.and_then(|c| c.links.clone());
            let missed = corrected_links.is_none() && !non_song && refined.status == Status::Parsed;
            let links = corrected_links.unwrap_or_else(|| automatic(&refined));
            let display = if non_song {
                tidy(&entry.body)
            } else {
                refined.display.title.clone()
            };
            let mut raw: Vec<usize> = std::iter::once(entry.line)
                .chain(entry.body_line)
                .chain(entry.aux.iter().map(|(n, _)| *n))
                .collect();
            raw.sort_unstable();
            raw.dedup();
            let raw: Vec<&str> = (raw.into_iter())
                .filter_map(|n| lines.get(n - 1).copied())
                .map(|l| l.trim_end_matches('\r'))
                .collect();
            let row = Row {
                key: RowKey::Line {
                    snapshot: hash.to_owned(),
                    line: line(entry.line),
                },
                start: corrected.or(written).map(|time| row_time(item, time, bar)),
                end: entry.end.map(|seconds| SetlistTime {
                    clock: Timebase::RemoteVod,
                    seconds: f64::from(seconds),
                }),
                length_ms: match &refined.status {
                    Status::Song { link, length }
                        if links.as_slice() == std::slice::from_ref(link) =>
                    {
                        *length
                    }
                    _ => None,
                },
                original: written
                    .filter(|_| corrected.is_some())
                    .map(|time| row_time(item, time, bar)),
                songs: songs(
                    catalog,
                    &links,
                    &display,
                    refined.display.artist.as_deref(),
                    non_song,
                )?,
                non_song,
                links,
                removed: correction.is_some_and(|c| c.removed),
                raw: raw.join("\n"),
                first: false,
                missed,
            };
            Ok(Line {
                row,
                refined,
                start: corrected.or(written),
            })
        })
        .collect::<rusqlite::Result<_>>()?;
    let mut keys: Vec<Row> = rows.iter().map(|line| line.row.clone()).collect();
    by_start(&mut keys);
    let order: Vec<RowKey> = keys.into_iter().map(|row| row.key).collect();
    rows.sort_by_key(|line| order.iter().position(|key| *key == line.row.key));
    Ok(rows)
}

fn automatic(refined: &Refined) -> Vec<SongLink> {
    match &refined.status {
        Status::Song { link, .. } => vec![link.clone()],
        _ => Vec::new(),
    }
}

/// The record after `edit` from a player playing `bar`, whose seconds the edit names, for
/// [`crate::archive::Archive::save_setlist`], which rejects a stale revision.
pub fn apply(
    item: &Item,
    sources: Option<&SetlistSources>,
    setlist: Option<&Setlist>,
    catalog: &dyn Catalog,
    edit: Edit,
    bar: &Bar,
) -> Result<Setlist, EditError> {
    let mut draft = setlist.cloned().unwrap_or_else(|| Setlist::new(item.id()));
    let sources = sources.filter(|s| s.item() == item.id());
    let before = view(item, sources, Some(&draft), catalog, bar)?;
    let listed = |choice: &Choice| before.candidates.iter().any(|c| c.choice == *choice);
    match edit {
        Edit::Choose { choice } => {
            if !listed(&choice) {
                return Err(EditError::Changed);
            }
            draft.choice = Some(choice);
        }
        Edit::Delete { choice } => {
            if !listed(&choice) {
                return Err(EditError::Changed);
            }
            match choice {
                Choice::Snapshot(hash) => {
                    draft.deleted.insert(hash);
                }
                Choice::Authored(id) => draft.authored.retain(|list| list.id() != id),
            }
        }
        Edit::Change { row, change } => match row {
            RowKey::Line { snapshot, line } => {
                let sources = sources.ok_or(EditError::Changed)?;
                if !(before.candidates.iter())
                    .any(|c| c.choice == Choice::Snapshot(snapshot.clone()))
                {
                    return Err(EditError::Changed);
                }
                let text = &sources.snapshots()[&snapshot];
                let rows = collected_rows(item, &draft, &snapshot, text, catalog, bar)?;
                let key = RowKey::Line { snapshot, line };
                let found = (rows.into_iter())
                    .find(|found| found.row.key == key)
                    .ok_or(EditError::Changed)?;
                correct(&mut draft, item, &found.row, &found.refined, change, bar)?;
            }
            RowKey::Authored { id } => change_row(&mut draft, item, id, change, bar)?,
        },
        Edit::Add { from, row } => add(&mut draft, item, sources, catalog, from, row, bar)?,
        Edit::Done => {
            if let Some(Choice::Authored(id)) = before.shown {
                draft
                    .authored
                    .retain(|list| list.id() != id || !list.rows.is_empty());
            }
        }
        Edit::Singing { on } => draft.singing = Some(on),
    }
    Ok(draft)
}

fn valid_seconds(seconds: f64) -> Result<f64, EditError> {
    if seconds.is_finite() && seconds >= 0.0 {
        Ok(seconds)
    } else {
        Err(EditError::Invalid)
    }
}

/// Keeps only what differs from the collected line, and drops a correction left empty.
fn correct(
    draft: &mut Setlist,
    item: &Item,
    row: &Row,
    refined: &Refined,
    change: Change,
    bar: &Bar,
) -> Result<(), EditError> {
    let RowKey::Line { snapshot, line } = &row.key else {
        return Err(EditError::Invalid);
    };
    let line = *line as usize;
    let at = (draft.corrections.iter()).position(|c| c.snapshot == *snapshot && c.line == line);
    let mut correction = at.map_or_else(
        || Correction {
            snapshot: snapshot.clone(),
            line,
            start: None,
            non_song: None,
            removed: false,
            links: None,
        },
        |at| draft.corrections[at].clone(),
    );
    let written = refined.entry.start.map(|seconds| SetlistTime {
        clock: Timebase::RemoteVod,
        seconds: f64::from(seconds),
    });
    match change.start {
        Some(Start::Original) => correction.start = None,
        Some(Start::At { seconds }) => {
            let seconds = valid_seconds(seconds)?;
            let same = written
                .and_then(|time| bar.place(item, time, false))
                .is_some_and(|placed| (placed - seconds).abs() < 0.001);
            correction.start = (!same).then(|| bar.written(seconds));
        }
        None => {}
    }
    if let Some(non_song) = change.non_song {
        correction.non_song = (non_song != (refined.status == Status::NonSong)).then_some(non_song);
    }
    if let Some(links) = change.links {
        correction.links = (links != automatic(refined)).then_some(links);
    }
    if let Some(removed) = change.removed {
        correction.removed = removed;
    }
    let empty = correction.start.is_none()
        && correction.non_song.is_none()
        && !correction.removed
        && correction.links.is_none();
    match (at, empty) {
        (Some(at), true) => {
            draft.corrections.remove(at);
        }
        (Some(at), false) => draft.corrections[at] = correction,
        (None, false) => draft.corrections.push(correction),
        (None, true) => {}
    }
    Ok(())
}

/// Removing an authored row deletes it.
fn change_row(
    draft: &mut Setlist,
    item: &Item,
    id: AuthoredRowId,
    change: Change,
    bar: &Bar,
) -> Result<(), EditError> {
    let list = (draft.authored.iter_mut())
        .find(|list| list.rows.iter().any(|row| row.id() == id))
        .ok_or(EditError::Changed)?;
    if change.removed == Some(true) {
        list.rows.retain(|row| row.id() != id);
        return Ok(());
    }
    let row = (list.rows.iter_mut())
        .find(|row| row.id() == id)
        .expect("the list holds the row");
    if let Some(Start::At { seconds }) = change.start {
        let seconds = valid_seconds(seconds)?;
        let start = bar.written(seconds);
        row.start = Some(start);
        // A copied end the new start passes no longer bounds the row.
        if row
            .end
            .is_some_and(|end| bar.before(item, start, end) == Some(false))
        {
            row.end = None;
        }
    }
    if let Some(non_song) = change.non_song {
        row.non_song = non_song;
    }
    if let Some(links) = change.links {
        row.links = links;
    }
    Ok(())
}

fn add(
    draft: &mut Setlist,
    item: &Item,
    sources: Option<&SetlistSources>,
    catalog: &dyn Catalog,
    from: Option<Choice>,
    new: NewRow,
    bar: &Bar,
) -> Result<(), EditError> {
    let title = new.title.trim().to_owned();
    if title.is_empty() {
        return Err(EditError::Invalid);
    }
    let mut row = AuthoredRow::new(title);
    row.artist = (new.artist.as_deref().map(str::trim))
        .filter(|artist| !artist.is_empty() && !new.non_song)
        .map(str::to_owned);
    row.non_song = new.non_song;
    row.links = if new.non_song { Vec::new() } else { new.links };
    row.start = (new.start.map(valid_seconds).transpose()?).map(|seconds| bar.written(seconds));
    let rows = match from {
        Some(Choice::Authored(id)) => {
            let list = (draft.authored.iter_mut())
                .find(|list| list.id() == id)
                .ok_or(EditError::Changed)?;
            list.rows.push(row);
            return Ok(());
        }
        Some(Choice::Snapshot(hash)) => {
            let sources = sources.ok_or(EditError::Changed)?;
            if !collected(draft, sources).iter().any(|c| c.hash == hash) {
                return Err(EditError::Changed);
            }
            let snapshot = &sources.snapshots()[&hash];
            let mut rows: Vec<AuthoredRow> =
                collected_rows(item, draft, &hash, snapshot, catalog, bar)?
                    .into_iter()
                    .filter(|line| !line.row.removed)
                    .map(|line| copy(item, &line, bar))
                    .collect();
            rows.push(row);
            rows
        }
        None => vec![row],
    };
    let list = AuthoredList::new(rows);
    draft.choice = Some(Choice::Authored(list.id()));
    draft.authored.push(list);
    Ok(())
}

/// A collected row as the person sees it. A time the player's clock places moves to it, and any
/// other, as one the player plays past the clock's end, keeps its own clock. A written end maps
/// through the span it closes.
fn copy(item: &Item, line: &Line, bar: &Bar) -> AuthoredRow {
    let song = &line.row.songs[0];
    let mut copied = AuthoredRow::new(song.title.clone());
    copied.artist = song.artist.clone();
    copied.non_song = line.row.non_song;
    copied.links = line.row.links.clone();
    let settle = |time: SetlistTime, end: bool| match bar.on_clock(item, time, end) {
        Some(seconds) => SetlistTime {
            clock: bar.on.timebase(),
            seconds,
        },
        None => time,
    };
    copied.start = line.start.map(|time| settle(time, false));
    // A corrected start may pass the written end, which then no longer bounds the row.
    copied.end = (line.refined.entry.end)
        .map(|seconds| {
            let end = SetlistTime {
                clock: Timebase::RemoteVod,
                seconds: f64::from(seconds),
            };
            settle(end, true)
        })
        .filter(|&end| {
            (copied.start).is_some_and(|start| bar.before(item, start, end) == Some(true))
        });
    copied
}

#[cfg(test)]
#[path = "setlist_tests.rs"]
mod tests;
