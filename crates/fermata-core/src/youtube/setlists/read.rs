//! Reads the watch page and the `next` responses of comments and replies. Sends nothing.

use serde_json::Value;

use crate::archive::music::Stamp;
use crate::youtube::chat;

/// What a watch page says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watch {
    pub access: Access,
    /// `None` when the page lacks the parts that prove chapters absent.
    pub chapters: Option<Vec<Chapter>>,
    /// The token of the first comment page. `None` when comments are off or absent.
    pub comments: Option<String>,
    /// A signed-in read came back signed out.
    pub logged_out: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Open,
    /// Members-only or age-restricted for this viewer.
    SignInRequired,
    /// Private, deleted, or blocked.
    Unavailable,
    /// A bot check, which asks to sign in and says nothing about the video.
    Limited,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    pub start_ms: u64,
    pub title: String,
}

/// One top-level comment with what its thread offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub comment: Comment,
    pub pinned: bool,
    /// The token of the first reply page.
    pub replies: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub text: String,
    /// Spans to strip when parsing, in UTF-16 code units of `text`.
    pub stamps: Vec<Stamp>,
    pub handle: Option<String>,
    pub channel: Option<String>,
    /// The video's uploader wrote it.
    pub uploader: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comments {
    pub threads: Vec<Thread>,
    pub next: Option<String>,
    /// A signed-in read came back signed out.
    pub logged_out: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replies {
    pub comments: Vec<Comment>,
    pub next: Option<String>,
    /// A signed-in read came back signed out.
    pub logged_out: bool,
}

pub fn watch(html: &str) -> Result<Watch, String> {
    let data =
        chat::assigned(html, "ytInitialData").ok_or("the watch page has no ytInitialData")?;
    let player = chat::assigned(html, "ytInitialPlayerResponse")
        .ok_or("the watch page has no ytInitialPlayerResponse")?;
    let logged_out = logged_out(&player) || logged_out(&data);
    let status = player
        .get("playabilityStatus")
        .ok_or("the watch page has no playability status")?;
    let state = status.get("status").and_then(Value::as_str);
    let reason = status
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let access = if chat::needs_sign_in(status) {
        Access::SignInRequired
    } else if state == Some("LOGIN_REQUIRED") && !reason.contains("private") {
        Access::Limited
    } else if state == Some("OK") || state == Some("LIVE_STREAM_OFFLINE") {
        Access::Open
    } else {
        Access::Unavailable
    };
    let results = data.pointer("/contents/twoColumnWatchNextResults/results/results/contents");
    let chapters = results.and_then(|_| chapters(&data));
    Ok(Watch {
        access,
        chapters,
        comments: array(results).iter().find_map(comment_section),
        logged_out,
    })
}

/// The first `DESCRIPTION_CHAPTERS` marker list anywhere in the page, skipping keys without a
/// value such as `visibleOnLoad`. YouTube's automatic chapters are not read. `None` when any chapter fails to parse, since a partial list cannot
/// prove the others absent.
fn chapters(data: &Value) -> Option<Vec<Chapter>> {
    let Some(markers) = find(data, &|value| {
        value.get("key").and_then(Value::as_str) == Some("DESCRIPTION_CHAPTERS")
            && value.get("value").is_some()
    }) else {
        return Some(Vec::new());
    };
    markers
        .pointer("/value/chapters")?
        .as_array()?
        .iter()
        .map(|chapter| {
            let chapter = chapter.get("chapterRenderer")?;
            Some(Chapter {
                start_ms: chapter.get("timeRangeStartMillis")?.as_u64()?,
                title: text(chapter.get("title")?)?,
            })
        })
        .collect()
}

fn comment_section(section: &Value) -> Option<String> {
    let section = section.get("itemSectionRenderer")?;
    if section.get("sectionIdentifier").and_then(Value::as_str) != Some("comment-item-section") {
        return None;
    }
    array(section.get("contents")).iter().find_map(token)
}

/// The continuation token of a `continuationItemRenderer`.
fn token(item: &Value) -> Option<String> {
    let item = item.get("continuationItemRenderer")?;
    ["/continuationEndpoint", "/button/buttonRenderer/command"]
        .iter()
        .find_map(|path| {
            item.pointer(&format!("{path}/continuationCommand/token"))?
                .as_str()
        })
        .map(str::to_owned)
}

fn logged_out(response: &Value) -> bool {
    response.pointer("/responseContext/mainAppWebResponseContext/loggedOut")
        == Some(&Value::Bool(true))
}

/// A page of top-level comments.
pub fn comments(body: &str) -> Result<Comments, String> {
    let response: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let entities = entities(&response);
    let mut page = Comments {
        logged_out: logged_out(&response),
        ..Comments::default()
    };
    for item in items(&response)? {
        if let Some(thread) = item.get("commentThreadRenderer") {
            let view = thread
                .pointer("/commentViewModel/commentViewModel")
                .ok_or("a comment thread has no view model")?;
            let comment = comment(view, &entities)?;
            let replies = array(thread.pointer("/replies/commentRepliesRenderer/contents"))
                .iter()
                .find_map(token);
            page.threads.push(Thread {
                comment,
                pinned: view.get("pinnedText").is_some(),
                replies,
            });
        } else if let Some(next) = token(item) {
            page.next = Some(next);
        }
    }
    Ok(page)
}

/// A page of one thread's replies.
pub fn replies(body: &str) -> Result<Replies, String> {
    let response: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let entities = entities(&response);
    let mut page = Replies {
        logged_out: logged_out(&response),
        ..Replies::default()
    };
    for item in items(&response)? {
        if let Some(view) = item.get("commentViewModel") {
            page.comments.push(comment(view, &entities)?);
        } else if let Some(next) = token(item) {
            page.next = Some(next);
        }
    }
    Ok(page)
}

fn items(response: &Value) -> Result<Vec<&Value>, String> {
    let actions: Vec<&Value> = array(response.get("onResponseReceivedEndpoints"))
        .iter()
        .filter_map(|endpoint| {
            endpoint
                .get("reloadContinuationItemsCommand")
                .or_else(|| endpoint.get("appendContinuationItemsAction"))
        })
        .collect();
    if actions.is_empty() {
        return Err("the response continues no items".into());
    }
    Ok(actions
        .into_iter()
        .flat_map(|action| array(action.get("continuationItems")))
        .collect())
}

fn entities(response: &Value) -> Vec<&Value> {
    array(response.pointer("/frameworkUpdates/entityBatchUpdate/mutations"))
        .iter()
        .filter_map(|mutation| mutation.pointer("/payload/commentEntityPayload"))
        .collect()
}

fn comment(view: &Value, entities: &[&Value]) -> Result<Comment, String> {
    let key = view
        .get("commentKey")
        .and_then(Value::as_str)
        .ok_or("a comment has no key")?;
    let entity = entities
        .iter()
        .find(|entity| entity.get("key").and_then(Value::as_str) == Some(key))
        .ok_or("a comment has no entity")?;
    let id = entity
        .pointer("/properties/commentId")
        .and_then(Value::as_str)
        .ok_or("a comment has no ID")?;
    let content = entity.pointer("/properties/content");
    let text = content
        .and_then(|content| content.get("content"))
        .and_then(Value::as_str)
        .ok_or("a comment has no text")?;
    let author = |name| {
        entity
            .pointer(&format!("/author/{name}"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    Ok(Comment {
        id: id.to_owned(),
        text: text.to_owned(),
        stamps: stamps(text, array(content.and_then(|c| c.get("attachmentRuns")))),
        handle: author("displayName"),
        channel: author("channelId"),
        uploader: entity.pointer("/author/isCreator") == Some(&Value::Bool(true)),
    })
}

/// Custom emoji, membership stamps and picked emoji, as YouTube marks them. Parsing decides
/// which of them to strip.
fn stamps(text: &str, runs: &[Value]) -> Vec<Stamp> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut stamps: Vec<Stamp> = runs
        .iter()
        .filter_map(|run| {
            let start = usize::try_from(run.get("startIndex")?.as_u64()?).ok()?;
            let end = start.checked_add(usize::try_from(run.get("length")?.as_u64()?).ok()?)?;
            // A span must cover whole characters.
            String::from_utf16(units.get(start..end)?).ok()?;
            (start < end).then_some(Stamp { start, end })
        })
        .collect();
    stamps.sort_by_key(|stamp| stamp.start);
    // Overlapping spans would make the parser strip a unit twice.
    stamps.dedup_by(|later, earlier| later.start < earlier.end);
    stamps
}

fn text(value: &Value) -> Option<String> {
    if let Some(text) = value.get("simpleText").and_then(Value::as_str) {
        return Some(text.to_owned());
    }
    let runs = value.get("runs")?.as_array()?;
    Some(
        runs.iter()
            .filter_map(|run| run.get("text").and_then(Value::as_str))
            .collect(),
    )
}

fn find<'a>(value: &'a Value, matches: &dyn Fn(&Value) -> bool) -> Option<&'a Value> {
    if matches(value) {
        return Some(value);
    }
    match value {
        Value::Object(map) => map.values().find_map(|value| find(value, matches)),
        Value::Array(values) => values.iter().find_map(|value| find(value, matches)),
        _ => None,
    }
}

fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}
