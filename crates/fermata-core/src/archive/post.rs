use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

use super::record::{FolderRecord, PostId, Published, Record, RecordError, SourceId, TimeUnit};

const LEGACY: u32 = 1;
const WITH_FIRST_READ: u32 = 2;

/// Position across all pages of the read that discovered this post.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FirstRead {
    pub started: Timestamp,
    pub id: uuid::Uuid,
    pub position: u64,
}

/// Contents of `post.json`: the latest revision of a community post. An edit keeps the replaced
/// `post.json` verbatim in `history/`, while a change that is no edit replaces it in place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Post {
    format: u32,
    id: PostId,
    source: SourceId,
    pub audience: Audience,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<Run>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<PostAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<Published>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) first_read: Option<FirstRead>,
    /// The first observation of the post.
    pub discovered: Timestamp,
    /// When this revision was read.
    pub observed: Timestamp,
}

impl Post {
    pub fn new(source: SourceId, audience: Audience, observed: Timestamp) -> Self {
        Self {
            format: LEGACY,
            first_read: None,
            id: PostId::generate(),
            source,
            audience,
            body: Vec::new(),
            attachments: Vec::new(),
            published: None,
            discovered: observed,
            observed,
        }
    }

    pub(crate) fn from_read(
        source: SourceId,
        audience: Audience,
        observed: Timestamp,
        read: FirstRead,
    ) -> Self {
        Self {
            format: WITH_FIRST_READ,
            first_read: Some(read),
            ..Self::new(source, audience, observed)
        }
    }

    pub fn id(&self) -> PostId {
        self.id
    }

    pub fn source(&self) -> &SourceId {
        &self.source
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Audience {
    Public,
    Members,
}

/// A run of body text with its styles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
}

/// A link target. A `youtube.com/redirect` link keeps only its destination.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Link {
    /// A video or Short ID.
    Video {
        video: String,
    },
    /// A channel ID (`UC…`).
    Channel {
        channel: String,
    },
    /// A hashtag without its `#`.
    Hashtag {
        hashtag: String,
    },
    /// A playlist ID, without the `VL` of its browse ID.
    Playlist {
        playlist: String,
    },
    Site {
        url: String,
    },
}

