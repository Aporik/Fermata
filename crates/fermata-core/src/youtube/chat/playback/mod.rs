//! Reads a saved chat file for the player without holding it in memory.
//!
//! [`ChatIndex::open`] scans a `live_chat` attachment once and keeps, for each line that adds a
//! message, its place on the broadcast clock and where it lies in the file, about 16 bytes a
//! line. Lines are ordered by their clock, since a realtime collection appends a reopened view's
//! older messages after newer ones. [`ChatIndex::read`] then parses only the lines asked for.
//! Lines that add nothing, such as tickers and deletions, and lines it cannot read are skipped.
//! [`tail`] reads a chat that is still being collected, and [`picture`] finds the pictures that a
//! chat shows.

pub mod picture;
pub mod tail;

use std::fs::{File, Metadata};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use memchr::memmem;
use serde::Serialize;
use serde_json::Value;

use picture::ChatPicture;

/// A longer line is skipped, so one broken line never fills memory.
const MAX_LINE: usize = 1 << 20;

/// Where each message line of one chat file lies, by its place on the broadcast clock.
pub struct ChatIndex {
    path: PathBuf,
    identity: Identity,
    /// Milliseconds on the broadcast clock, ascending.
    times: Vec<i32>,
    /// Where each line starts in the file, in the order of `times`.
    starts: Vec<u64>,
    /// Bytes of each line without its line break.
    lengths: Vec<u32>,
}

/// A number for one ordering of a chat's lines, which no other in this run has.
pub fn next_index() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What tells a changed file apart, without reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    len: u64,
    modified: Option<SystemTime>,
}

impl Identity {
    fn of(metadata: &Metadata) -> Self {
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }
}

/// One chat message as the player shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    /// The line's place in the index, or its first byte while the chat is still collected.
    /// Messages of one line share it.
    pub line: u32,
    pub id: String,
    /// Milliseconds on the broadcast clock.
    pub at: i32,
    pub author: String,
    pub badge: Option<ChatBadge>,
    /// The channel's own badge of a member, which stands beside another badge too.
    pub member_badge: Option<ChatPicture>,
    /// Empty for a paid sticker, a membership without a message, or a gift received.
    pub runs: Vec<ChatRun>,
    pub kind: ChatKind,
}

