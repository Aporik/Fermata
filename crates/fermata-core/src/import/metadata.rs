//! What sidecars, embedded tags, and file names say about an item, and which source wins.

use jiff::Timestamp;
use jiff::civil::Date;
use serde_json::Value;

use super::tool::Probe;
use crate::archive::{Item, Provider, Published};

/// What one source says about an item. Every field is optional.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Fields {
    pub title: Option<String>,
    pub description: Option<String>,
    pub published: Option<Published>,
    /// Whole seconds.
    pub duration: Option<u32>,
    /// The thumbnail URL that the provider listed.
    pub thumbnail: Option<String>,
    /// YouTube video ID.
    pub video: Option<String>,
    /// YouTube channel ID.
    pub channel: Option<String>,
    pub channel_name: Option<String>,
}

impl Fields {
    /// Prefer the first source at equal precision.
    fn or(self, lower: Self) -> Self {
        Self {
            title: self.title.or(lower.title),
            description: self.description.or(lower.description),
            published: match (self.published, lower.published) {
                (Some(Published::Day { .. }), exact @ Some(Published::Exact { .. })) => exact,
                (first, second) => first.or(second),
            },
            duration: self.duration.or(lower.duration),
            thumbnail: self.thumbnail.or(lower.thumbnail),
            video: self.video.or(lower.video),
            channel: self.channel.or(lower.channel),
            channel_name: self.channel_name.or(lower.channel_name),
        }
    }

    fn from_record(item: &Item) -> Self {
        Self {
            title: Some(item.title.clone()).filter(|title| !title.trim().is_empty()),
            description: item.description.clone(),
            published: item.published.clone(),
            duration: item.duration,
            thumbnail: None,
            video: item
                .source()
                .filter(|source| source.provider == Provider::Youtube)
                .map(|source| source.id.clone()),
            channel: None,
            channel_name: None,
        }
    }

    /// Writes the fields that an item record holds, except the title. Keeps every thumbnail URL
    /// the item already lists.
    pub(super) fn apply(&self, item: &mut Item) {
        item.description.clone_from(&self.description);
        item.published.clone_from(&self.published);
        item.duration = self.duration;
        if let Some(url) = &self.thumbnail
            && !item.thumbnails.contains(url)
        {
            item.thumbnails.push(url.clone());
        }
    }
}

/// What each source of one media file says.
#[derive(Clone, Debug, Default)]
pub(super) struct Sources {
    pub info: Fields,
    pub description: Fields,
    pub tags: Fields,
    pub file_name: Fields,
}

impl Sources {
    /// An exact publication time beats a day. Otherwise the first value wins:
    ///
    /// 1. `.info.json`
    /// 2. `.description`
    /// 3. the item that already holds the YouTube ID, when the media joins it
    /// 4. tags in the media file, and its duration
    /// 5. the file name and the folders that contain it
    pub(super) fn merge(&self, existing: Option<&Item>) -> Fields {
        let existing = existing.map(Fields::from_record).unwrap_or_default();
        [
            &self.info,
            &self.description,
            &existing,
            &self.tags,
            &self.file_name,
        ]
        .into_iter()
        .cloned()
        .fold(Fields::default(), Fields::or)
    }
}

/// Reads yt-dlp's `.info.json`. Damaged JSON says nothing.
pub(super) fn info_json(bytes: &[u8]) -> Fields {
    let Ok(Value::Object(info)) = serde_json::from_slice::<Value>(bytes) else {
        return Fields::default();
    };
    let text = |key: &str| text(info.get(key).and_then(Value::as_str));
    let number = |key: &str| info.get(key).and_then(Value::as_f64);
    let youtube = text("extractor_key").as_deref() == Some("Youtube")
        || text("extractor").as_deref() == Some("youtube");
    Fields {
        title: text("title"),
        description: text("description"),
        published: number("timestamp")
            .and_then(exact)
            .or_else(|| number("release_timestamp").and_then(exact))
            .or_else(|| text("upload_date").as_deref().and_then(day)),
        duration: number("duration").and_then(whole_seconds),
        thumbnail: text("thumbnail"),
        video: text("id").filter(|id| youtube && is_video_id(id)),
        channel: text("channel_id").filter(|id| youtube && is_channel_id(id)),
        channel_name: text("channel").or_else(|| text("uploader")),
    }
}

/// Reads yt-dlp's `.description`.
pub(super) fn description_file(contents: &str) -> Fields {
    Fields {
        description: text(Some(contents)),
        ..Fields::default()
    }
}