impl Link {
    fn target(&self) -> &str {
        match self {
            Self::Video { video } => video,
            Self::Channel { channel } => channel,
            Self::Hashtag { hashtag } => hashtag,
            Self::Playlist { playlist } => playlist,
            Self::Site { url } => url,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum PostAttachment {
    Image(Image),
    /// What a read shows. No count per choice is served, and the shares and the total change
    /// without an edit.
    Poll {
        #[serde(rename = "type")]
        kind: PollKind,
        choices: Vec<Choice>,
        /// The rounded total as served, such as `1.2K votes`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total: Option<String>,
    },
    /// `video` is absent when the video is gone, which a read shows only by its title.
    Video {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// Another channel's post, kept as read here because the original may be deleted.
    Repost(Original),
    /// An attachment Fermata does not read, kept without tracking fields.
    Unknown {
        #[serde(rename = "type")]
        kind: String,
        raw: serde_json::Value,
    },
}

/// The original of a repost. Its images are files of the repost's own folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Original {
    /// The original's YouTube post ID.
    pub post: String,
    /// The original author's channel ID, absent when the read showed none, as for a deleted
    /// channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The original author's name as the read shows it, which outlives a deleted channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<Run>,
    /// Never another repost. A repost inside the original is kept as an unknown attachment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<PostAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<Published>,
}

/// A post image at its original size. `file` is absent until the image is saved. Images with the
/// same bytes, in this post, its repost's original, its poll, or a revision in `history/`, share
/// one file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl Image {
    fn is_valid(&self) -> bool {
        !self.url.is_empty() && self.file.as_deref().is_none_or(is_valid_image_name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PollKind {
    Text,
    Image,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub text: String,
    /// The choice's picture, served in an image poll.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    /// The share as served to a signed-in account, such as `22%`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percentage: Option<String>,
}

/// Hex digits of the SHA-256 that name an image file.
const IMAGE_HASH_LEN: usize = 16;

/// Extensions by the image's leading bytes. `bin` keeps bytes of an unrecognized format.
const IMAGE_EXTENSIONS: [&str; 5] = ["jpg", "png", "gif", "webp", "bin"];

/// Names an image file `<first 16 hex digits of SHA-256>.<extension>`, with the extension read
/// from the bytes, so the same bytes always get the same name.
pub fn image_name(bytes: &[u8]) -> String {
    let extension = if bytes.starts_with(b"\xff\xd8\xff") {
        "jpg"
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "gif"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else {
        "bin"
    };
    let hash = format!("{:x}", Sha256::digest(bytes));
    format!("{}.{extension}", &hash[..IMAGE_HASH_LEN])
}

pub(super) fn is_valid_image_name(name: &str) -> bool {
    let Some((stem, extension)) = name.split_once('.') else {
        return false;
    };
    stem.len() == IMAGE_HASH_LEN
        && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && IMAGE_EXTENSIONS.contains(&extension)
}

fn images(attachments: &[PostAttachment]) -> Vec<&Image> {
    let mut found = Vec::new();
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => found.push(image),
            PostAttachment::Poll { choices, .. } => {
                found.extend(choices.iter().filter_map(|c| c.image.as_ref()))
            }
            PostAttachment::Repost(original) => found.extend(images(&original.attachments)),
            _ => {}
        }
    }
    found
}

impl Post {
    pub(super) fn files(&self) -> BTreeSet<&str> {
        images(&self.attachments)
            .into_iter()
            .filter_map(|i| i.file.as_deref())
            .collect()
    }

    /// Carry forward saved observations and report whether this is an edit.
    pub(crate) fn merge(&mut self, old: &Self) -> bool {
        self.discovered = old.discovered;
        self.format = old.format;
        self.first_read = old.first_read;
        let saved = images(&old.attachments)
            .into_iter()
            .filter_map(|i| Some((base(&i.url), i.file.as_deref()?)))
            .collect();
        retain_images(&mut self.attachments, &saved);
        retain_date(&mut self.published, &old.published);
        retain_details(&mut self.attachments, &old.attachments);
        old.body != self.body || !same_attachments(&old.attachments, &self.attachments)
    }
}

fn retain_date(new: &mut Option<Published>, old: &Option<Published>) {
    if let Some(date) = old
        && new.as_ref().is_none_or(|d| {
            !matches!(d, Published::Exact { .. }) && d.precision() <= date.precision()
        })
    {
        new.clone_from(old);
    }
}

fn retain_details(new: &mut [PostAttachment], old: &[PostAttachment]) {
    use PostAttachment::*;
    for (new, old) in new.iter_mut().zip(old) {
        match (new, old) {
            (
                Video { video, title },
                Video {
                    video: id,
                    title: last,
                },
            ) if video.is_none() || video == id => {
                if video.is_none() && id.is_some() {
                    video.clone_from(id);
                    if last.is_some() {
                        title.clone_from(last);
                    }
                } else if title.is_none() {
                    title.clone_from(last);
                }
            }
            (Repost(new), Repost(old)) if new.post == old.post => {
                if new.author.is_none() {
                    new.author.clone_from(&old.author);
                }
                if new.name.is_none() {
                    new.name.clone_from(&old.name);
                }
                retain_date(&mut new.published, &old.published);
                retain_details(&mut new.attachments, &old.attachments);
            }
            (
                Poll {
                    kind,
                    choices,
                    total,
                },
                Poll {
                    kind: previous,
                    choices: last,
                    total: count,
                },
            ) if kind == previous && same_choices(choices, last) => {
                if total.is_none() {
                    total.clone_from(count);
                }
                for (choice, old) in choices.iter_mut().zip(last) {
                    if choice.percentage.is_none() {
                        choice.percentage.clone_from(&old.percentage);
                    }
                }
            }
            _ => {}
        }
    }
}

fn base(url: &str) -> &str {
    let start = url.rfind('/').map_or(0, |n| n + 1);
    url[start..].find('=').map_or(url, |n| &url[..start + n])
}

fn retain_images(attachments: &mut [PostAttachment], saved: &BTreeMap<&str, &str>) {
    let retain = |image: &mut Image| {
        if image.file.is_none()
            && let Some(file) = saved.get(base(&image.url))
        {
            image.file = Some((*file).to_owned());
        }
    };
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => retain(image),
            PostAttachment::Poll { choices, .. } => choices
                .iter_mut()
                .filter_map(|c| c.image.as_mut())
                .for_each(retain),
            PostAttachment::Repost(original) => retain_images(&mut original.attachments, saved),
            _ => {}
        }
    }
}

fn same_image(a: &Image, b: &Image) -> bool {
    match (&a.file, &b.file) {
        (Some(x), Some(y)) => x == y,
        _ => base(&a.url) == base(&b.url),
    }
}

fn same_choices(a: &[Choice], b: &[Choice]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.text == b.text
                && match (&a.image, &b.image) {
                    (Some(x), Some(y)) => same_image(x, y),
                    (None, None) => true,
                    _ => false,
                }
        })
}