/// The one badge shown beside an author, the highest they hold.
/// Ordered from the highest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ChatBadge {
    Owner,
    Moderator,
    Member,
    Verified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ChatRun {
    /// Text, with standard emoji as their characters.
    Text { text: String },
    /// A channel's own emoji, by its shortcut such as `:_wave:`.
    Emoji {
        name: String,
        picture: Option<ChatPicture>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ChatKind {
    Text,
    /// A paid message or sticker, with its amount as YouTube wrote it, such as `¥1,000`.
    Paid {
        amount: String,
        colors: Option<ChatColors>,
        sticker: Option<ChatPicture>,
    },
    /// A new or continuing membership, or memberships gifted, with YouTube's headline.
    Membership {
        headline: String,
    },
    /// A membership received as a gift, with YouTube's sentence.
    GiftReceived {
        headline: String,
    },
}

/// The colors that YouTube gives a paid message or sticker by its amount, as `#rrggbb` or
/// `#rrggbbaa`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChatColors {
    pub background: String,
    pub text: String,
    pub author: String,
    pub amount: String,
}

impl ChatColors {
    /// The colors under the keys of the background, text, author and amount, if all are there.
    fn read(renderer: &Value, keys: [&str; 4]) -> Option<Self> {
        let [background, text, author, amount] = keys.map(|key| color(renderer.get(key)?));
        Some(Self {
            background: background?,
            text: text?,
            author: author?,
            amount: amount?,
        })
    }
}

/// A color that YouTube writes as the number `0xAARRGGBB`.
fn color(value: &Value) -> Option<String> {
    let argb = u32::try_from(value.as_u64()?).ok()?;
    let (alpha, rgb) = (argb >> 24, argb & 0x00ff_ffff);
    Some(if alpha == 0xff {
        format!("#{rgb:06x}")
    } else {
        format!("#{rgb:06x}{alpha:02x}")
    })
}

impl ChatIndex {
    /// Indexes the chat file at `path`.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let identity = Identity::of(&file.metadata()?);
        let mut entries = Vec::new();
        scan(BufReader::with_capacity(1 << 20, file), |start, line| {
            if adds_messages(line)
                && let Some(at) = offset_ms(line)
            {
                #[expect(clippy::cast_possible_truncation, reason = "below MAX_LINE")]
                entries.push((at, start, line.len() as u32));
            }
        })?;
        // Stable, so lines of one moment keep their order in the file.
        entries.sort_by_key(|&(at, ..)| at);
        let mut index = Self {
            path: path.to_owned(),
            identity,
            times: Vec::with_capacity(entries.len()),
            starts: Vec::with_capacity(entries.len()),
            lengths: Vec::with_capacity(entries.len()),
        };
        for (at, start, length) in entries {
            index.times.push(at);
            index.starts.push(start);
            index.lengths.push(length);
        }
        Ok(index)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the file still looks as it did when indexed.
    pub fn is_current(&self) -> bool {
        std::fs::metadata(&self.path).is_ok_and(|metadata| Identity::of(&metadata) == self.identity)
    }

    /// Lines that add messages.
    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// The broadcast time of line `line`, in milliseconds.
    pub fn time(&self, line: usize) -> Option<i32> {
        self.times.get(line).copied()
    }

    /// How many lines fall at or before `ms` on the broadcast clock.
    pub fn position(&self, ms: i32) -> usize {
        self.times.partition_point(|&at| at <= ms)
    }

    /// Lines at or after `range.start` and before `range.end` on the broadcast clock.
    pub fn count(&self, range: Range<i32>) -> usize {
        let before = |ms| self.times.partition_point(|&at| at < ms);
        before(range.end).saturating_sub(before(range.start))
    }

    /// Bytes the index itself holds.
    pub fn heap_bytes(&self) -> usize {
        self.times.capacity() * size_of::<i32>()
            + self.starts.capacity() * size_of::<u64>()
            + self.lengths.capacity() * size_of::<u32>()
    }

    /// The messages of lines `lines`, clamped to the index, reading only those lines.
    pub fn read(&self, lines: Range<usize>) -> io::Result<Vec<ChatMessage>> {
        let lines = lines.start.min(self.len())..lines.end.min(self.len());
        let mut messages = Vec::new();
        if lines.is_empty() {
            return Ok(messages);
        }
        let mut file = File::open(&self.path)?;
        let mut buffer = Vec::new();
        for line in lines {
            buffer.resize(self.lengths[line] as usize, 0);
            file.seek(SeekFrom::Start(self.starts[line]))?;
            file.read_exact(&mut buffer)?;
            #[expect(clippy::cast_possible_truncation, reason = "a chat has fewer lines")]
            parse_line(&buffer, line as u32, self.times[line], &mut messages);
        }
        Ok(messages)
    }
}

/// Calls `found` with each line's start and its bytes without the line break. A line longer than
/// [`MAX_LINE`] is skipped without being held.
fn scan(mut reader: impl BufRead, mut found: impl FnMut(u64, &[u8])) -> io::Result<()> {
    let mut line = Vec::new();
    let mut start = 0;
    let mut at = 0u64;
    let mut too_long = false;
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            if !too_long && !line.is_empty() {
                found(start, trim(&line));
            }
            return Ok(());
        }
        let (taken, ends) = match memchr::memchr(b'\n', buffer) {
            Some(end) => (end, true),
            None => (buffer.len(), false),
        };
        if line.len() + taken > MAX_LINE {
            too_long = true;
            line.clear();
        } else if !too_long {
            line.extend_from_slice(&buffer[..taken]);
        }
        let consumed = taken + usize::from(ends);
        reader.consume(consumed);
        at += consumed as u64;
        if ends {
            if !too_long {
                found(start, trim(&line));
            }
            line.clear();
            too_long = false;
            start = at;
        }
    }
}

