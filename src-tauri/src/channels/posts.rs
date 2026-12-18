//! The channel's Posts tab: saved posts with their earlier revisions, and their image files.

use std::fs;

use fermata_core::archive::post::{Audience, Link, PollKind, PostAttachment, Run};
use fermata_core::archive::{ChannelId, Post, PostEntry, PostId, Published, TimeUnit};
use fermata_core::channels::detect_image_mime;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::media::{Library, Opened, lock};

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PostDto {
    id: PostId,
    /// YouTube's post ID.
    source: String,
    members: bool,
    /// Images that the post names but its folder lacks.
    missing: Vec<String>,
    /// The current revision first, then each earlier one, newest first.
    revisions: Vec<ContentDto>,
}

/// One revision of a post as it was read at `observed`.
#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ContentDto {
    body: Vec<RunDto>,
    attachments: Vec<AttachmentDto>,
    published: Option<Published>,
    observed: String,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RunDto {
    text: String,
    bold: bool,
    italic: bool,
    link: Option<LinkDto>,
}

/// Where a link of a post leads. Opening it builds the YouTube address.
#[derive(Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LinkDto {
    Video { video: String },
    Channel { channel: String },
    Hashtag { hashtag: String },
    Playlist { playlist: String },
    Post { post: String },
    Site { url: String },
}

#[derive(Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AttachmentDto {
    /// `file` is `null` until the image is saved.
    Image { file: Option<String> },
    Poll {
        images: bool,
        choices: Vec<ChoiceDto>,
        /// As served, such as `1.2K votes`.
        total: Option<String>,
    },
    /// `video` is `null` for a video that was already gone.
    Video {
        video: Option<String>,
        title: Option<String>,
    },
    Repost {
        /// YouTube's ID of the original.
        post: String,
        name: Option<String>,
        body: Vec<RunDto>,
        attachments: Vec<AttachmentDto>,
        published: Option<Published>,
    },
    /// An attachment Fermata keeps without reading, by YouTube's renderer name.
    Unknown { renderer: String },
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceDto {
    text: String,
    /// The image of an image poll, `null` until saved.
    image: Option<String>,
    /// As served to a signed-in account, such as `22%`.
    percentage: Option<String>,
}

fn link(link: &Link) -> LinkDto {
    match link {
        Link::Video { video } => LinkDto::Video {
            video: video.clone(),
        },
        Link::Channel { channel } => LinkDto::Channel {
            channel: channel.clone(),
        },
        Link::Hashtag { hashtag } => LinkDto::Hashtag {
            hashtag: hashtag.clone(),
        },
        Link::Playlist { playlist } => LinkDto::Playlist {
            playlist: playlist.clone(),
        },
        Link::Site { url } => LinkDto::Site { url: url.clone() },
    }
}

fn body(runs: &[Run]) -> Vec<RunDto> {
    runs.iter()
        .map(|run| RunDto {
            text: run.text.clone(),
            bold: run.bold,
            italic: run.italic,
            link: run.link.as_ref().map(link),
        })
        .collect()
}

fn attachments(attachments: &[PostAttachment]) -> Vec<AttachmentDto> {
    attachments
        .iter()
        .map(|attachment| match attachment {
            PostAttachment::Image(image) => AttachmentDto::Image {
                file: image.file.clone(),
            },
            PostAttachment::Poll {
                kind,
                choices,
                total,
            } => AttachmentDto::Poll {
                images: *kind == PollKind::Image,
                choices: choices
                    .iter()
                    .map(|choice| ChoiceDto {
                        text: choice.text.clone(),
                        image: choice.image.as_ref().and_then(|image| image.file.clone()),
                        percentage: choice.percentage.clone(),
                    })
                    .collect(),
                total: total.clone(),
            },
            PostAttachment::Video { video, title } => AttachmentDto::Video {
                video: video.clone(),
                title: title.clone(),
            },
            PostAttachment::Repost(original) => AttachmentDto::Repost {
                post: original.post.clone(),
                name: original.name.clone(),
                body: body(&original.body),
                attachments: self::attachments(&original.attachments),
                published: original.published.clone(),
            },
            PostAttachment::Unknown { kind, .. } => AttachmentDto::Unknown {
                renderer: kind.clone(),
            },
        })
        .collect()
}

fn content(post: &Post) -> ContentDto {
    ContentDto {
        body: body(&post.body),
        attachments: attachments(&post.attachments),
        published: post.published.clone(),
        observed: post.observed.to_string(),
    }
}

fn post(entry: &PostEntry) -> PostDto {
    let record = &entry.record;
    PostDto {
        id: record.id(),
        source: record.source().id.clone(),
        members: record.audience == Audience::Members,
        missing: entry.missing.clone(),
        revisions: std::iter::once(record)
            .chain(entry.history.iter().rev())
            .map(content)
            .collect(),
    }
}