fn same_attachments(old: &[PostAttachment], new: &[PostAttachment]) -> bool {
    use PostAttachment::*;
    old.len() == new.len()
        && old.iter().zip(new).all(|(a, b)| match (a, b) {
            (Image(a), Image(b)) => same_image(a, b),
            (
                Poll {
                    kind: x,
                    choices: a,
                    ..
                },
                Poll {
                    kind: y,
                    choices: b,
                    ..
                },
            ) => x == y && same_choices(a, b),
            (Repost(a), Repost(b)) => {
                a.post == b.post
                    && a.body == b.body
                    && same_attachments(&a.attachments, &b.attachments)
            }
            (Video { video: a, .. }, Video { video: b, .. }) => {
                a.is_none() || b.is_none() || a == b
            }
            _ => a == b,
        })
}

impl FolderRecord for Post {
    const FILE: &str = "post.json";
}

impl Record for Post {
    const FORMAT: u64 = WITH_FIRST_READ as u64;
    type Id = PostId;

    fn id(&self) -> PostId {
        self.id
    }

    fn validate(&self) -> Result<(), RecordError> {
        validate_content(self.published.as_ref(), &self.body, &self.attachments)?;
        for attachment in &self.attachments {
            if let PostAttachment::Repost(original) = attachment {
                let nested = (original.attachments.iter())
                    .any(|attachment| matches!(attachment, PostAttachment::Repost(_)));
                if original.post.is_empty()
                    || original.author.as_deref().is_some_and(str::is_empty)
                    || nested
                {
                    return Err(RecordError::Post);
                }
                validate_content(
                    original.published.as_ref(),
                    &original.body,
                    &original.attachments,
                )?;
            }
        }
        let expected = if self.first_read.is_some() {
            WITH_FIRST_READ
        } else {
            LEGACY
        };
        if self.format != expected || self.source.id.is_empty() || self.observed < self.discovered {
            return Err(RecordError::Post);
        }
        Ok(())
    }
}

