//! Reads the watch page, replay and live chat responses, and popout chat pages.

use serde_json::Value;

/// One page of a replay in one view.
#[derive(Debug)]
pub(super) struct Page {
    /// `liveChatContinuation.actions`, exactly as served.
    pub actions: Vec<Value>,
    /// The next page's token. `None` on the last page.
    pub next: Option<String>,
    /// The token that serves the page around any player position.
    pub seek: Option<String>,
    /// The view menu, empty when the page has no header.
    pub views: Vec<View>,
}

#[derive(Debug)]
pub(super) struct View {
    pub title: String,
    pub selected: bool,
    pub continuation: String,
}

/// What a watch page says about the video's chat.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Chat {
    /// The token that opens the replay in its Top chat view.
    Replay(String),
    /// The video is live or about to be, and has chat.
    Live,
    /// No replay now: the video never had chat, or is still processing.
    None,
    /// YouTube shows a message in place of chat, such as "Live chat replay was turned off for
    /// this video."
    Off,
    /// The viewer cannot watch the video, because it is members-only or age-restricted.
    SignInRequired,
}

#[derive(Debug)]
pub(super) struct Watch {
    pub chat: Chat,
    /// YouTube served the page to no account.
    pub logged_out: bool,
}

pub(super) fn watch(html: &str) -> Result<Watch, String> {
    let data = assigned(html, "ytInitialData").ok_or("the watch page has no ytInitialData")?;
    let player = assigned(html, "ytInitialPlayerResponse");
    let logged_out = [player.as_ref(), Some(&data)]
        .into_iter()
        .flatten()
        .any(|value| {
            value.pointer("/responseContext/mainAppWebResponseContext/loggedOut")
                == Some(&Value::Bool(true))
        });
    let status = player
        .as_ref()
        .and_then(|player| player.get("playabilityStatus"));
    let chat = match status {
        Some(status) if needs_sign_in(status) => Chat::SignInRequired,
        // A page that will not play says chat was turned off whether or not it was.
        Some(status) if status.get("status").and_then(Value::as_str) != Some("OK") => {
            match conversation(&data) {
                Ok(Chat::Live) => Chat::Live,
                _ => Chat::None,
            }
        }
        _ => conversation(&data)?,
    };
    Ok(Watch { chat, logged_out })
}

fn conversation(data: &Value) -> Result<Chat, String> {
    let bar = data.pointer("/contents/twoColumnWatchNextResults/conversationBar");
    if bar.is_some_and(|bar| bar.get("conversationBarRenderer").is_some()) {
        return Ok(Chat::Off);
    }
    let Some(chat) = bar.and_then(|bar| bar.get("liveChatRenderer")) else {
        return Ok(Chat::None);
    };
    if chat.get("isReplay") != Some(&Value::Bool(true)) {
        return Ok(Chat::Live);
    }
    array(chat.get("continuations"))
        .iter()
        .find_map(|continuation| {
            continuation
                .pointer("/reloadContinuationData/continuation")
                .and_then(Value::as_str)
        })
        .map(|token| Chat::Replay(token.to_owned()))
        .ok_or_else(|| "the replay chat has no continuation".to_owned())
}

/// Whether the player refuses this viewer a members-only or age-restricted video. A members-only
/// video offers its membership in place of the player in every language. An age gate is read
/// from the English reason that a signed-out page gives.
pub(super) fn needs_sign_in(status: &Value) -> bool {
    if status.get("status").and_then(Value::as_str) == Some("OK") {
        return false;
    }
    status
        .pointer("/errorScreen/playerLegacyDesktopYpcOfferRenderer")
        .is_some()
        || status.get("desktopLegacyAgeGateReason").is_some()
        || status
            .get("reason")
            .and_then(Value::as_str)
            .is_some_and(|reason| reason.to_lowercase().contains("confirm your age"))
}

/// A `get_live_chat_replay` response.
pub(super) fn replay(body: &str) -> Result<Page, String> {
    page(serde_json::from_str(body).map_err(|error| error.to_string())?)
}

/// A `get_live_chat_replay` response to a request sent signed in when `signed_in`, which is
/// `None` when it came back signed out.
pub(super) fn replay_as(body: &str, signed_in: bool) -> Result<Option<Page>, String> {
    let data: Value = serde_json::from_str(body).map_err(|error| error.to_string())?;
    if signed_in && logged_out(&data) {
        return Ok(None);
    }
    page(data).map(Some)
}

/// A popout chat page, whose `ytInitialData` has the same shape as a replay response.
pub(super) fn popout(html: &str) -> Result<Page, String> {
    page(assigned(html, "ytInitialData").ok_or("the popout page has no ytInitialData")?)
}

