//! What sidecars, embedded tags, and file names say about an item, and which source wins.

use super::{
    same,
    sidecar::{self, Sidecar},
};
use crate::archive::AttachmentKind;
use crate::channels::url::is_channel_id;
use jiff::Timestamp;
use jiff::civil::Date;
use serde_json::Value;
use std::{fs, path::Path};

use super::tool::Probe;
use crate::archive::{Item, Provider, Published};

/// What one source says about an item. Every field is optional.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fields {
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
                (Some(a), Some(b)) if b.precision() > a.precision() => Some(b),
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
    pub(crate) fn apply(&self, item: &mut Item) {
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
pub(crate) struct Sources {
    pub info: Fields,
    pub description: Fields,
    pub tags: Fields,
    pub file_name: Fields,
}

impl Sources {
    /// Prefer exact time, then day, then approximation. At equal precision the first value wins:
    ///
    /// 1. `.info.json`
    /// 2. `.description`
    /// 3. the item that already holds the YouTube ID, when the media joins it
    /// 4. tags in the media file, and its duration
    /// 5. the file name and the folders that contain it
    pub(crate) fn merge(&self, existing: Option<&Item>) -> Fields {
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
pub(crate) fn info_json(bytes: &[u8]) -> Fields {
    let Ok(Value::Object(info)) = serde_json::from_slice::<Value>(bytes) else {
        return Fields::default();
    };
    let text = |key: &str| text(info.get(key).and_then(Value::as_str));
    let number = |key: &str| info.get(key).and_then(Value::as_f64);
    let youtube = text("extractor_key").as_deref() == Some("Youtube")
        || text("extractor").as_deref() == Some("youtube");
    Fields {
        title: text("title"),
        description: description(info.get("description").and_then(Value::as_str)),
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

/// A broadcast's actual start, which yt-dlp gives as `release_timestamp` once a stream went live.
pub(crate) fn info_started(bytes: &[u8]) -> Option<Timestamp> {
    let Ok(Value::Object(info)) = serde_json::from_slice::<Value>(bytes) else {
        return None;
    };
    let aired = matches!(
        info.get("live_status").and_then(Value::as_str),
        Some("is_live" | "was_live" | "post_live")
    );
    let start = info.get("release_timestamp").and_then(Value::as_f64);
    start.filter(|_| aired).and_then(second)
}

/// Reads yt-dlp's `.description`.
pub(super) fn description_file(contents: &str) -> Fields {
    Fields {
        description: description(Some(contents)),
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
        description: description(probe.tag("description").or_else(|| probe.tag("synopsis"))),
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
    second(seconds).map(|at| Published::Exact { at })
}

fn second(seconds: f64) -> Option<Timestamp> {
    #[expect(clippy::cast_possible_truncation, reason = "checked to be finite")]
    let seconds = seconds.is_finite().then_some(seconds.trunc() as i64)?;
    Timestamp::from_second(seconds).ok()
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
pub(crate) fn is_video_id(id: &str) -> bool {
    id.len() == 11 && is_id_text(id)
}

/// `UC` and 22 characters, such as `UCuAXFkgsw1L7xaCfnd5JJOw`.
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

fn description(value: Option<&str>) -> Option<String> {
    let value = same::lines(value?).collect::<Vec<_>>().join("\n");
    (!value.is_empty()).then_some(value)
}

fn youtube_url(url: &str) -> Option<(bool, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let (host, route) = rest.split_once('/')?;
    let short = match host.to_ascii_lowercase().as_str() {
        "youtu.be" => true,
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => false,
        _ => return None,
    };
    let route = route.split('#').next()?;
    let (path, query) = route.split_once('?').unwrap_or((route, ""));
    Some((short, path, query))
}

fn video_in_url(url: &str) -> Option<String> {
    let (short, path, query) = youtube_url(url)?;
    let id = if short {
        path
    } else if path == "watch" {
        query.split('&').find_map(|pair| pair.strip_prefix("v="))?
    } else {
        ["shorts/", "live/", "embed/"]
            .iter()
            .find_map(|prefix| path.strip_prefix(prefix))?
    };
    is_video_id(id).then(|| id.to_owned())
}

fn channel_in_url(url: &str) -> Option<String> {
    let (short, path, _) = youtube_url(url)?;
    let id = path.strip_prefix("channel/")?;
    (!short && is_channel_id(id)).then(|| id.to_owned())
}

/// Reads every metadata source of one media file. A missing or damaged sidecar says nothing.
pub(super) fn read_sources(
    media: &Path,
    sidecars: &[Sidecar],
    probe: Option<&Probe>,
    folders: &[String],
) -> Sources {
    let read = |kind: AttachmentKind| {
        sidecars
            .iter()
            .find(|sidecar| sidecar.kind == kind)
            .and_then(|sidecar| fs::read(&sidecar.path).ok())
    };
    let stem = sidecar::media_stem(&base_name(media)).to_owned();
    Sources {
        info: read(AttachmentKind::Info)
            .map(|bytes| info_json(&bytes))
            .unwrap_or_default(),
        description: read(AttachmentKind::Description)
            .map(|bytes| description_file(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default(),
        tags: probe.map(tags).unwrap_or_default(),
        file_name: file_name(&stem, folders),
    }
}

pub(super) fn base_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    #[test]
    fn info_prefers_timestamp_then_release_timestamp_then_upload_day() {
        let published = |bytes: &[u8]| info_json(bytes).published;
        let exact = |seconds| {
            Some(Published::Exact {
                at: jiff::Timestamp::from_second(seconds).unwrap(),
            })
        };
        assert_eq!(
            published(br#"{"timestamp":10,"release_timestamp":20,"upload_date":"20210101"}"#),
            exact(10)
        );
        assert_eq!(
            published(br#"{"release_timestamp":20,"upload_date":"20210101"}"#),
            exact(20)
        );
        assert_eq!(
            published(br#"{"upload_date":"20210101"}"#),
            Some(Published::Day {
                on: date(2021, 1, 1)
            })
        );
    }

    #[test]
    fn info_gives_a_start_only_for_a_stream_that_went_live() {
        let started = |live_status: &str| {
            info_started(
                format!(
                    r#"{{"live_status":"{live_status}","timestamp":10,"release_timestamp":20}}"#
                )
                .as_bytes(),
            )
        };
        let at = Some(jiff::Timestamp::from_second(20).unwrap());
        assert_eq!(started("was_live"), at);
        assert_eq!(started("post_live"), at);
        assert_eq!(started("is_live"), at);
        // An upload has no start, and an upcoming stream only its schedule.
        assert_eq!(started("not_live"), None);
        assert_eq!(started("is_upcoming"), None);
        assert_eq!(info_started(br#"{"live_status":"was_live"}"#), None);
        assert_eq!(info_started(b"not json"), None);
    }

    #[test]
    fn import_keeps_the_most_precise_publication_time() {
        let mut existing = Item::new("RSS", None);
        existing.published = Some(Published::Exact {
            at: jiff::Timestamp::from_second(1_700_000_000).unwrap(),
        });
        let mut sources = Sources {
            info: info_json(br#"{"upload_date":"20231114"}"#),
            ..Sources::default()
        };
        assert_eq!(sources.merge(Some(&existing)).published, existing.published);
        existing.published = Some(Published::Approximate {
            ago: 3,
            unit: crate::archive::TimeUnit::Week,
            observed: jiff::Timestamp::UNIX_EPOCH,
        });
        assert_eq!(
            sources.merge(Some(&existing)).published,
            sources.info.published
        );
        sources.info = info_json(br#"{"timestamp":10}"#);
        assert_eq!(
            sources.merge(Some(&existing)).published,
            sources.info.published
        );
        existing.published = Some(Published::Day {
            on: date(2023, 11, 14),
        });
        assert_eq!(
            sources.merge(Some(&existing)).published,
            sources.info.published
        );
    }

    #[test]
    fn youtube_urls_require_exact_hosts_routes_and_ids() {
        let id = "abcdefghijk";
        for route in [
            "youtu.be/",
            "www.youtube.com/watch?t=1&v=",
            "m.youtube.com/shorts/",
            "music.youtube.com/live/",
            "youtube.com/embed/",
        ] {
            let url = format!("https://{route}{id}");
            assert_eq!(video_in_url(&url).as_deref(), Some(id));
            assert_eq!(video_in_url(&format!("{url}x")), None);
        }
        for route in [
            "notyoutube.com/watch?v=",
            "youtu.be.example/",
            "youtube.com/foo/watch?v=",
            "example.org/youtu.be/",
        ] {
            assert_eq!(video_in_url(&format!("https://{route}{id}")), None);
        }
        let channel = "UCaaaaaaaaaaaaaaaaaaaaaa";
        let url = format!("https://youtube.com/channel/{channel}");
        assert_eq!(channel_in_url(&url).as_deref(), Some(channel));
        assert_eq!(channel_in_url(&format!("{url}x")), None);
        assert_eq!(channel_in_url(&url.replace("youtube", "notyoutube")), None);
        assert_eq!(
            description_file("  first\nsecond").description.as_deref(),
            Some("  first\nsecond")
        );
    }
}