/// When the post appeared, as well as its date says, else when Fermata first saw it. A relative
/// date counts down to its unit, so posts that one read found in the same unit tie even when
/// later pages of the read came a minute later.
fn appeared(post: &Post) -> Timestamp {
    let estimate = match &post.published {
        Some(Published::Exact { at }) => Some(*at),
        Some(Published::Day { on }) => jiff::tz::TimeZone::UTC
            .to_timestamp(on.to_datetime(jiff::civil::Time::midnight()))
            .ok(),
        Some(Published::Approximate {
            ago,
            unit,
            observed,
        }) => {
            let seconds = match unit {
                TimeUnit::Second => 1,
                TimeUnit::Minute => 60,
                TimeUnit::Hour => 3_600,
                TimeUnit::Day => 86_400,
                TimeUnit::Week => 604_800,
                TimeUnit::Month => 2_629_746,
                TimeUnit::Year => 31_556_952,
                TimeUnit::Unknown => 0,
            };
            observed
                .checked_sub(SignedDuration::from_secs(i64::from(*ago) * seconds))
                .ok()
                .and_then(|estimate| {
                    let second = estimate.as_second();
                    Timestamp::from_second(second - second.rem_euclid(seconds.max(1))).ok()
                })
        }
        None => None,
    };
    estimate.unwrap_or(post.discovered)
}

/// The channel's saved posts, newest first. Posts at the same estimated time follow the order
/// Fermata first saw them, so a later page of one read comes after an earlier one. Posts on one
/// page share that time, and their order among themselves is arbitrary.
fn channel_posts_of(library: &Library, channel: ChannelId) -> Vec<PostDto> {
    let archive = lock(&library.archive);
    let mut entries: Vec<&PostEntry> = archive
        .catalog()
        .posts
        .values()
        .filter(|entry| entry.owner == channel)
        .collect();
    entries.sort_by(|a, b| {
        appeared(&b.record)
            .cmp(&appeared(&a.record))
            .then(a.record.discovered.cmp(&b.record.discovered))
    });
    entries.into_iter().map(post).collect()
}

/// The channel's saved posts, newest first, each with its earlier revisions.
#[tauri::command]
#[specta::specta]
pub async fn channel_posts(
    channel: ChannelId,
    opened: State<'_, Opened>,
) -> Result<Vec<PostDto>, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || Ok(channel_posts_of(&library, channel)))
        .await
        .map_err(|error| error.to_string())?
}

fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// The address a link opens, or `None` for one that is not a YouTube ID or a web address.
fn address(link: &LinkDto) -> Option<String> {
    let youtube = "https://www.youtube.com";
    Some(match link {
        LinkDto::Video { video } if is_id(video) => format!("{youtube}/watch?v={video}"),
        LinkDto::Channel { channel } if is_id(channel) => format!("{youtube}/channel/{channel}"),
        LinkDto::Playlist { playlist } if is_id(playlist) => {
            format!("{youtube}/playlist?list={playlist}")
        }
        LinkDto::Post { post } if is_id(post) => format!("{youtube}/post/{post}"),
        LinkDto::Hashtag { hashtag } if !hashtag.is_empty() => {
            let mut encoded = String::new();
            for byte in hashtag.bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                    encoded.push(char::from(byte));
                } else {
                    encoded.push_str(&format!("%{byte:02X}"));
                }
            }
            format!("{youtube}/hashtag/{encoded}")
        }
        LinkDto::Site { url }
            if (url.starts_with("https://") || url.starts_with("http://"))
                && !url.chars().any(char::is_whitespace) =>
        {
            url.clone()
        }
        _ => return None,
    })
}

/// Opens a link of a post in the browser.
#[tauri::command]
#[specta::specta]
pub fn open_link(link: LinkDto) -> Result<(), String> {
    let address = address(&link).ok_or("not a link Fermata opens")?;
    tauri_plugin_opener::open_url(address, None::<&str>).map_err(|error| error.to_string())
}

fn is_image_name(name: &str) -> bool {
    name.split_once('.').is_some_and(|(stem, extension)| {
        stem.len() == 16
            && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && ["jpg", "png", "gif", "webp", "bin"].contains(&extension)
    })
}