fn page(mut data: Value) -> Result<Page, String> {
    let chat = data
        .pointer_mut("/continuationContents/liveChatContinuation")
        .ok_or("the response has no liveChatContinuation")?;
    let actions = match chat.get_mut("actions").map(Value::take) {
        Some(Value::Array(actions)) => actions,
        _ => Vec::new(),
    };
    let token = |kind: &str| {
        (array(chat.get("continuations")).iter())
            .find_map(|continuation| continuation.get(kind)?.get("continuation")?.as_str())
            .map(str::to_owned)
    };
    Ok(Page {
        actions,
        next: token("liveChatReplayContinuationData"),
        seek: token("playerSeekContinuationData"),
        views: views(chat),
    })
}

fn views(chat: &Value) -> Vec<View> {
    array(chat.pointer(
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
    .collect()
}

/// One response of a chat that is still live.
#[derive(Debug)]
pub(super) struct Live {
    /// `actions`, exactly as served.
    pub actions: Vec<Value>,
    /// The token of the next request.
    pub next: Option<String>,
    /// How long YouTube asks the next request to wait.
    pub timeout_ms: Option<u64>,
    /// The view menu, empty when the response has no header.
    pub views: Vec<View>,
    /// YouTube served the response to no account.
    pub logged_out: bool,
}

impl Live {
    /// Whether this answers the token of `view`. A response without a menu cannot say, but one with
    /// a menu must select the view.
    pub fn opened(&self, view: &View) -> bool {
        self.views.is_empty() || shows(&self.views, &view.title)
    }
}

/// A popout chat page of a live stream, or `None` when it shows no chat.
pub(super) fn live_popout(html: &str) -> Result<Option<Live>, String> {
    let mut data =
        assigned(html, "ytInitialData").ok_or("the live chat page has no ytInitialData")?;
    let logged_out = logged_out(&data);
    Ok(data
        .pointer_mut("/contents/liveChatRenderer")
        .map(|chat| live_chat(chat, logged_out)))
}

/// A `get_live_chat` response.
pub(super) fn live(body: &str) -> Result<Live, String> {
    let mut data: Value = serde_json::from_str(body).map_err(|error| error.to_string())?;
    let logged_out = logged_out(&data);
    data.pointer_mut("/continuationContents/liveChatContinuation")
        .map(|chat| live_chat(chat, logged_out))
        .ok_or_else(|| "the response has no liveChatContinuation".to_owned())
}

fn logged_out(data: &Value) -> bool {
    data.pointer("/responseContext/mainAppWebResponseContext/loggedOut") == Some(&Value::Bool(true))
}

fn live_chat(chat: &mut Value, logged_out: bool) -> Live {
    let actions = match chat.get_mut("actions").map(Value::take) {
        Some(Value::Array(actions)) => actions,
        _ => Vec::new(),
    };
    let next = array(chat.get("continuations"))
        .iter()
        .find_map(|continuation| {
            [
                "invalidationContinuationData",
                "timedContinuationData",
                "reloadContinuationData",
            ]
            .iter()
            .find_map(|kind| continuation.get(kind))
        });
    Live {
        actions,
        next: next
            .and_then(|next| next.get("continuation")?.as_str())
            .map(str::to_owned),
        timeout_ms: next.and_then(|next| next.get("timeoutMs")?.as_u64()),
        views: views(chat),
        logged_out,
    }
}

/// The full view in the menu of a page that shows Top chat: the other of exactly two views. A
/// signed-in page names its views in the account's language, so the selection decides, not the
/// titles.
pub(super) fn other_view(views: &[View]) -> Option<&View> {
    let [first, second] = views else {
        return None;
    };
    if first.selected == second.selected {
        return None;
    }
    let other = if first.selected { second } else { first };
    (other.title != TOP_CHAT && other.title != LIVE_TOP_CHAT).then_some(other)
}

/// Whether a menu selects the view named `title`.
pub(super) fn shows(views: &[View], title: &str) -> bool {
    views
        .iter()
        .any(|view| view.selected && view.title == title)
}

const TOP_CHAT: &str = "Top chat replay";
const LIVE_TOP_CHAT: &str = "Top chat";

/// The first JSON object that a page assigns to `name`, such as `ytInitialPlayerResponse`.
pub(crate) fn assigned(html: &str, name: &str) -> Option<Value> {
    html.match_indices(name).find_map(|(at, found)| {
        let rest = html[at + found.len()..].trim_start_matches(['"', ']', '\'']);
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
