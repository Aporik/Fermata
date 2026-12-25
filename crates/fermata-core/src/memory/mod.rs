//! What a channel said across its broadcasts: talk split into searchable chunks, the moments and
//! words worth catching up on, and the vectors that search it by meaning. Everything here derives
//! from Archive records, or from captions and comments fetched for items without them, and lives in
//! the Workspace alone, so it can be deleted and built again.

pub mod chunk;
pub mod l0;
pub mod read_aloud;
pub mod search;
pub mod song_talk;
pub mod stamps;
pub mod vectors;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::Offset;
use serde::{Deserialize, Serialize};

use crate::archive::ItemId;
use crate::transcripts::captions::Cue;

/// Where an item's lines came from, the preferred source first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum MemorySourceKind {
    Transcript,
    PublisherCaption,
    AutoCaption,
    /// Captions fetched for the Workspace alone, of an item without any in the Archive.
    RemoteCaption,
}

impl MemorySourceKind {
    /// As serde writes it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Transcript => "transcript",
            Self::PublisherCaption => "publisher_caption",
            Self::AutoCaption => "auto_caption",
            Self::RemoteCaption => "remote_caption",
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
    /// A topic that a chapter or a comment gives a time.
    FanStamp,
    Announcement,
    ReactionPeak,
    /// Something said about a song after singing it.
    SongTalk,
    /// A chat question that was read aloud, with the answer.
    Qa,
    SummaryTopic,
}

impl MomentKind {
    /// As serde writes it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::FanStamp => "fan_stamp",
            Self::Announcement => "announcement",
            Self::ReactionPeak => "reaction_peak",
            Self::SongTalk => "song_talk",
            Self::Qa => "qa",
            Self::SummaryTopic => "summary_topic",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MemoryMoment {
    pub kind: MomentKind,
    pub t_s: f64,
    /// The announcement's keyword, a peak's number of chat messages, the topic, the question, or in
    /// Korean what was said about the song.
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

/// One chat message on the item's clock.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatEntry {
    pub t_s: f64,
    pub text: String,
    pub paid: bool,
}

/// A chat message that was read aloud.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ReadAloudMatch {
    /// Indexes of the first and last line that read it.
    pub line_idx: u32,
    pub end_line_idx: u32,
    pub chat_t_s: f64,
    pub spoken_t_s: f64,
    pub chat_text: String,
    pub chat_text_ko: Option<String>,
    pub paid: bool,
    pub is_question: bool,
}

/// How fetching an item's captions went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum RemoteCacheStatus {
    Ok,
    NoCaptions,
    /// The video is private, gone, or otherwise not to be read.
    Unavailable,
}

impl RemoteCacheStatus {
    /// As serde writes it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::NoCaptions => "no_captions",
            Self::Unavailable => "unavailable",
        }
    }
}

/// A fetched comment, or the video's chapters written as one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteComment {
    pub id: String,
    pub text: String,
    pub author: Option<String>,
    pub pinned: bool,
    pub uploader: bool,
    pub is_chapters: bool,
}

/// What was fetched of an item for its memory alone.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteCaptionCache {
    pub item: ItemId,
    pub video_id: String,
    pub fetched_at: String,
    pub status: RemoteCacheStatus,
    pub source_kind: Option<MemorySourceKind>,
    pub language: Option<String>,
    pub cues: Vec<Cue>,
    pub comments: Vec<RemoteComment>,
    /// Names the captions and comments. [`MemoryStamp::remote`] makes a transcript stamp of it.
    pub stamp: String,
}

/// What [`l0::digest`] reads of one broadcast.
#[derive(Clone, Copy, Debug)]
pub struct StreamDigestInput<'a> {
    pub lines: &'a [MemoryLine],
    pub songs: &'a [SongSpan],
    /// Empty without a chat replay.
    pub chat: &'a [ChatCount],
    /// Moments known already, such as the topics of a saved summary.
    pub known: &'a [MemoryMoment],
}

/// Which source records and rules an item's memory came from. A Workspace rebuild drops an item
/// whose transcripts changed. The other inputs are for the caller to compare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryStamp {
    /// The [`Self::RULES`] that derived the rows.
    pub(crate) rules: u32,
    /// The stamp of the item's transcripts in the catalog, or [`Self::remote`] without any.
    pub transcript: String,
    /// Names the songs, chat and summary that were read.
    pub inputs: String,
    /// Names the saved Korean that was read, if there was any.
    pub korean: Option<String>,
}

impl MemoryStamp {
    /// Names how [`chunk`], [`l0`], [`read_aloud`] and [`stamps`] derive rows. A change to any needs
    /// a new one.
    const RULES: u32 = 2;

    /// The transcript stamp of an item built from the [`RemoteCaptionCache`] with this stamp.
    pub fn remote(cache: &str) -> String {
        format!("remote:{cache}")
    }

    /// Of rows that today's rules derive.
    pub fn new(transcript: String, inputs: String, korean: Option<String>) -> Self {
        Self {
            rules: Self::RULES,
            transcript,
            inputs,
            korean,
        }
    }

    /// Whether today's rules derived the rows from these transcripts.
    pub fn matches_transcript(&self, transcript: &str) -> bool {
        self.rules == Self::RULES && self.transcript == transcript
    }

    /// Whether only the Korean can differ.
    pub fn same_sources(&self, other: &Self) -> bool {
        self.rules == other.rules
            && self.transcript == other.transcript
            && self.inputs == other.inputs
    }

    pub fn same_all(&self, other: &Self) -> bool {
        self.same_sources(other) && self.korean == other.korean
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SearchFilter {
    pub period: PeriodFilter,
    pub anchor: Option<SongAnchor>,
    /// Keeps only moments of this kind and what was said at one.
    pub moment: Option<MomentKind>,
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

impl SongAnchor {
    /// Whether a line of a broadcast with the song counts.
    pub fn holds(&self, line: &MemoryLine) -> bool {
        let song = Some(&self.song_key);
        match self.relation {
            SongRelation::SameStream => true,
            SongRelation::AfterSong => line.after_song.as_ref() == song,
            SongRelation::BeforeSong => line.before_song.as_ref() == song,
        }
    }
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
    /// Every five minutes from its start to its last talk that the filters keep.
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
    fn a_stamp_tells_which_of_its_sources_changed() {
        let stamp = |transcript: &str, inputs: &str, korean: Option<&str>| {
            MemoryStamp::new(transcript.into(), inputs.into(), korean.map(str::to_owned))
        };
        let built = stamp("a", "songs", Some("ko"));
        // Transcript, sources, all.
        let same = |other: &MemoryStamp| {
            (
                built.matches_transcript(&other.transcript),
                built.same_sources(other),
                built.same_all(other),
            )
        };
        assert_eq!(same(&built.clone()), (true, true, true));
        assert_eq!(same(&stamp("a", "songs", None)), (true, true, false));
        assert_eq!(same(&stamp("a", "son", Some("ko"))), (true, false, false));
        assert_eq!(
            same(&stamp("a|songs", "songs", Some("ko"))),
            (false, false, false)
        );
        let older = MemoryStamp {
            rules: MemoryStamp::RULES - 1,
            ..built.clone()
        };
        assert!(!older.matches_transcript("a") && !older.same_sources(&built));
    }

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
