use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::record::{Format, PostId, Published, Record, RecordError, SourceId, TimeUnit};

/// Contents of `post.json`: the latest revision of a community post. An edit keeps the replaced
/// `post.json` verbatim in `history/`, while a change that is no edit replaces it in place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Post {
    format: Format,
    id: PostId,
    source: SourceId,
    pub audience: Audience,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<Run>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<PostAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<Published>,
    /// The first observation of the post.
    pub discovered: Timestamp,
    /// When this revision was read.
    pub observed: Timestamp,
}

impl Post {
    pub fn new(source: SourceId, audience: Audience, observed: Timestamp) -> Self {
        Self {
            format: Format,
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
    Video { video: String },
    Channel { channel: String },
    Site { url: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum PostAttachment {
    /// `file` is absent until the image is saved. Attachments with the same bytes, in this post,
    /// its repost's original, or a revision in `history/`, share one file.
    Image {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
    },
    /// Tentative until the P23 study records what a poll shows.
    Poll { choices: Vec<Choice> },
    Video {
        video: String,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub text: String,
    /// The count seen with this revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub votes: Option<u64>,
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
    let digest = Sha256::digest(bytes);
    let hash: String = (digest.iter().take(IMAGE_HASH_LEN / 2))
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{hash}.{extension}")
}

fn is_valid_image_name(name: &str) -> bool {
    let Some((stem, extension)) = name.split_once('.') else {
        return false;
    };
    stem.len() == IMAGE_HASH_LEN
        && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && IMAGE_EXTENSIONS.contains(&extension)
}

impl Record for Post {
    type Id = PostId;
    const FILE: &str = "post.json";

    fn id(&self) -> PostId {
        self.id
    }

    fn validate(&self) -> Result<(), RecordError> {
        validate_content(self.published.as_ref(), &self.attachments)?;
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
                validate_content(original.published.as_ref(), &original.attachments)?;
            }
        }
        if self.source.id.is_empty() || self.observed < self.discovered {
            return Err(RecordError::Post);
        }
        Ok(())
    }
}

/// Checks what a post and the original of a repost share.
fn validate_content(
    published: Option<&Published>,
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
    let valid = attachments.iter().all(|attachment| match attachment {
        PostAttachment::Image { url, file } => {
            !url.is_empty() && file.as_deref().is_none_or(is_valid_image_name)
        }
        PostAttachment::Poll { choices } => !choices.is_empty(),
        PostAttachment::Video { video, .. } => !video.is_empty(),
        PostAttachment::Repost(_) => true,
        PostAttachment::Unknown { kind, .. } => !kind.is_empty(),
    });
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
        ];
        post.attachments = vec![
            PostAttachment::Image {
                url: "https://example.com/a=s0".into(),
                file: Some("0123456789abcdef.jpg".into()),
            },
            PostAttachment::Image {
                url: "https://example.com/b=s0".into(),
                file: None,
            },
            PostAttachment::Poll {
                choices: vec![Choice {
                    text: "yes".into(),
                    votes: Some(3),
                }],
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
                    PostAttachment::Image {
                        url: "https://example.com/c=s0".into(),
                        file: Some("fedcba9876543210.jpg".into()),
                    },
                    PostAttachment::Image {
                        url: "https://example.com/a2=s0".into(),
                        file: Some("0123456789abcdef.jpg".into()),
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
    fn rejects_unknown_and_invalid_data() {
        reject(|v| v["extra"] = 1.into());
        reject(|v| v["format"] = 2.into());
        reject(|v| v["audience"] = "everyone".into());
        reject(|v| v["body"][0]["color"] = "red".into());
        reject(|v| v["attachments"][0]["file"] = "0123456789ABCDEF.jpg".into());
        reject(|v| v["attachments"][0]["file"] = "../x.jpg".into());
        reject(|v| v["attachments"][0]["file"] = "0123456789abcdef.jpeg".into());
        reject(|v| v["attachments"][2]["choices"] = serde_json::json!([]));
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
