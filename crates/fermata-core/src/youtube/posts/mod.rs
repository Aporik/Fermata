//! Reads a channel's Posts tab from InnerTube browse responses. Sends nothing.
//!
//! Shapes follow the P23 reads recorded in `docs/fourth-release.md`.

use jiff::Timestamp;
use serde_json::{Map, Value, json};

use super::catalog::browse::ago;
use crate::archive::{Published, TimeUnit};

pub mod collect;
#[cfg(test)]
mod collect_tests;
mod convert;
pub mod http;
pub mod images;
#[cfg(test)]
mod tests;

/// Browse params for a channel's Posts tab.
pub const PARAMS: &str = "EgVwb3N0c_IGBAoCSgA=";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub posts: Vec<Post>,
    /// The continuation token of the next page.
    pub next: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Post {
    pub id: String,
    /// The author's channel ID (`UC…`), when the renderer names it. A repost names the reposting
    /// channel.
    pub author: Option<String>,
    /// The author's display name as the read shows it.
    pub author_name: Option<String>,
    pub body: Vec<Run>,
    pub attachment: Option<Attachment>,
    pub members_only: bool,
    pub published: Option<Published>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italics: bool,
    /// An http or https destination, never a redirect with its token.
    pub url: Option<String>,
    /// A channel ID (`UC…`).
    pub channel: Option<String>,
    /// A video or Short ID.
    pub video: Option<String>,
    /// A hashtag without its `#`.
    pub hashtag: Option<String>,
    /// A playlist ID, without the `VL` of its browse ID.
    pub playlist: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Attachment {
    Images(Vec<Image>),
    Video {
        /// None when the video is unavailable: private and deleted look the same.
        id: Option<String>,
        title: String,
    },
    Poll {
        kind: PollKind,
        choices: Vec<Choice>,
        /// The rounded total as served, such as `1.2K votes`. No per-choice count is served.
        total_votes: Option<String>,
    },
    Quiz {
        choices: Vec<QuizChoice>,
        /// The rounded total as served, such as `1.2K answered`.
        total_answers: Option<String>,
        /// The untracked attachment object, kept for `post.json`'s `unknown` attachment kind.
        raw: Value,
    },
    Playlist {
        id: String,
        title: String,
        /// The untracked attachment object, kept for `post.json`'s `unknown` attachment kind.
        raw: Value,
    },
    /// A repost of another channel's post.
    Repost(Box<Post>),
    /// An attachment this reader does not know or cannot read: the whole attachment object without
    /// tracking fields, named by its first key.
    Unknown {
        kind: String,
        content: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub text: String,
    /// The choice's picture in an image poll.
    pub image: Option<Image>,
    /// The share served to a signed-in account that has not voted, such as `22%`.
    pub percentage: Option<String>,
}

impl Choice {
    /// What the author wrote: the text and the image identity, without the served share.
    fn identity(&self) -> (&str, Option<&str>) {
        (&self.text, self.image.as_ref().map(Image::identity))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollKind {
    Text,
    Image,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuizChoice {
    pub text: String,
    pub explanation: Option<String>,
    pub correct: bool,
}

/// An image at its original size: the URL ends in `=s0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub url: String,
}

impl Image {
    fn new(url: &str) -> Self {
        let url = if url.starts_with("//") {
            format!("https:{url}")
        } else {
            url.to_owned()
        };
        Self {
            url: format!("{}=s0", without_size(&url)),
        }
    }

    /// The URL without its size suffix, which stays the same across sizes of one image.
    pub fn identity(&self) -> &str {
        without_size(&self.url)
    }
}

/// Cuts the suffix after the first `=` of the last path segment, such as `=s1080-c-fcrop64=1,...`.
pub fn without_size(url: &str) -> &str {
    let segment = url.rfind('/').map_or(0, |slash| slash + 1);
    url[segment..]
        .find('=')
        .map_or(url, |equals| &url[..segment + equals])
}

/// Reads the first page. A channel without a Posts tab answers with another tab and lists nothing.
pub fn first(body: &str, seen: Timestamp) -> Result<Page, String> {
    let response: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let selected = array(response.pointer("/contents/twoColumnBrowseResultsRenderer/tabs"))
        .iter()
        .filter_map(|tab| tab.get("tabRenderer"))
        .find(|tab| tab["selected"] == true)
        .ok_or("no selected tab")?;
    let url = selected
        .pointer("/endpoint/commandMetadata/webCommandMetadata/url")
        .and_then(Value::as_str)
        .ok_or("the selected tab has no URL")?;
    if !(url.ends_with("/posts") || url.ends_with("/community")) {
        return Ok(Page::default());
    }
    let items = array(selected.pointer("/content/sectionListRenderer/contents"))
        .iter()
        .flat_map(|section| array(section.pointer("/itemSectionRenderer/contents")));
    page(items, seen)
}

/// Reads a continuation page.
pub fn next(body: &str, seen: Timestamp) -> Result<Page, String> {
    let response: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let actions: Vec<_> = ["onResponseReceivedEndpoints", "onResponseReceivedActions"]
        .iter()
        .flat_map(|key| array(response.get(*key)))
        .filter_map(|action| action.get("appendContinuationItemsAction"))
        .collect();
    if actions.is_empty() {
        return Err("missing continuation action".into());
    }
    let items = actions
        .into_iter()
        .flat_map(|action| array(action.get("continuationItems")));
    page(items, seen)
}

fn page<'a>(items: impl Iterator<Item = &'a Value>, seen: Timestamp) -> Result<Page, String> {
    let mut page = Page::default();
    for item in items {
        if let Some(token) = item
            .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
            .and_then(Value::as_str)
        {
            page.next = Some(token.to_owned());
            continue;
        }
        let item = item
            .pointer("/backstagePostThreadRenderer/post")
            .unwrap_or(item);
        page.posts.push(post(item, seen)?);
    }
    Ok(page)
}

fn post(item: &Value, seen: Timestamp) -> Result<Post, String> {
    post_inner(item, seen, true)
}

fn post_inner(item: &Value, seen: Timestamp, allow_repost: bool) -> Result<Post, String> {
    if let Some(shared) = item.get("sharedPostRenderer") {
        let mut post = renderer(shared, "/content", seen)?;
        // An original that cannot be read, or a nested repost inside a repost's original, keeps
        // its raw content so the outer post still saves.
        let original = shared.get("originalPost").unwrap_or(&Value::Null);
        post.attachment = Some(if allow_repost {
            match post_inner(original, seen, false) {
                Ok(original) => Attachment::Repost(Box::new(original)),
                Err(_) => unknown(&json!({ "originalPost": original })),
            }
        } else {
            Attachment::Unknown {
                kind: "sharedPostRenderer".into(),
                content: untracked(original),
            }
        });
        return Ok(post);
    }
    let renderer_value = item
        .get("backstagePostRenderer")
        .or_else(|| item.get("postRenderer"))
        .ok_or_else(|| format!("unsupported item {:?}", keys(item)))?;
    let mut post = renderer(renderer_value, "/contentText", seen)?;
    post.attachment = renderer_value
        .get("backstageAttachment")
        .filter(|value| !value.is_null())
        .map(attachment);
    Ok(post)
}

fn renderer(value: &Value, body: &str, seen: Timestamp) -> Result<Post, String> {
    let id = value
        .get("postId")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or("a post has no postId")?;
    Ok(Post {
        id: id.to_owned(),
        // A repost has no `authorEndpoint`; its `endpoint` names the reposting channel.
        author: value
            .pointer("/authorEndpoint/browseEndpoint/browseId")
            .or_else(|| value.pointer("/endpoint/browseEndpoint/browseId"))
            .and_then(Value::as_str)
            .and_then(channel),
        author_name: value
            .get("authorText")
            .or_else(|| value.get("displayName"))
            .map(text)
            .filter(|name| !name.is_empty()),
        body: array(value.pointer(&format!("{body}/runs")))
            .iter()
            .map(run)
            .collect(),
        attachment: None,
        members_only: value.get("sponsorsOnlyBadge").is_some(),
        // `N days ago`, `N days ago (edited)`, or `shared N days ago` on a repost.
        published: value.get("publishedTimeText").map(text).and_then(|time| {
            let time = time.strip_suffix(" (edited)").unwrap_or(&time);
            let (ago, unit) =
                ago(time).or_else(|| time.ends_with(" ago").then_some((0, TimeUnit::Unknown)))?;
            Some(Published::Approximate {
                ago,
                unit,
                observed: seen,
            })
        }),
    })
}

fn run(value: &Value) -> Run {
    let endpoint = &value["navigationEndpoint"];
    let string = |pointer: &str| endpoint.pointer(pointer).and_then(Value::as_str);
    let text = value["text"].as_str().unwrap_or_default();
    let browse = string("/browseEndpoint/browseId").unwrap_or_default();
    Run {
        text: text.to_owned(),
        bold: value["bold"] == true,
        italics: value["italics"] == true,
        url: string("/urlEndpoint/url").and_then(destination),
        channel: channel(browse),
        video: string("/watchEndpoint/videoId")
            .or_else(|| string("/reelWatchEndpoint/videoId"))
            .map(str::to_owned),
        // The tag comes from `/hashtag/<tag>`, percent-encoded, or else from the shown `#tag`.
        hashtag: (browse == "FEhashtag")
            .then(|| {
                string("/commandMetadata/webCommandMetadata/url")
                    .and_then(|url| url.strip_prefix("/hashtag/"))
                    .and_then(|tag| percent_decode(&tag.replace('+', "%2B")))
                    .or_else(|| text.strip_prefix('#').map(str::to_owned))
            })
            .flatten()
            .filter(|tag| !tag.is_empty()),
        playlist: browse
            .strip_prefix("VL")
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
    }
}

/// A browse ID that names a channel. Hashtags (`FEhashtag`) and playlists (`VL…`) do not.
fn channel(browse_id: &str) -> Option<String> {
    browse_id.starts_with("UC").then(|| browse_id.to_owned())
}

/// Reduces a `youtube.com/redirect` link to its `q` destination and drops anything not http or https.
fn destination(url: &str) -> Option<String> {
    let is_redirect = [
        "https://www.youtube.com/redirect?",
        "https://youtube.com/redirect?",
        "http://www.youtube.com/redirect?",
        "http://youtube.com/redirect?",
    ]
    .iter()
    .any(|prefix| url.starts_with(prefix));
    let url = if is_redirect {
        let query = url.split_once('?')?.1;
        let q = query.split('&').find_map(|pair| pair.strip_prefix("q="))?;
        percent_decode(q)?
    } else {
        url.to_owned()
    };
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = text.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Reads an attachment. One that cannot be read keeps its raw content, so its post still saves.
pub(crate) fn attachment(value: &Value) -> Attachment {
    known(value).unwrap_or_else(|| unknown(value))
}

fn known(value: &Value) -> Option<Attachment> {
    if let Some(image) = value.get("backstageImageRenderer") {
        return Some(Attachment::Images(vec![image_of(&image["image"])?]));
    }
    if let Some(multi) = value.get("postMultiImageRenderer") {
        let images = array(multi.get("images"))
            .iter()
            .map(|image| image_of(image.pointer("/backstageImageRenderer/image")?))
            .collect::<Option<_>>()?;
        return Some(Attachment::Images(images));
    }
    if let Some(video) = value.get("videoRenderer") {
        return Some(Attachment::Video {
            id: video["videoId"].as_str().map(str::to_owned),
            title: text(&video["title"]),
        });
    }
    if let Some(poll) = value.get("pollRenderer") {
        return Some(Attachment::Poll {
            kind: if poll["type"] == "POLL_TYPE_IMAGE" {
                PollKind::Image
            } else {
                PollKind::Text
            },
            choices: array(poll.get("choices"))
                .iter()
                .map(|choice| Choice {
                    text: text(&choice["text"]),
                    image: choice.get("image").and_then(image_of),
                    percentage: choice.get("votePercentageIfNotSelected").map(text),
                })
                .collect(),
            total_votes: poll.get("totalVotes").map(text),
        });
    }
    if let Some(quiz) = value.get("quizRenderer") {
        return Some(Attachment::Quiz {
            choices: array(quiz.get("choices"))
                .iter()
                .map(|choice| QuizChoice {
                    text: text(&choice["text"]),
                    explanation: choice.get("explanation").map(text),
                    correct: choice["isCorrect"] == true,
                })
                .collect(),
            total_answers: quiz.get("totalVotes").map(text),
            raw: untracked(value),
        });
    }
    let playlist = value.get("playlistRenderer")?;
    Some(Attachment::Playlist {
        id: playlist["playlistId"].as_str()?.to_owned(),
        title: text(&playlist["title"]),
        raw: untracked(value),
    })
}

/// Keeps the whole attachment without tracking fields, named by its first other key.
fn unknown(value: &Value) -> Attachment {
    let content = untracked(value);
    let kind = content
        .as_object()
        .and_then(|object| object.keys().next())
        .filter(|key| !key.is_empty())
        .cloned()
        .unwrap_or_else(|| "unknown".into());
    Attachment::Unknown { kind, content }
}

/// Reads an `image` object's largest thumbnail.
fn image_of(image: &Value) -> Option<Image> {
    array(image.get("thumbnails"))
        .iter()
        .filter_map(|thumbnail| thumbnail["url"].as_str())
        .rfind(|url| !url.is_empty())
        .map(Image::new)
}

fn untracked(value: &Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.as_str(),
                        "trackingParams" | "clickTrackingParams" | "loggingDirectives"
                    )
                })
                .map(|(key, value)| (key.clone(), untracked(value)))
                .collect::<Map<_, _>>(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(untracked).collect()),
        other => other.clone(),
    }
}