fn trim(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// Whether a line holds an `addChatItemAction` key. A key written inside a message is escaped,
/// so it never matches.
fn adds_messages(line: &[u8]) -> bool {
    const KEY: &[u8] = b"\"addChatItemAction\"";
    memmem::find_iter(line, KEY).any(|at| after_colon(&line[at + KEY.len()..]).is_some())
}

/// The line's `videoOffsetTimeMsec`, found without parsing the line unless it is written in an
/// unexpected way. yt-dlp writes `"key": "value"`, Fermata `"key":"value"`.
fn offset_ms(line: &[u8]) -> Option<i32> {
    const KEY: &[u8] = b"\"videoOffsetTimeMsec\"";
    let quick = memmem::rfind(line, KEY).and_then(|at| {
        let rest = after_colon(&line[at + KEY.len()..])?.strip_prefix(b"\"")?;
        let end = memchr::memchr(b'"', rest)?;
        std::str::from_utf8(&rest[..end]).ok()?.parse::<i64>().ok()
    });
    let ms = match quick {
        Some(ms) => ms,
        None => {
            let value: Value = serde_json::from_slice(line).ok()?;
            let offset = value.pointer("/replayChatItemAction/videoOffsetTimeMsec")?;
            match offset {
                Value::String(text) => text.parse().ok()?,
                other => other.as_i64()?,
            }
        }
    };
    #[expect(clippy::cast_possible_truncation, reason = "clamped to i32")]
    Some(ms.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

/// What follows a key's `:` and the spaces around it.
fn after_colon(rest: &[u8]) -> Option<&[u8]> {
    rest.trim_ascii_start()
        .strip_prefix(b":")
        .map(<[u8]>::trim_ascii_start)
}

/// Adds the messages that one line adds, skipping every action it does not know.
fn parse_line(bytes: &[u8], line: u32, at: i32, messages: &mut Vec<ChatMessage>) {
    if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
        messages.extend(replayed(&value, line, at));
    }
}

/// The messages that one replay action adds.
pub(super) fn replayed(value: &Value, line: u32, at: i32) -> Vec<ChatMessage> {
    let actions = value
        .pointer("/replayChatItemAction/actions")
        .and_then(Value::as_array);
    (actions.into_iter().flatten())
        .filter_map(|action| added(action, line, at))
        .collect()
}

/// The message that one action adds.
pub(super) fn added(action: &Value, line: u32, at: i32) -> Option<ChatMessage> {
    message(action.pointer("/addChatItemAction/item")?, line, at)
}

fn message(item: &Value, line: u32, at: i32) -> Option<ChatMessage> {
    let (name, renderer) = item.as_object()?.iter().next()?;
    let (renderer, kind, runs) = match name.as_str() {
        "liveChatTextMessageRenderer" => (renderer, ChatKind::Text, runs(renderer.get("message"))),
        "liveChatPaidMessageRenderer" => {
            let colors = [
                "bodyBackgroundColor",
                "bodyTextColor",
                "authorNameTextColor",
                "bodyTextColor",
            ];
            (
                renderer,
                paid(renderer, colors, None)?,
                runs(renderer.get("message")),
            )
        }
        "liveChatPaidStickerRenderer" => {
            let colors = [
                "backgroundColor",
                "moneyChipTextColor",
                "authorNameTextColor",
                "moneyChipTextColor",
            ];
            let sticker = renderer.get("sticker").and_then(ChatPicture::read);
            (renderer, paid(renderer, colors, sticker)?, Vec::new())
        }
        "liveChatMembershipItemRenderer" => {
            let headline = ["headerPrimaryText", "headerSubtext"]
                .into_iter()
                .find_map(|key| plain(renderer.get(key)?))?;
            (
                renderer,
                ChatKind::Membership { headline },
                runs(renderer.get("message")),
            )
        }
        "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer" => {
            let header = renderer.pointer("/header/liveChatSponsorshipsHeaderRenderer")?;
            let headline = plain(header.get("primaryText")?)?;
            // The author and badges are in the header, the ID on the announcement.
            return Some(ChatMessage {
                line,
                id: renderer.get("id")?.as_str()?.to_owned(),
                at,
                author: plain(header.get("authorName")?).unwrap_or_default(),
                badge: badge(header),
                member_badge: member_badge(header),
                runs: Vec::new(),
                kind: ChatKind::Membership { headline },
            });
        }
        "liveChatSponsorshipsGiftRedemptionAnnouncementRenderer" => (
            renderer,
            ChatKind::GiftReceived {
                headline: plain(renderer.get("message")?)?,
            },
            Vec::new(),
        ),
        _ => return None,
    };
    Some(ChatMessage {
        line,
        id: renderer.get("id")?.as_str()?.to_owned(),
        at,
        author: renderer
            .get("authorName")
            .and_then(plain)
            .unwrap_or_default(),
        badge: badge(renderer),
        member_badge: member_badge(renderer),
        runs,
        kind,
    })
}

/// A paid message or sticker, with the keys of its colors as [`ChatColors::read`] takes them.
fn paid(renderer: &Value, colors: [&str; 4], sticker: Option<ChatPicture>) -> Option<ChatKind> {
    Some(ChatKind::Paid {
        amount: plain(renderer.get("purchaseAmountText")?)?,
        colors: ChatColors::read(renderer, colors),
        sticker,
    })
}

/// The highest badge among `authorBadges`. A member's badge has its own picture, not an icon.
fn badge(renderer: &Value) -> Option<ChatBadge> {
    renderer
        .get("authorBadges")?
        .as_array()?
        .iter()
        .filter_map(|badge| {
            let badge = badge.get("liveChatAuthorBadgeRenderer")?;
            match badge.pointer("/icon/iconType").and_then(Value::as_str) {
                Some("OWNER") => Some(ChatBadge::Owner),
                Some("MODERATOR") => Some(ChatBadge::Moderator),
                Some("VERIFIED") => Some(ChatBadge::Verified),
                Some(_) => None,
                None => badge.get("customThumbnail").map(|_| ChatBadge::Member),
            }
        })
        .min()
}

fn member_badge(renderer: &Value) -> Option<ChatPicture> {
    (renderer.get("authorBadges")?.as_array()?.iter())
        .find_map(|badge| badge.pointer("/liveChatAuthorBadgeRenderer/customThumbnail"))
        .and_then(ChatPicture::read)
}

/// The runs of a YouTube text, with adjacent text joined.
fn runs(text: Option<&Value>) -> Vec<ChatRun> {
    let mut runs: Vec<ChatRun> = Vec::new();
    let Some(text) = text else {
        return runs;
    };
    if let Some(simple) = text.get("simpleText").and_then(Value::as_str) {
        runs.push(ChatRun::Text {
            text: simple.to_owned(),
        });
        return runs;
    }
    for run in text
        .get("runs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let next = if let Some(text) = run.get("text").and_then(Value::as_str) {
            ChatRun::Text {
                text: text.to_owned(),
            }
        } else if let Some(emoji) = run.get("emoji") {
            match emoji_run(emoji) {
                Some(run) => run,
                None => continue,
            }
        } else {
            continue;
        };
        match (runs.last_mut(), next) {
            (Some(ChatRun::Text { text }), ChatRun::Text { text: more }) => text.push_str(&more),
            (_, next) => runs.push(next),
        }
    }
    runs
}

fn emoji_run(emoji: &Value) -> Option<ChatRun> {
    let custom = emoji
        .get("isCustomEmoji")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !custom && let Some(id) = emoji.get("emojiId").and_then(Value::as_str) {
        return Some(ChatRun::Text {
            text: id.to_owned(),
        });
    }
    let name = emoji
        .pointer("/shortcuts/0")
        .or_else(|| emoji.pointer("/image/accessibility/accessibilityData/label"))
        .and_then(Value::as_str)?;
    Some(ChatRun::Emoji {
        name: name.to_owned(),
        picture: emoji.get("image").and_then(ChatPicture::read),
    })
}

/// A YouTube text as one string, with emoji as their characters or shortcuts.
fn plain(text: &Value) -> Option<String> {
    let joined: String = runs(Some(text))
        .into_iter()
        .map(|run| match run {
            ChatRun::Text { text } => text,
            ChatRun::Emoji { name, .. } => name,
        })
        .collect();
    (!joined.is_empty()).then_some(joined)
}

#[cfg(test)]
mod tests;
