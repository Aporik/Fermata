//! The pictures a chat shows: a channel's own emoji, its members' badges, and paid stickers.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader};
use std::path::Path;

use memchr::memmem;
use serde::Serialize;
use serde_json::Value;

use super::{ChatKind, ChatMessage, ChatRun, adds_messages, parse_line, scan};

/// The only hosts that chat pictures are fetched from.
pub const HOSTS: [&str; 4] = [
    "https://yt3.ggpht.com/",
    "https://yt4.ggpht.com/",
    "https://yt3.googleusercontent.com/",
    "https://lh3.googleusercontent.com/",
];
/// Wide enough to look sharp at the size the chat shows on a display at 200%.
const WIDTH: u64 = 96;

/// One picture. The page knows it by `id` and never sees its address.
#[derive(Clone, PartialEq, Eq, Hash, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChatPicture {
    /// The part of the address that names the picture, without the host and the size, which
    /// differ between chats.
    pub id: String,
    #[serde(skip)]
    pub url: String,
}

/// Leaves out what names the picture, so no log holds it.
impl std::fmt::Debug for ChatPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChatPicture")
    }
}

impl ChatPicture {
    /// The smallest of an image's `thumbnails` that is at least [`WIDTH`] wide, or the largest.
    pub(super) fn read(image: &Value) -> Option<Self> {
        let sizes: Vec<(u64, &str)> = (image.get("thumbnails")?.as_array()?.iter())
            .filter_map(|size| {
                let width = size.get("width").and_then(Value::as_u64).unwrap_or(0);
                Some((width, size.get("url")?.as_str()?))
            })
            .collect();
        let (_, url) = (sizes.iter().filter(|(width, _)| *width >= WIDTH))
            .min_by_key(|(width, _)| width)
            .or_else(|| sizes.iter().max_by_key(|(width, _)| width))?;
        // A sticker's address leaves the scheme out.
        let url = match url.strip_prefix("//") {
            Some(rest) => format!("https://{rest}"),
            None => (*url).to_owned(),
        };
        let path = HOSTS.iter().find_map(|host| url.strip_prefix(host))?;
        let id = path.split(['=', '?', '#']).next().unwrap_or(path);
        (!id.is_empty()).then(|| Self {
            id: id.to_owned(),
            url: url.clone(),
        })
    }
}

impl ChatMessage {
    /// The pictures that this message shows.
    pub fn pictures(&self) -> impl Iterator<Item = &ChatPicture> {
        let sticker = match &self.kind {
            ChatKind::Paid { sticker, .. } => sticker.as_ref(),
            _ => None,
        };
        let emoji = self.runs.iter().filter_map(|run| match run {
            ChatRun::Emoji { picture, .. } => picture.as_ref(),
            ChatRun::Text { .. } => None,
        });
        self.member_badge.iter().chain(sticker).chain(emoji)
    }
}

/// Every picture of the chat file at `path` once, in the order they first show. Stops early with
/// what it found once `stopped`.
pub fn pictures(path: &Path, stopped: &dyn Fn() -> bool) -> io::Result<Vec<ChatPicture>> {
    let marks =
        ["\"customThumbnail\"", "\"isCustomEmoji\"", "\"sticker\""].map(memmem::Finder::new);
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let mut messages = Vec::new();
    scan(
        BufReader::with_capacity(1 << 20, File::open(path)?),
        |_, line| {
            if stopped()
                || !marks.iter().any(|mark| mark.find(line).is_some())
                || !adds_messages(line)
            {
                return;
            }
            messages.clear();
            parse_line(line, 0, 0, &mut messages);
            for picture in messages.iter().flat_map(ChatMessage::pictures) {
                if !seen.contains(&picture.id) {
                    seen.insert(picture.id.clone());
                    found.push(picture.clone());
                }
            }
        },
    )?;
    Ok(found)
}
