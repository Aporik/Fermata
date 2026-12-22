//! Song pages and singing statistics. Counts derive on read from the Workspace's song lines and
//! saved audio results: each visible song line counts once per distinct song, and singing time
//! comes only from analyzed sound. Nothing here is saved.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::Offset;
use serde::Serialize;

use super::catalog::Catalog;
use super::setlist::{RowKey, Song, link_key};
use crate::archive::music::SongLink;
use crate::archive::order;
use crate::archive::{ChannelEntry, ChannelId, ItemEntry, ItemId, Published};
use crate::index::{self, AudioInput, AudioResults, ItemFacts, SongLine, Workspace};
use crate::library::{LibraryItem, MediaState, library_item};

/// Days in each period a trend compares.
const PERIOD: i32 = 30;
/// Songs a trend list holds.
const TRENDING: usize = 10;
/// Remote analysis describes the listed video only within this many seconds of its length.
const EMBED_DRIFT: f64 = 5.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelName {
    pub id: ChannelId,
    pub name: String,
}

/// Performances by the day of their broadcast.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Trend {
    /// One per day of the last 30, oldest first, today last.
    pub days: Vec<u32>,
    /// Performances in the last 30 days, and in the 30 days before.
    pub recent: u32,
    pub previous: u32,
}

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SongPage {
    pub key: String,
    pub title: String,
    pub artist: Option<String>,
    /// Seconds of the original recording, where the catalog knows it.
    pub length: Option<f64>,
    pub count: u32,
    /// Most performances first.
    pub channels: Vec<ChannelCount>,
    /// The broadcast of the earliest performance. Undated broadcasts count only when none is dated.
    pub first: ItemId,
    pub trend: Trend,
    /// Newest broadcast first, undated ones last. The queue plays them in this order.
    pub streams: Vec<SongStream>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelCount {
    pub channel: ChannelName,
    pub count: u32,
}

#[derive(Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SongStream {
    pub item: LibraryItem,
    /// By start.
    pub performances: Vec<Performance>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Performance {
    /// The line or authored row, which song mode plays by.
    pub key: RowKey,
    /// On the item's clock, where placed.
    pub start: Option<f64>,
    /// On the online video's own seconds, where placed.
    pub remote: Option<f64>,
    /// Every song of the line, as a medley shares its range.
    pub songs: Vec<Song>,
    /// Where it can play, if anywhere.
    pub play: Option<Play>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Play {
    /// From the saved media, on the item's clock.
    Local,
    /// In the online video, on its own seconds.
    Online,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SongRank {
    pub key: String,
    /// As the newest performance shows it.
    pub title: String,
    pub artist: Option<String>,
    pub count: u32,
    /// Channels that sang it.
    pub channels: u32,
    /// The channel, when only one sang it.
    pub only: Option<ChannelName>,
    pub recent: u32,
    pub previous: u32,
    /// The newest dated broadcast that holds it.
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub last: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ArtistRank {
    /// As the newest performance writes it.
    pub name: String,
    pub count: u32,
    /// Distinct songs.
    pub songs: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelSinging {
    pub channel: ChannelName,
    pub items: u32,
    /// Items with at least one song line.
    pub sung: u32,
    pub performances: u32,
    /// Distinct songs.
    pub songs: u32,
    /// Seconds of singing that analysis heard.
    pub singing: f64,
    /// Seconds analysis covered.
    pub analyzed: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Insights {
    /// Most performances first.
    pub songs: Vec<SongRank>,
    /// Most gained over the previous 30 days first, of songs sung in the last 30.
    pub trending: Vec<SongRank>,
    pub artists: Vec<ArtistRank>,
    /// Channels with songs or analyzed sound, most performances first.
    pub channels: Vec<ChannelSinging>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChannelStats {
    pub singing: ChannelSinging,
    pub songs: Vec<SongRank>,
    pub trending: Vec<SongRank>,
    pub artists: Vec<ArtistRank>,
}

/// What the counts read, once per request. Hidden items count nowhere.
struct Read {
    items: BTreeMap<ItemId, ItemEntry>,
    channels: BTreeMap<ChannelId, ChannelEntry>,
    facts: ItemFacts,
    lines: BTreeMap<ItemId, Vec<SongLine>>,
}

/// One item's song lines and where it sorts.
struct Stream<'a> {
    entry: &'a ItemEntry,
    channel: &'a ChannelEntry,
    published: Option<Published>,
    at: Option<Timestamp>,
    lines: &'a [SongLine],
}

impl Read {
    fn load(workspace: &Workspace) -> index::Result<Self> {
        let hidden = workspace.hidden()?;
        let mut items = workspace.items()?;
        items.retain(|item, _| !hidden.contains(item));
        Ok(Self {
            items,
            channels: workspace.channels()?,
            facts: workspace.item_facts()?,
            lines: workspace.song_lines()?,
        })
    }

    /// Items with song lines, of `only` if given, newest broadcast first, undated ones last.
    fn streams(&self, only: Option<ChannelId>) -> Vec<Stream<'_>> {
        let mut streams: Vec<Stream<'_>> = (self.lines.iter())
            .filter_map(|(id, lines)| {
                let entry = self.items.get(id)?;
                if only.is_some_and(|channel| channel != entry.owner) || lines.is_empty() {
                    return None;
                }
                let published = self.facts.dates.of(&entry.record);
                Some(Stream {
                    entry,
                    channel: self.channels.get(&entry.owner)?,
                    at: published.as_ref().and_then(order::earliest),
                    published,
                    lines,
                })
            })
            .collect();
        streams.sort_by_key(|stream| (Reverse(stream.at), stream.entry.record.id()));
        streams
    }

    fn item(&self, stream: &Stream<'_>) -> LibraryItem {
        library_item(stream.entry, &stream.channel.record, &self.facts)
    }
}

fn channel_name(channel: &ChannelEntry) -> ChannelName {
    ChannelName {
        id: channel.record.id(),
        name: channel.record.name.clone(),
    }
}

/// The local day of a broadcast. A calendar day stays itself.
fn day(published: Option<&Published>, offset: Offset) -> Option<Date> {
    match published? {
        Published::Day { on } => Some(*on),
        date => Some(offset.to_datetime(order::earliest(date)?).date()),
    }
}

impl Trend {
    fn new() -> Self {
        Self {
            days: vec![0; PERIOD as usize],
            recent: 0,
            previous: 0,
        }
    }

    fn add(&mut self, on: Option<Date>, today: Date, count: u32) {
        match ago(on, today) {
            Some(ago) if ago < PERIOD => {
                self.days[(PERIOD - 1 - ago) as usize] += count;
                self.recent += count;
            }
            Some(ago) if ago < 2 * PERIOD => self.previous += count,
            _ => {}
        }
    }
}

/// Whole days from `on` to `today`, unless `on` is unknown or later.
fn ago(on: Option<Date>, today: Date) -> Option<i32> {
    let days = on?.until(today).ok()?.get_days();
    (days >= 0).then_some(days)
}

/// Where a line can play: from saved media where its start places on the item's clock, else
/// online where it places on the video's own seconds.
pub(crate) fn play(entry: &ItemEntry, line: &SongLine) -> Option<Play> {
    play_at(entry, line.start, line.remote)
}

/// Where a time plays: from saved media where it places on the item's clock, else in the online
/// video where it places on its own seconds.
pub(crate) fn play_at(entry: &ItemEntry, start: Option<f64>, remote: Option<f64>) -> Option<Play> {
    if MediaState::of(entry) == MediaState::Saved && start.is_some() {
        Some(Play::Local)
    } else if entry.record.youtube_source().is_some() && remote.is_some() {
        Some(Play::Online)
    } else {
        None
    }
}

/// The original recording's length: a Work's studio recording, else a linked recording.
fn length(catalog: &dyn Catalog, key: &str, links: &[&SongLink]) -> rusqlite::Result<Option<f64>> {
    let seconds = |ms: Option<u32>| ms.filter(|&ms| ms > 0).map(|ms| f64::from(ms) / 1000.0);
    if let Some(work) = key.strip_prefix("work:").and_then(|id| id.parse().ok())
        && let Some(found) = seconds(catalog.work_length(work)?)
    {
        return Ok(Some(found));
    }
    for id in links.iter().filter_map(|link| link.recording) {
        if let Some(found) = seconds(catalog.recording_length(id)?) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// Every performance of the song `key`, or `None` when the Archive holds none.
pub fn song_page(
    workspace: &Workspace,
    catalog: &dyn Catalog,
    key: &str,
    now: Timestamp,
    offset: Offset,
) -> index::Result<Option<SongPage>> {
    let read = Read::load(workspace)?;
    let today = offset.to_datetime(now).date();
    let mut shown: Option<&Song> = None;
    let mut links = Vec::new();
    let mut channels: Vec<ChannelCount> = Vec::new();
    let mut trend = Trend::new();
    let mut streams = Vec::new();
    let mut first = None;
    for stream in read.streams(None) {
        let mut performances = Vec::new();
        for line in stream.lines {
            let Some(song) = line.distinct().find(|song| song.key == key) else {
                continue;
            };
            shown.get_or_insert(song);
            links.extend(line.links.iter().filter(|link| link_key(link) == key));
            performances.push(Performance {
                key: line.key.clone(),
                start: line.start,
                remote: line.remote,
                songs: line.songs.clone(),
                play: play(stream.entry, line),
            });
        }
        if performances.is_empty() {
            continue;
        }
        let count = u32::try_from(performances.len()).unwrap_or(u32::MAX);
        let channel = channel_name(stream.channel);
        match channels.iter_mut().find(|c| c.channel == channel) {
            Some(found) => found.count += count,
            None => channels.push(ChannelCount { channel, count }),
        }
        trend.add(day(stream.published.as_ref(), offset), today, count);
        if stream.at.is_some() || first.is_none() {
            first = Some(stream.entry.record.id());
        }
        streams.push(SongStream {
            item: read.item(&stream),
            performances,
        });
    }
    let (Some(song), Some(first)) = (shown, first) else {
        return Ok(None);
    };
    channels.sort_by(|a, b| {
        (Reverse(a.count), &a.channel.name).cmp(&(Reverse(b.count), &b.channel.name))
    });
    Ok(Some(SongPage {
        key: key.to_owned(),
        title: song.title.clone(),
        artist: song.artist.clone(),
        length: length(catalog, key, &links)?,
        count: channels.iter().map(|c| c.count).sum(),
        channels,
        first,
        trend,
        streams,
    }))
}

/// Counts of one song while tallying.
struct SongTally {
    rank: SongRank,
    channels: Vec<ChannelName>,
}

struct ArtistTally {
    rank: ArtistRank,
    songs: HashSet<String>,
}

/// Songs and artists of the streams, newest first, which name songs and artists as they show.
#[derive(Default)]
struct Tally {
    songs: HashMap<String, SongTally>,
    artists: HashMap<String, ArtistTally>,
    /// Per channel: items with lines, performances and distinct songs.
    channels: HashMap<ChannelId, (u32, u32, HashSet<String>)>,
}

impl Tally {
    fn new(streams: &[Stream<'_>], today: Date, offset: Offset) -> Self {
        let mut tally = Self::default();
        for stream in streams {
            let on = day(stream.published.as_ref(), offset);
            let channel = channel_name(stream.channel);
            let counts = tally.channels.entry(channel.id).or_default();
            counts.0 += 1;
            for line in stream.lines {
                for song in line.distinct() {
                    counts.1 += 1;
                    counts.2.insert(song.key.clone());
                    let found =
                        (tally.songs.entry(song.key.clone())).or_insert_with(|| SongTally {
                            rank: SongRank {
                                key: song.key.clone(),
                                title: song.title.clone(),
                                artist: song.artist.clone(),
                                count: 0,
                                channels: 0,
                                only: None,
                                recent: 0,
                                previous: 0,
                                last: stream.at,
                            },
                            channels: Vec::new(),
                        });
                    found.rank.count += 1;
                    match ago(on, today) {
                        Some(ago) if ago < PERIOD => found.rank.recent += 1,
                        Some(ago) if ago < 2 * PERIOD => found.rank.previous += 1,
                        _ => {}
                    }
                    if !found.channels.contains(&channel) {
                        found.channels.push(channel.clone());
                    }
                    let Some(artist) = song.artist.as_deref() else {
                        continue;
                    };
                    let key = super::key(artist);
                    if key.is_empty() {
                        continue;
                    }
                    let found = tally.artists.entry(key).or_insert_with(|| ArtistTally {
                        rank: ArtistRank {
                            name: artist.to_owned(),
                            count: 0,
                            songs: 0,
                        },
                        songs: HashSet::new(),
                    });
                    found.rank.count += 1;
                    found.songs.insert(song.key.clone());
                }
            }
        }
        tally
    }

    fn songs(&self) -> Vec<SongRank> {
        let mut songs: Vec<SongRank> = (self.songs.values())
            .map(|found| SongRank {
                channels: u32::try_from(found.channels.len()).unwrap_or(u32::MAX),
                only: match found.channels.as_slice() {
                    [only] => Some(only.clone()),
                    _ => None,
                },
                ..found.rank.clone()
            })
            .collect();
        songs.sort_by(|a, b| {
            (Reverse(a.count), Reverse(a.last), &a.title, &a.key).cmp(&(
                Reverse(b.count),
                Reverse(b.last),
                &b.title,
                &b.key,
            ))
        });
        songs
    }

    fn artists(&self) -> Vec<ArtistRank> {
        let mut artists: Vec<ArtistRank> = (self.artists.values())
            .map(|found| ArtistRank {
                songs: u32::try_from(found.songs.len()).unwrap_or(u32::MAX),
                ..found.rank.clone()
            })
            .collect();
        artists.sort_by(|a, b| {
            (Reverse(a.count), Reverse(a.songs), &a.name).cmp(&(
                Reverse(b.count),
                Reverse(b.songs),
                &b.name,
            ))
        });
        artists
    }

    fn singing(&self, channel: &ChannelEntry, read: &Read, audio: &AudioResults) -> ChannelSinging {
        let id = channel.record.id();
        let (sung, performances, songs) = self.channels.get(&id).map_or((0, 0, 0), |c| {
            (c.0, c.1, u32::try_from(c.2.len()).unwrap_or(u32::MAX))
        });
        let mut singing = ChannelSinging {
            channel: channel_name(channel),
            items: 0,
            sung,
            performances,
            songs,
            singing: 0.0,
            analyzed: 0.0,
        };
        for entry in read.items.values().filter(|entry| entry.owner == id) {
            singing.items += 1;
            if let Some((heard, covered)) = coverage(entry, audio) {
                singing.singing += heard;
                singing.analyzed += covered;
            }
        }
        singing
    }
}

/// Songs sung in the last 30 days, most gained first.
fn trending(songs: &[SongRank]) -> Vec<SongRank> {
    let mut found: Vec<&SongRank> = songs.iter().filter(|song| song.recent > 0).collect();
    found.sort_by_key(|song| {
        (
            Reverse(i64::from(song.recent) - i64::from(song.previous)),
            Reverse(song.recent),
        )
    });
    found.into_iter().take(TRENDING).cloned().collect()
}

/// Seconds of singing and of analyzed sound in the item's most trusted saved result: the
/// representative's, another version's, then the online video's.
fn coverage(entry: &ItemEntry, audio: &AudioResults) -> Option<(f64, f64)> {
    let record = &entry.record;
    let mut versions: Vec<_> = record.versions().iter().collect();
    versions.sort_by_key(|v| record.representative().is_none_or(|r| r.id != v.id));
    let analysis = (versions.iter())
        .find_map(|version| audio.get(&AudioInput::Local(version.id)))
        .or_else(|| {
            let input = AudioInput::Remote {
                video: record.youtube_source()?.id.clone(),
                duration: record.duration,
            };
            let found = audio.get(&input)?;
            let listed = record.duration.map(f64::from);
            listed
                .is_none_or(|listed| (listed - found.duration).abs() <= EMBED_DRIFT)
                .then_some(found)
        })?;
    let heard = (analysis.spans.iter())
        .map(|span| (span.end.min(analysis.duration) - span.start.max(0.0)).max(0.0))
        .sum();
    Some((heard, analysis.duration))
}

/// Songs, artists and singing across the Archive.
pub fn insights(workspace: &Workspace, now: Timestamp, offset: Offset) -> index::Result<Insights> {
    let read = Read::load(workspace)?;
    let audio = workspace.audio_results()?;
    let tally = Tally::new(&read.streams(None), offset.to_datetime(now).date(), offset);
    let songs = tally.songs();
    let mut channels: Vec<ChannelSinging> = (read.channels.values())
        .map(|channel| tally.singing(channel, &read, &audio))
        .filter(|channel| channel.performances > 0 || channel.analyzed > 0.0)
        .collect();
    channels.sort_by(|a, b| {
        (Reverse(a.performances), &a.channel.name).cmp(&(Reverse(b.performances), &b.channel.name))
    });
    Ok(Insights {
        trending: trending(&songs),
        artists: tally.artists(),
        songs,
        channels,
    })
}

/// One channel's repertoire, artists and singing, or `None` when the Workspace lacks it.
pub fn channel_stats(
    workspace: &Workspace,
    channel: ChannelId,
    now: Timestamp,
    offset: Offset,
) -> index::Result<Option<ChannelStats>> {
    let read = Read::load(workspace)?;
    let Some(entry) = read.channels.get(&channel) else {
        return Ok(None);
    };
    let audio = workspace.audio_results()?;
    let streams = read.streams(Some(channel));
    let tally = Tally::new(&streams, offset.to_datetime(now).date(), offset);
    let songs = tally.songs();
    Ok(Some(ChannelStats {
        singing: tally.singing(entry, &read, &audio),
        trending: trending(&songs),
        artists: tally.artists(),
        songs,
    }))
}

#[cfg(test)]
#[path = "stats_tests.rs"]
mod tests;
