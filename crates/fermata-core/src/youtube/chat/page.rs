//! Reads the watch page, replay responses, and popout chat pages.

use serde_json::Value;

/// One page of a replay in one view.
#[derive(Debug)]
pub(super) struct Page {
    /// `liveChatContinuation.actions`, exactly as served.
    pub actions: Vec<Value>,
    /// The next page's token. `None` on the last page.
    pub next: Option<String>,
    /// The view menu, empty when the page has no header.
    pub views: Vec<View>,
}

#[derive(Debug)]
pub(super) struct View {
    pub title: String,
    pub selected: bool,
    pub continuation: String,
}

/// The token that opens the replay in its Top chat view, or `None` when the video has no
/// replay: it never had chat, is live, or is still processing.
pub(super) fn watch(html: &str) -> Result<Option<String>, String> {
    let data = initial_data(html).ok_or("the watch page has no ytInitialData")?;
    let Some(chat) =
        data.pointer("/contents/twoColumnWatchNextResults/conversationBar/liveChatRenderer")
    else {
        return Ok(None);
    };
    if chat.get("isReplay") != Some(&Value::Bool(true)) {
        return Ok(None);
    }
    array(chat.get("continuations"))
        .iter()
        .find_map(|continuation| {
            continuation
                .pointer("/reloadContinuationData/continuation")
                .and_then(Value::as_str)
        })
        .map(|token| Some(token.to_owned()))
        .ok_or_else(|| "the replay chat has no continuation".to_owned())
}

/// A `get_live_chat_replay` response.
pub(super) fn replay(body: &str) -> Result<Page, String> {
    let data: Value = serde_json::from_str(body).map_err(|error| error.to_string())?;
    page(&data)
}

/// A popout chat page, whose `ytInitialData` has the same shape as a replay response.
pub(super) fn popout(html: &str) -> Result<Page, String> {
    page(&initial_data(html).ok_or("the popout page has no ytInitialData")?)
}

fn page(data: &Value) -> Result<Page, String> {
    let chat = data
        .pointer("/continuationContents/liveChatContinuation")
        .ok_or("the response has no liveChatContinuation")?;
    let actions = array(chat.get("actions")).to_vec();
    // `playerSeekContinuationData` seeks within the replay and does not page it.
    let next = array(chat.get("continuations"))
        .iter()
        .find_map(|continuation| {
            continuation
                .pointer("/liveChatReplayContinuationData/continuation")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    let views = array(chat.pointer(
        "/header/liveChatHeaderRenderer/viewSelector/sortFilterSubMenuRenderer/subMenuItems",
    ))
    .iter()
    .filter_map(|item| {
        Some(View {
            title: item.get("title")?.as_str()?.to_owned(),
            selected: item.get("selected") == Some(&Value::Bool(true)),
            continuation: item
                .pointer("/continuation/reloadContinuationData/continuation")?
                .as_str()?
                .to_owned(),
        })
    })
    .collect();
    Ok(Page {
        actions,
        next,
        views,
    })
}

/// The full replay view in the menu of a page that shows Top chat: the other of exactly two
/// views. A signed-in page names its views in the account's language, so the selection decides,
/// not the titles.
pub(super) fn other_view(views: &[View]) -> Option<&View> {
    let [first, second] = views else {
        return None;
    };
    if first.selected == second.selected {
        return None;
    }
    let other = if first.selected { second } else { first };
    (other.title != TOP_CHAT).then_some(other)
}

/// Whether a page's menu selects the view named `title`. A page without a menu passes.
pub(super) fn shows(page: &Page, title: &str) -> bool {
    page.views.is_empty()
        || page
            .views
            .iter()
            .any(|view| view.selected && view.title == title)
}

const TOP_CHAT: &str = "Top chat replay";

/// The first `ytInitialData` object that a page assigns.
fn initial_data(html: &str) -> Option<Value> {
    html.match_indices("ytInitialData").find_map(|(at, name)| {
        let rest = html[at + name.len()..].trim_start_matches(['"', ']', '\'']);
        let rest = rest.trim_start().strip_prefix('=')?.trim_start();
        serde_json::Deserializer::from_str(rest)
            .into_iter::<Value>()
            .next()?
            .ok()
            .filter(Value::is_object)
    })
}

fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}
