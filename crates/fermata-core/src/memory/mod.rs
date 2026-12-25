//! What a channel said across its broadcasts: talk split into searchable chunks, the moments and
//! words worth catching up on, and the vectors that search it by meaning. Everything here derives
//! from Archive records and lives in the Workspace alone, so it can be deleted and built again.

pub mod chunk;
pub mod l0;
pub mod search;
pub mod vectors;

use std::fmt;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::Offset;
use serde::{Deserialize, Serialize};

use crate::archive::ItemId;

/// Where an item's lines came from, the preferred source first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum MemorySourceKind {
    Transcript,
    PublisherCaption,
    AutoCaption,
}

impl MemorySourceKind {
    /// As serde writes it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Transcript => "transcript",
            Self::PublisherCaption => "publisher_caption",
            Self::AutoCaption => "auto_caption",
        }
    }
}

/// A transcript or caption row on the item's clock.
#[derive(Clone, Debug, PartialEq)]
pub struct RawLine {
    pub start_s: f64,
    pub end_s: f64,
    pub text: String,
    /// Its saved Korean translation.
    pub text_ko: Option<String>,
}

/// Where a song was sung, on the item's clock.
#[derive(Clone, Debug, PartialEq)]
pub struct SongSpan {
    pub song_key: String,
    pub start_s: f64,
    pub end_s: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MemoryLine {
    pub start_s: f64,
    pub end_s: f64,
    /// The line overlaps a song. Such a line is in no chunk and near no song.
    pub is_lyric: bool,
    /// The first chunk that holds the line.
    pub chunk_idx: Option<u32>,
    /// The song that ended last, up to 90 seconds before the line.
    pub after_song: Option<String>,
    /// The song that starts next, up to 60 seconds after the line starts.
    pub before_song: Option<String>,
    pub text: String,
    pub text_ko: Option<String>,
}

/// Consecutive talk lines that are searched as one.
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryChunk {
    pub start_s: f64,
    pub end_s: f64,
    /// Indexes of its first and last line. The last lines of a chunk can open the next one.
    pub first_line: u32,
    pub last_line: u32,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum MomentKind {
    Announcement,
    ReactionPeak,
    FanStamp,
    SummaryTopic,
    SongTalk,
    Qa,
}

impl MomentKind {
    /// As serde writes it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Announcement => "announcement",
            Self::ReactionPeak => "reaction_peak",
            Self::FanStamp => "fan_stamp",
            Self::SummaryTopic => "summary_topic",
            Self::SongTalk => "song_talk",
            Self::Qa => "qa",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MemoryMoment {
    pub kind: MomentKind,
    pub t_s: f64,
    /// The announcement's keyword, a peak's number of chat messages, or the text of a stamp or
    /// topic.
    pub label: String,
    pub quote: String,
    pub quote_ko: Option<String>,
    /// The song that the quoted line follows.
    pub song_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TermCount {
    pub term: String,
    pub count: u32,
    pub first_s: f64,
}

/// Chat messages counted at one time. A single message counts 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatCount {
    pub t_s: f64,
    pub messages: u32,
}

/// What [`l0::digest`] reads of one broadcast.
#[derive(Clone, Copy, Debug)]
pub struct StreamDigestInput<'a> {
    pub lines: &'a [MemoryLine],
    pub songs: &'a [SongSpan],
    /// Empty without a chat replay.
    pub chat: &'a [ChatCount],
    /// Moments known already, such as fan stamps and the topics of a saved summary.
    pub known: &'a [MemoryMoment],
}

/// Which source records and rules an item's memory came from. A Workspace rebuild drops an item
/// whose transcripts changed. The other inputs are for the caller to compare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryStamp {
    /// The stamp of the item's transcripts in the catalog.
    pub transcript: String,
    /// Names the songs, chat, summary and translations that were read.
    pub inputs: String,
}

impl MemoryStamp {
    /// Names how [`chunk`] and [`l0`] derive rows. A change to either needs a new one.
    const RULES: &str = "1";

    /// What every stamp of an item with these transcripts starts with.
    pub(crate) fn prefix(transcript: &str) -> String {
        format!("{}|{transcript}|", Self::RULES)
    }
}

impl fmt::Display for MemoryStamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", Self::prefix(&self.transcript), self.inputs)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SearchFilter {
    pub period: PeriodFilter,
    pub anchor: Option<SongAnchor>,
}

/// The person's day, which periods count from, and the time zone that days are read in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Today {
    pub date: Date,
    pub offset: Offset,
}

impl Today {
    pub fn new(now: Timestamp, offset: Offset) -> Self {
        Self {
            date: offset.to_datetime(now).date(),
            offset,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum PeriodFilter {
    #[default]
    All,
    /// Today and the days before it, this many in all.
    LastDays(u32),
    Month {
        year: i32,
        month: u8,
    },
}

impl PeriodFilter {
    /// Whether a broadcast of `day` counts. One without a date counts only without a period.
    pub fn holds(self, day: Option<Date>, today: Today) -> bool {
        match (self, day) {
            (Self::All, _) => true,
            (_, None) => false,
            (Self::LastDays(days), Some(day)) => {
                let ago = (today.date - day).get_days();
                (0..i64::from(days)).contains(&i64::from(ago))
            }
            (Self::Month { year, month }, Some(day)) => {
                i32::from(day.year()) == year && i32::from(day.month()) == i32::from(month)
            }
        }
    }
}

/// Narrows a search to what was said around a song.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SongAnchor {
    pub song_key: String,
    pub relation: SongRelation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum SongRelation {
    /// Anywhere in a broadcast with the song. Talk next to the song ranks higher.
    SameStream,
    AfterSong,
    BeforeSong,
}

/// A chunk that a search found, with its line that matches best.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub item: ItemId,
    pub chunk_idx: u32,
    pub start_s: f64,
    pub end_s: f64,
    pub text: String,
    pub score: f32,
    pub line_idx: u32,
    pub line: MemoryLine,
}

/// How strongly one broadcast matches a search along its length.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DistributionStream {
    pub item: ItemId,
    /// The best score of any of its chunks.
    pub peak: f32,
    /// Every five minutes from its start to its last talk.
    pub cells: Vec<DistributionCell>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DistributionCell {
    pub start_s: f64,
    /// From 0 to 1, where 1 is the best chunk of the whole search.
    pub intensity: f32,
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use jiff::tz;

    use super::*;

    #[test]
    fn a_period_counts_whole_local_days() {
        // 00:30 on March 2 in Seoul, and still March 1 in UTC.
        let now = "2026-03-01T15:30:00Z".parse().unwrap();
        let now = Today::new(now, tz::offset(9));
        let week = PeriodFilter::LastDays(7);
        assert!(week.holds(Some(date(2026, 3, 2)), now));
        assert!(week.holds(Some(date(2026, 2, 24)), now));
        assert!(!week.holds(Some(date(2026, 2, 23)), now));
        assert!(!week.holds(Some(date(2026, 3, 3)), now));
        let february = PeriodFilter::Month {
            year: 2026,
            month: 2,
        };
        assert!(february.holds(Some(date(2026, 2, 28)), now));
        assert!(!february.holds(Some(date(2025, 2, 28)), now));
        assert!(!february.holds(None, now));
        assert!(PeriodFilter::All.holds(None, now));
    }
}