/// Reads the tags that yt-dlp's `--embed-metadata` and other taggers write, and the duration.
pub(super) fn tags(probe: &Probe) -> Fields {
    // A tag that holds one URL, such as `purl`, names this item. Links inside text may not.
    let urls = || {
        probe
            .tags
            .iter()
            .map(|(_, value)| value.trim())
            .filter(|value| !value.contains(char::is_whitespace))
    };
    Fields {
        title: text(probe.tag("title")),
        description: text(probe.tag("description").or_else(|| probe.tag("synopsis"))),
        published: probe.tag("date").and_then(|date| {
            day(date).or_else(|| date.parse().ok().map(|at| Published::Exact { at }))
        }),
        duration: probe
            .duration
            .and_then(|duration| whole_seconds(duration.as_secs_f64())),
        thumbnail: None,
        video: urls().find_map(video_in_url),
        channel: urls().find_map(channel_in_url),
        channel_name: text(probe.tag("artist")),
    }
}

/// Reads yt-dlp's default name `Title [<video ID>]`, and a channel ID in brackets in the name or
/// in a containing folder, such as `Channel [UC…]/Title [id].mp4`.
pub(super) fn file_name(stem: &str, folders: &[String]) -> Fields {
    let (title, video) = match trailing_bracket(stem) {
        Some((title, id)) if is_video_id(id) => (title, Some(id.to_owned())),
        _ => (stem, None),
    };
    let in_stem = channel_in_name(stem).map(|(id, _)| (id, None));
    let in_folder = || {
        folders
            .iter()
            .find_map(|folder| channel_in_name(folder).map(|(id, name)| (id, text(Some(&name)))))
    };
    let (channel, channel_name) = in_stem.or_else(in_folder).unzip();
    Fields {
        title: text(Some(title)),
        video,
        channel,
        channel_name: channel_name.flatten(),
        ..Fields::default()
    }
}

fn text(value: Option<&str>) -> Option<String> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.trim().to_owned())
}

fn exact(seconds: f64) -> Option<Published> {
    #[expect(clippy::cast_possible_truncation, reason = "checked to be finite")]
    let seconds = seconds.is_finite().then_some(seconds.trunc() as i64)?;
    Timestamp::from_second(seconds)
        .ok()
        .map(|at| Published::Exact { at })
}

/// `20240501` as yt-dlp writes `upload_date`, or `2024-05-01`.
fn day(value: &str) -> Option<Published> {
    let value = value.trim();
    let date = if value.len() == 8 && value.bytes().all(|b| b.is_ascii_digit()) {
        Date::new(
            value[0..4].parse().ok()?,
            value[4..6].parse().ok()?,
            value[6..8].parse().ok()?,
        )
        .ok()?
    } else if value.len() == 10 {
        value.parse().ok()?
    } else {
        return None;
    };
    Some(Published::Day { on: date })
}

fn whole_seconds(seconds: f64) -> Option<u32> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "range checked"
    )]
    (seconds.is_finite() && (0.0..f64::from(u32::MAX)).contains(&seconds))
        .then(|| seconds.round() as u32)
}

/// The 11-character ID of a YouTube video, such as `dQw4w9WgXcQ`.
pub(super) fn is_video_id(id: &str) -> bool {
    id.len() == 11 && is_id_text(id)
}

/// `UC` and 22 characters, such as `UCuAXFkgsw1L7xaCfnd5JJOw`.
fn is_channel_id(id: &str) -> bool {
    id.len() == 24 && id.starts_with("UC") && is_id_text(id)
}

fn is_id_text(id: &str) -> bool {
    id.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// `Title [id]` as `("Title", "id")`.
fn trailing_bracket(stem: &str) -> Option<(&str, &str)> {
    let inner = stem.strip_suffix(']')?;
    let (title, id) = inner.rsplit_once('[')?;
    Some((title.trim_end(), id))
}

/// A bracketed channel ID anywhere in a name, and the name without it.
fn channel_in_name(name: &str) -> Option<(String, String)> {
    name.match_indices('[').find_map(|(start, _)| {
        let id = name.get(start + 1..start + 25)?;
        (is_channel_id(id) && name.get(start + 25..start + 26) == Some("]")).then(|| {
            let rest = format!("{}{}", &name[..start], &name[start + 26..]);
            (id.to_owned(), rest.trim().to_owned())
        })
    })
}

/// `https://www.youtube.com/watch?v=<id>`, `https://youtu.be/<id>`, and the `shorts` and `live`
/// forms.
fn video_in_url(url: &str) -> Option<String> {
    let id = ["watch?v=", "youtu.be/", "/shorts/", "/live/"]
        .into_iter()
        .find_map(|marker| url.split_once(marker).map(|(_, rest)| rest))?;
    let id = id.get(..11)?;
    (is_video_id(id) && url.contains("youtu")).then(|| id.to_owned())
}

/// `https://www.youtube.com/channel/<id>`.
fn channel_in_url(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("youtube.com/channel/")?;
    let id = rest.get(..24)?;
    is_channel_id(id).then(|| id.to_owned())
}