/// Checks what a post and the original of a repost share.
fn validate_content(
    published: Option<&Published>,
    body: &[Run],
    attachments: &[PostAttachment],
) -> Result<(), RecordError> {
    if matches!(
        published,
        Some(Published::Approximate {
            unit: TimeUnit::Unknown,
            ago: 1..,
            ..
        })
    ) {
        return Err(RecordError::UnknownCount);
    }
    let links =
        (body.iter().filter_map(|run| run.link.as_ref())).all(|link| !link.target().is_empty());
    let present = |text: &Option<String>| text.as_deref().is_none_or(|text| !text.is_empty());
    let attachments = attachments.iter().all(|attachment| match attachment {
        PostAttachment::Image(image) => image.is_valid(),
        PostAttachment::Poll { choices, total, .. } => {
            !choices.is_empty()
                && present(total)
                && choices.iter().all(|choice| {
                    choice.image.as_ref().is_none_or(Image::is_valid) && present(&choice.percentage)
                })
        }
        PostAttachment::Video { video, title } => {
            (video.is_some() || title.is_some()) && present(video)
        }
        PostAttachment::Repost(_) => true,
        PostAttachment::Unknown { kind, .. } => !kind.is_empty(),
    });
    let valid = links && attachments;
    if valid {
        Ok(())
    } else {
        Err(RecordError::Post)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::record::{parse, serialize};

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn image(url: &str, file: Option<&str>) -> PostAttachment {
        PostAttachment::Image(Image {
            url: url.into(),
            file: file.map(Into::into),
        })
    }

    fn sample() -> Post {
        let mut post = Post::new(
            SourceId::youtube("post-1"),
            Audience::Members,
            at("2026-01-02T03:04:05Z"),
        );
        post.body = vec![
            Run {
                text: "hello ".into(),
                bold: true,
                italic: false,
                link: None,
            },
            Run {
                text: "watch".into(),
                bold: false,
                italic: true,
                link: Some(Link::Video {
                    video: "video-1".into(),
                }),
            },
            Run {
                text: "#tag".into(),
                bold: false,
                italic: false,
                link: Some(Link::Hashtag {
                    hashtag: "tag".into(),
                }),
            },
            Run {
                text: "list".into(),
                bold: false,
                italic: false,
                link: Some(Link::Playlist {
                    playlist: "list-1".into(),
                }),
            },
        ];
        post.attachments = vec![
            image("https://example.com/a=s0", Some("0123456789abcdef.jpg")),
            image("https://example.com/b=s0", None),
            PostAttachment::Poll {
                kind: PollKind::Image,
                choices: vec![
                    Choice {
                        text: "yes".into(),
                        image: Some(Image {
                            url: "https://example.com/d=s0".into(),
                            file: Some("0123456789abcdef.jpg".into()),
                        }),
                        percentage: Some("60%".into()),
                    },
                    Choice {
                        text: "no".into(),
                        image: None,
                        percentage: None,
                    },
                ],
                total: Some("1.2K votes".into()),
            },
            PostAttachment::Unknown {
                kind: "futureThing".into(),
                raw: serde_json::json!({"a": 1}),
            },
            PostAttachment::Repost(Original {
                post: "post-0".into(),
                author: Some("channel-0".into()),
                name: Some("Original".into()),
                body: vec![Run {
                    text: "first".into(),
                    bold: false,
                    italic: false,
                    link: None,
                }],
                attachments: vec![
                    image("https://example.com/c=s0", Some("fedcba9876543210.jpg")),
                    image("https://example.com/a2=s0", Some("0123456789abcdef.jpg")),
                    PostAttachment::Video {
                        video: None,
                        title: Some("Gone".into()),
                    },
                    PostAttachment::Unknown {
                        kind: "sharedPostRenderer".into(),
                        raw: serde_json::json!({"postId": "post-minus-1"}),
                    },
                ],
                published: None,
            }),
        ];
        post.published = Some(Published::Approximate {
            ago: 2,
            unit: TimeUnit::Day,
            observed: at("2026-01-02T03:04:05Z"),
        });
        post
    }

    #[test]
    fn round_trips() {
        let post = sample();
        assert_eq!(parse::<Post>(&serialize(&post)).unwrap(), post);
    }

    fn reject(edit: impl FnOnce(&mut serde_json::Value)) {
        let mut value = serde_json::to_value(sample()).unwrap();
        edit(&mut value);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(parse::<Post>(&bytes).is_err(), "{value}");
    }

    #[test]
    fn accepts_shared_files_and_an_original_without_author() {
        let mut value = serde_json::to_value(sample()).unwrap();
        value["attachments"][1]["file"] = "0123456789abcdef.jpg".into();
        value["attachments"][4]
            .as_object_mut()
            .unwrap()
            .remove("author");
        let post = parse::<Post>(&serde_json::to_vec(&value).unwrap()).unwrap();
        let PostAttachment::Repost(original) = &post.attachments[4] else {
            panic!("{post:?}");
        };
        assert_eq!(original.author, None);
    }

    #[test]
    fn names_images_by_hash_and_format() {
        let jpeg = b"\xff\xd8\xff\xe0rest";
        let name = image_name(jpeg);
        assert_eq!(name, image_name(jpeg));
        assert!(is_valid_image_name(&name), "{name}");
        let (stem, extension) = name.split_once('.').unwrap();
        assert_eq!(extension, "jpg");
        assert_eq!(
            stem,
            &format!("{:x}", Sha256::digest(jpeg))[..IMAGE_HASH_LEN]
        );
        for (bytes, extension) in [
            (b"\x89PNG\r\n\x1a\n...".as_slice(), "png"),
            (b"GIF89a...", "gif"),
            (b"GIF87a...", "gif"),
            (b"RIFF1234WEBPVP8 ", "webp"),
            (b"RIFF1234WAVE", "bin"),
            (b"", "bin"),
        ] {
            let name = image_name(bytes);
            assert!(name.ends_with(&format!(".{extension}")), "{name}");
            assert!(is_valid_image_name(&name), "{name}");
        }
    }

    #[test]
    fn a_read_that_resumes_late_dates_its_later_pages_by_their_own_time() {
        use crate::archive::order::post_key;
        let read = |started: &str, position| FirstRead {
            started: at(started),
            id: uuid::Uuid::new_v4(),
            position,
        };
        let days_ago = |source: &str, ago, observed: &str, first: FirstRead| {
            let mut post = Post::from_read(
                SourceId::youtube(source),
                Audience::Public,
                at(observed),
                first,
            );
            post.published = Some(Published::Approximate {
                ago,
                unit: TimeUnit::Day,
                observed: at(observed),
            });
            post
        };
        // A read that paused for three days between pages. A pause shorter than the unit can
        // still move a later page by one unit, as any two reads either side of a boundary do.
        let x = days_ago(
            "x",
            10,
            "2026-01-04T12:00:00Z",
            read("2026-01-01T12:00:00Z", 30),
        );
        let y = days_ago(
            "y",
            12,
            "2026-01-04T13:00:00Z",
            read("2026-01-04T13:00:00Z", 0),
        );
        assert!(post_key(&x) < post_key(&y), "a newer post stays first");
    }

    #[test]
    fn legacy_posts_sort_by_discovery_then_id_without_a_read() {
        let bytes = serde_json::to_vec(&sample()).unwrap();
        let older = parse::<Post>(&bytes).unwrap();
        assert_eq!(older.first_read, None);
        let mut later = sample();
        later.discovered += jiff::SignedDuration::from_secs(1);
        later.observed = later.discovered;
        use crate::archive::order::post_key;
        assert!(post_key(&older) < post_key(&later));
        let tied = sample();
        assert_eq!(
            post_key(&tied).cmp(&post_key(&older)),
            tied.id.cmp(&older.id)
        );
    }

    #[test]
    fn rejects_unknown_and_invalid_data() {
        reject(|v| v["extra"] = 1.into());
        reject(|v| v["format"] = 2.into());
        reject(|v| v["audience"] = "everyone".into());
        reject(|v| v["body"][0]["color"] = "red".into());
        reject(|v| v["attachments"][0]["file"] = "0123456789ABCDEF.jpg".into());
        reject(|v| v["attachments"][0]["file"] = "../x.jpg".into());
        reject(|v| v["attachments"][0]["file"] = "0123456789abcdef.jpeg".into());
        reject(|v| v["attachments"][2]["choices"] = serde_json::json!([]));
        reject(|v| v["attachments"][2]["choices"][0]["votes"] = 3.into());
        reject(|v| v["attachments"][2]["choices"][0]["image"]["file"] = "x.jpg".into());
        reject(|v| v["attachments"][2]["choices"][0]["percentage"] = "".into());
        reject(|v| v["attachments"][3]["type"] = "".into());
        reject(|v| v["body"][1]["link"] = serde_json::json!({"kind": "site", "url": ""}));
        reject(|v| v["attachments"][2]["type"] = "quiz".into());
        reject(|v| v["attachments"][2]["total"] = "".into());
        reject(|v| {
            v["attachments"][4]["attachments"][2]
                .as_object_mut()
                .unwrap()
                .remove("title");
        });
        reject(|v| v["attachments"][4]["attachments"][2]["video"] = "".into());
        reject(|v| v["body"][2]["link"]["hashtag"] = "".into());
        reject(|v| v["body"][3]["link"]["kind"] = "album".into());
        reject(|v| v["attachments"][0]["kind"] = "gif".into());
        reject(|v| v["attachments"][4]["post"] = "".into());
        reject(|v| v["attachments"][4]["extra"] = 1.into());
        reject(|v| v["attachments"][4]["author"] = "".into());
        reject(|v| v["attachments"][4]["attachments"][0]["file"] = "x.jpg".into());
        reject(|v| {
            v["attachments"][4]["attachments"] =
                serde_json::json!([{"kind": "repost", "post": "p", "author": "c"}]);
        });
        reject(|v| v["source"]["id"] = "".into());
        reject(|v| v["observed"] = "2025-01-01T00:00:00Z".into());
        reject(|v| {
            v["published"] = serde_json::json!({
                "precision": "approximate", "ago": 1, "unit": "unknown",
                "observed": "2026-01-02T03:04:05Z"
            })
        });
    }
}