fn text(value: &Value) -> String {
    value["simpleText"].as_str().map_or_else(
        || {
            array(value.get("runs"))
                .iter()
                .filter_map(|run| run["text"].as_str())
                .collect()
        },
        str::to_owned,
    )
}

fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn keys(value: &Value) -> Vec<&String> {
    value.as_object().into_iter().flat_map(Map::keys).collect()
}

/// Whether an observed post is an edit of a saved one: a changed body or attachment.
///
/// Counts, percentages, an image's size suffix, and a linked video's or playlist's own title are
/// ignored. A linked video turning unavailable is no edit: YouTube hid it, the author did not change
/// the post. A different image identity counts here; the caller still compares the fetched bytes
/// before writing a revision.
pub fn edited(saved: &Post, observed: &Post) -> bool {
    saved.body != observed.body
        || match (&saved.attachment, &observed.attachment) {
            (Some(saved), Some(observed)) => attachment_edited(saved, observed),
            (saved, observed) => saved.is_some() != observed.is_some(),
        }
}

pub(crate) fn attachment_edited(saved: &Attachment, observed: &Attachment) -> bool {
    match (saved, observed) {
        (Attachment::Images(saved), Attachment::Images(observed)) => !saved
            .iter()
            .map(Image::identity)
            .eq(observed.iter().map(Image::identity)),
        (
            Attachment::Video {
                id: Some(saved), ..
            },
            Attachment::Video {
                id: Some(observed), ..
            },
        ) => saved != observed,
        (Attachment::Video { .. }, Attachment::Video { .. }) => false,
        (
            Attachment::Poll {
                kind: saved_kind,
                choices: saved,
                ..
            },
            Attachment::Poll {
                kind: observed_kind,
                choices: observed,
                ..
            },
        ) => {
            saved_kind != observed_kind
                || !saved
                    .iter()
                    .map(Choice::identity)
                    .eq(observed.iter().map(Choice::identity))
        }
        (
            Attachment::Quiz { choices: saved, .. },
            Attachment::Quiz {
                choices: observed, ..
            },
        ) => saved != observed,
        (Attachment::Playlist { id: saved, .. }, Attachment::Playlist { id: observed, .. }) => {
            saved != observed
        }
        (Attachment::Repost(saved), Attachment::Repost(observed)) => {
            saved.id != observed.id || edited(saved, observed)
        }
        // Raw content holds counts and per-request tokens, so only a changed kind is an edit.
        (Attachment::Unknown { kind: saved, .. }, Attachment::Unknown { kind: observed, .. }) => {
            saved != observed
        }
        (saved, observed) => saved != observed,
    }
}
