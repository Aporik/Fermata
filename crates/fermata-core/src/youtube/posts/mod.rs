//! Reads a channel's Posts tab from InnerTube browse responses. Sends nothing.
//!
//! Renderer shapes come from the old app and still need confirming against YouTube (P23).

use jiff::Timestamp;
use serde_json::{Map, Value};

use super::catalog::browse::ago;
use crate::archive::{Published, TimeUnit};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub posts: Vec<Post>,
    /// The continuation token of the next page.
    pub next: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Post {
    pub id: String,
    /// The author's channel ID, when the renderer names it.
    pub author: Option<String>,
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
    pub channel: Option<String>,
    pub video: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Attachment {
    Images(Vec<Image>),
    Video {
        id: String,
        title: String,
    },
    Poll {
        choices: Vec<Choice>,
        total_votes: Option<String>,
    },
    /// A repost of another channel's post.
    Repost(Box<Post>),
    /// An attachment this reader does not know, without tracking fields.
    Unknown {
        kind: String,
        content: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub text: String,
    pub percentage: Option<String>,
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
fn without_size(url: &str) -> &str {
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
        .unwrap_or_default();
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
    if let Some(shared) = item.get("sharedPostRenderer") {
        let original = shared
            .get("originalPost")
            .ok_or("a repost has no original")?;
        let mut post = renderer(shared, "/content", seen)?;
        post.attachment = Some(Attachment::Repost(Box::new(self::post(original, seen)?)));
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
        .map(attachment)
        .transpose()?;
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
        author: value
            .pointer("/authorEndpoint/browseEndpoint/browseId")
            .or_else(|| value.pointer("/endpoint/browseEndpoint/browseId"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        body: array(value.pointer(&format!("{body}/runs")))
            .iter()
            .map(run)
            .collect(),
        attachment: None,
        members_only: value.get("sponsorsOnlyBadge").is_some(),
        published: value.get("publishedTimeText").map(text).and_then(|time| {
            let (ago, unit) =
                ago(&time).or_else(|| time.ends_with(" ago").then_some((0, TimeUnit::Unknown)))?;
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
    let string = |pointer: &str| {
        endpoint
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    Run {
        text: value["text"].as_str().unwrap_or_default().to_owned(),
        bold: value["bold"] == true,
        italics: value["italics"] == true,
        url: endpoint
            .pointer("/urlEndpoint/url")
            .and_then(Value::as_str)
            .and_then(destination),
        channel: string("/browseEndpoint/browseId"),
        video: string("/watchEndpoint/videoId"),
    }
}

/// Reduces a `youtube.com/redirect` link to its `q` destination and drops anything not http or https.
fn destination(url: &str) -> Option<String> {
    let url = if url.contains("youtube.com/redirect?") {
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

fn attachment(value: &Value) -> Result<Attachment, String> {
    if let Some(image) = value.get("backstageImageRenderer") {
        return Ok(Attachment::Images(vec![image_of(image)?]));
    }
    if let Some(multi) = value.get("postMultiImageRenderer") {
        let images = array(multi.get("images"))
            .iter()
            .map(|image| image_of(&image["backstageImageRenderer"]))
            .collect::<Result<_, _>>()?;
        return Ok(Attachment::Images(images));
    }
    if let Some(video) = value.get("videoRenderer") {
        return Ok(Attachment::Video {
            id: video["videoId"]
                .as_str()
                .ok_or("a video attachment has no videoId")?
                .to_owned(),
            title: text(&video["title"]),
        });
    }
    if let Some(poll) = value.get("pollRenderer") {
        return Ok(Attachment::Poll {
            choices: array(poll.get("choices"))
                .iter()
                .map(|choice| Choice {
                    text: text(&choice["text"]),
                    percentage: choice.get("votePercentage").map(text),
                })
                .collect(),
            total_votes: poll.get("totalVotes").map(text),
        });
    }
    let (kind, content) = value
        .as_object()
        .and_then(|object| object.iter().next())
        .ok_or("an empty attachment")?;
    Ok(Attachment::Unknown {
        kind: kind.clone(),
        content: untracked(content),
    })
}

fn image_of(renderer: &Value) -> Result<Image, String> {
    array(renderer.pointer("/image/thumbnails"))
        .iter()
        .filter_map(|thumbnail| thumbnail["url"].as_str())
        .next_back()
        .map(Image::new)
        .ok_or_else(|| "an image has no URL".into())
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
/// Poll counts and an image's size suffix are ignored. A different image identity counts here;
/// the caller still compares the fetched bytes before writing a revision.
pub fn edited(saved: &Post, observed: &Post) -> bool {
    saved.body != observed.body
        || match (&saved.attachment, &observed.attachment) {
            (Some(saved), Some(observed)) => attachment_edited(saved, observed),
            (saved, observed) => saved.is_some() != observed.is_some(),
        }
}

fn attachment_edited(saved: &Attachment, observed: &Attachment) -> bool {
    match (saved, observed) {
        (Attachment::Images(saved), Attachment::Images(observed)) => !saved
            .iter()
            .map(Image::identity)
            .eq(observed.iter().map(Image::identity)),
        (
            Attachment::Poll { choices: saved, .. },
            Attachment::Poll {
                choices: observed, ..
            },
        ) => !saved
            .iter()
            .map(|c| &c.text)
            .eq(observed.iter().map(|c| &c.text)),
        (Attachment::Repost(saved), Attachment::Repost(observed)) => {
            saved.id != observed.id || edited(saved, observed)
        }
        (saved, observed) => saved != observed,
    }
}