/// An image file of a post, for `/<post-id>/<file>` under the thumbnail scheme's `post` path.
pub(super) fn image(library: &Library, path: &str) -> Option<(Vec<u8>, &'static str)> {
    let (id, name) = path.split_once('/')?;
    let id = id.parse::<PostId>().ok()?;
    if !is_image_name(name) {
        return None;
    }
    let file = {
        let archive = lock(&library.archive);
        archive
            .root()
            .join(&archive.catalog().posts.get(&id)?.folder)
            .join(name)
    };
    let bytes = fs::read(file).ok()?;
    let mime = detect_image_mime(&bytes)?;
    Some((bytes, mime))
}

#[cfg(test)]
mod tests {
    use fermata_core::archive::post::Image;
    use fermata_core::archive::{SourceId, image_name};

    use super::*;
    use crate::channels::tests::{open, registered};

    fn approximate(ago: u32, unit: TimeUnit, observed: Timestamp) -> Option<Published> {
        Some(Published::Approximate {
            ago,
            unit,
            observed,
        })
    }

    #[test]
    fn posts_list_newest_first_with_revisions_and_images() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let channel = registered(&library).id;
        let read: Timestamp = "2026-12-01T00:00:00Z".parse().unwrap();
        let png = b"\x89PNG\r\n\x1a\nexample".as_slice();
        let mut older = Post::new(SourceId::youtube("older"), Audience::Public, read);
        older.published = approximate(2, TimeUnit::Week, read);
        let mut newer = Post::new(SourceId::youtube("newer"), Audience::Members, read);
        newer.published = approximate(1, TimeUnit::Day, read);
        newer.body.push(Run {
            text: "first".into(),
            bold: true,
            italic: false,
            link: None,
        });
        newer.attachments.push(PostAttachment::Image(Image {
            url: "https://example.invalid/a=s0".into(),
            file: Some(image_name(png)),
        }));
        let (newer_id, older_id) = (newer.id(), older.id());
        {
            let mut archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            let mut edited = newer.clone();
            edited.body[0].text = "second".into();
            edited.observed = read + SignedDuration::from_hours(6);
            for (post, payloads) in [(&older, &[][..]), (&newer, &[png][..]), (&edited, &[][..])] {
                let _saved = archive
                    .save_post(channel, post, payloads, &mut workspace)
                    .unwrap();
            }
        }

        let posts = channel_posts_of(&library, channel);
        assert_eq!(
            posts.iter().map(|post| post.id).collect::<Vec<_>>(),
            [newer_id, older_id]
        );
        let first = &posts[0];
        assert!(first.members);
        assert_eq!(first.revisions.len(), 2);
        assert_eq!(first.revisions[0].body[0].text, "second");
        assert_eq!(first.revisions[1].body[0].text, "first");
        assert!(first.revisions[1].body[0].bold);

        let path = format!("{newer_id}/{}", image_name(png));
        assert_eq!(image(&library, &path), Some((png.to_vec(), "image/png")));
        for invalid in [
            format!("{newer_id}/../post.json"),
            format!("{newer_id}/post.json"),
            format!("{older_id}/{}", image_name(png)),
            format!("not-an-id/{}", image_name(png)),
        ] {
            assert!(image(&library, &invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn a_later_page_in_the_same_relative_unit_comes_after() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let channel = registered(&library).id;
        let first: Timestamp = "2026-12-01T00:00:00Z".parse().unwrap();
        let second = first + SignedDuration::from_secs(45);
        let mut ids = Vec::new();
        {
            let mut archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            for (source, read) in [("later-page", second), ("first-page", first)] {
                let mut post = Post::new(SourceId::youtube(source), Audience::Public, read);
                post.published = approximate(1, TimeUnit::Month, read);
                ids.push(post.id());
                let _saved = archive
                    .save_post(channel, &post, &[], &mut workspace)
                    .unwrap();
            }
        }
        ids.reverse();

        let posts = channel_posts_of(&library, channel);
        assert_eq!(posts.iter().map(|post| post.id).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn links_open_only_youtube_ids_and_web_addresses() {
        let open = |link| address(&link);
        assert_eq!(
            open(LinkDto::Video {
                video: "abc_-12".into()
            })
            .as_deref(),
            Some("https://www.youtube.com/watch?v=abc_-12")
        );
        assert_eq!(
            open(LinkDto::Hashtag {
                hashtag: "a b#".into()
            })
            .as_deref(),
            Some("https://www.youtube.com/hashtag/a%20b%23")
        );
        assert!(
            open(LinkDto::Video {
                video: "a&b".into()
            })
            .is_none()
        );
        assert!(
            open(LinkDto::Site {
                url: "file:///c:/x".into()
            })
            .is_none()
        );
        assert!(
            open(LinkDto::Site {
                url: "javascript:alert(1)".into()
            })
            .is_none()
        );
        assert!(
            open(LinkDto::Site {
                url: "https://example.invalid/a".into()
            })
            .is_some()
        );
    }
}
