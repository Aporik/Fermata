use std::collections::HashSet;

use super::url::{ChannelInput, is_address, is_channel_id, parse_channel_input};
use crate::archive::SourceId;
use crate::youtube::catalog::{Http, TransportError};
use serde_json::{Value, json};

/// How many channels a name search returns.
const FOUND: usize = 10;
/// Limits a search to channels.
const CHANNELS_ONLY: &str = "EgIQAg%3D%3D";

#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error("Enter a YouTube channel URL, handle, ID or name")]
    InvalidInput,
    #[error("YouTube channel not found")]
    NotFound,
    #[error("Unexpected YouTube channel response")]
    InvalidResponse,
    #[error("YouTube request failed: {0}")]
    Transport(#[from] TransportError),
}

#[derive(Debug, PartialEq, Eq)]
pub struct ResolvedChannel {
    pub source: SourceId,
    pub name: String,
    pub handle: Option<String>,
    pub avatar_url: Option<String>,
    /// Rounded, as YouTube shows it.
    pub subscribers: Option<u32>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LookupRequest {
    ResolveUrl { url: String },
    ChannelMetadata { channel_id: String },
    Search { query: String, channels_only: bool },
}

pub trait LookupTransport {
    fn send(&mut self, request: &LookupRequest) -> Result<String, LookupError>;
}

#[derive(Default)]
pub struct HttpLookup(Http);

impl LookupTransport for HttpLookup {
    fn send(&mut self, request: &LookupRequest) -> Result<String, LookupError> {
        let (endpoint, body) = match request {
            LookupRequest::ResolveUrl { url } => (
                "https://www.youtube.com/youtubei/v1/navigation/resolve_url?prettyPrint=false",
                json!({"url":url}),
            ),
            LookupRequest::ChannelMetadata { channel_id } => (
                "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false",
                json!({"browseId":channel_id}),
            ),
            LookupRequest::Search {
                query,
                channels_only,
            } => (
                "https://www.youtube.com/youtubei/v1/search?prettyPrint=false",
                if *channels_only {
                    json!({"query":query,"params":CHANNELS_ONLY})
                } else {
                    json!({"query":query})
                },
            ),
        };
        self.0
            .post(endpoint, body)
            .and_then(|response| response.into_body().read_to_string())
            .map_err(|err| match err {
                ureq::Error::StatusCode(404) => LookupError::NotFound,
                other => LookupError::Transport(other.into()),
            })
    }
}

fn response(body: &str) -> Result<Value, LookupError> {
    let value: Value = serde_json::from_str(body).map_err(|_| LookupError::InvalidResponse)?;
    if value["error"]["code"] == 404 {
        return Err(LookupError::NotFound);
    }
    Ok(value)
}

fn resolved_id(body: &str) -> Result<String, LookupError> {
    let value = response(body)?;
    let endpoint = &value["endpoint"];
    if endpoint["commandMetadata"]["webCommandMetadata"]["webPageType"] != "WEB_PAGE_TYPE_CHANNEL" {
        return Err(LookupError::NotFound);
    }
    endpoint["browseEndpoint"]["browseId"]
        .as_str()
        .filter(|id| is_channel_id(id))
        .map(str::to_owned)
        .ok_or(LookupError::InvalidResponse)
}

fn metadata(body: &str, id: &str) -> Result<ResolvedChannel, LookupError> {
    let value = response(body)?;
    let channel = &value["metadata"]["channelMetadataRenderer"];
    if channel["externalId"] != id {
        return Err(LookupError::InvalidResponse);
    }
    let name = channel["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(LookupError::InvalidResponse)?;
    let handle = channel["vanityChannelUrl"]
        .as_str()
        .and_then(|url| url.trim_end_matches('/').rsplit('/').next())
        .filter(|s| s.starts_with('@') && s.len() > 1)
        .map(str::to_owned);
    let avatar_url = channel["avatar"]["thumbnails"]
        .as_array()
        .and_then(|images| images.iter().rev().find_map(|v| v["url"].as_str()))
        .map(str::to_owned);
    let header = &value["header"]["pageHeaderRenderer"]["content"]["pageHeaderViewModel"];
    let subscribers = header["metadata"]["contentMetadataViewModel"]["metadataRows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["metadataParts"].as_array())
        .flatten()
        .find_map(|part| subscribers(part["text"]["content"].as_str()?));
    Ok(ResolvedChannel {
        source: SourceId::youtube(id),
        name: name.into(),
        handle,
        avatar_url,
        subscribers,
    })
}

/// The count in `1.2M subscribers`.
fn subscribers(text: &str) -> Option<u32> {
    let count = text
        .strip_suffix(" subscribers")
        .or_else(|| text.strip_suffix(" subscriber"))?;
    let (digits, zeros) = match count.as_bytes().last()? {
        b'K' => (&count[..count.len() - 1], 3),
        b'M' => (&count[..count.len() - 1], 6),
        b'B' => (&count[..count.len() - 1], 9),
        _ => (count, 0),
    };
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let digits = format!("{}{part:0<zeros$}", whole.replace(',', ""));
    (part.len() <= zeros).then(|| digits.parse().ok())?
}

/// The text of a `simpleText` or of its `runs`.
fn text(value: &Value) -> Option<String> {
    let text = match value["simpleText"].as_str() {
        Some(text) => text.to_owned(),
        None => (value["runs"].as_array()?.iter())
            .filter_map(|run| run["text"].as_str())
            .collect(),
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Every `channelRenderer` anywhere in a search response, in listed order.
fn listed<'a>(value: &'a Value, found: &mut Vec<&'a Value>) {
    match value {
        Value::Array(list) => list.iter().for_each(|value| listed(value, found)),
        Value::Object(fields) => {
            for (key, value) in fields {
                if key == "channelRenderer" {
                    found.push(value);
                } else {
                    listed(value, found);
                }
            }
        }
        _ => {}
    }
}

fn candidates(body: &str) -> Result<Vec<ResolvedChannel>, LookupError> {
    let value = response(body)?;
    if !value["contents"].is_object() {
        return Err(LookupError::InvalidResponse);
    }
    let mut found = Vec::new();
    listed(&value["contents"], &mut found);
    Ok(found
        .into_iter()
        .filter_map(|channel| {
            let id = channel["channelId"]
                .as_str()
                .filter(|id| is_channel_id(id))?;
            // YouTube shows the handle in the field of the subscriber count, and the count in the
            // field of the video count.
            let lines: Vec<String> = ["subscriberCountText", "videoCountText"]
                .iter()
                .filter_map(|key| text(&channel[*key]))
                .collect();
            let avatar_url = channel["thumbnail"]["thumbnails"]
                .as_array()
                .and_then(|images| images.last()?["url"].as_str())
                .map(|url| match url.strip_prefix("//") {
                    Some(rest) => format!("https://{rest}"),
                    None => url.to_owned(),
                });
            Some(ResolvedChannel {
                source: SourceId::youtube(id),
                name: text(&channel["title"])?,
                handle: lines
                    .iter()
                    .find(|line| line.starts_with('@') && !line.contains(char::is_whitespace))
                    .cloned(),
                avatar_url,
                subscribers: lines.iter().find_map(|line| subscribers(line)),
            })
        })
        .collect())
}

/// The channels a name search finds. A search of everything puts the channel that best fits the
/// name on top, which the search limited to channels can miss, so its channels come first.
fn search(
    query: &str,
    transport: &mut impl LookupTransport,
) -> Result<Vec<ResolvedChannel>, LookupError> {
    let mut send = |channels_only| {
        let request = LookupRequest::Search {
            query: query.to_owned(),
            channels_only,
        };
        candidates(&transport.send(&request)?)
    };
    let channels = send(true)?;
    // Without it the other search still answers.
    let mut found = send(false).unwrap_or_default();
    found.extend(channels);
    let mut seen = HashSet::new();
    found.retain(|channel| seen.insert(channel.source.id.clone()));
    found.truncate(FOUND);
    Ok(found)
}

/// The channels that `input` stands for: the one at an address, handle or ID, or the ones a search
/// for it as a name finds. Empty when YouTube has none.
pub fn find_channels(
    input: &str,
    transport: &mut impl LookupTransport,
) -> Result<Vec<ResolvedChannel>, LookupError> {
    let input = input.trim();
    let found = match parse_channel_input(input) {
        Err(LookupError::InvalidInput) if !input.is_empty() && !is_address(input) => {
            return search(input, transport);
        }
        Err(error) => return Err(error),
        Ok(channel) => resolve_channel(channel, transport),
    };
    match found {
        Ok(channel) => Ok(vec![channel]),
        Err(LookupError::NotFound) => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn resolve_channel(
    channel: ChannelInput,
    transport: &mut impl LookupTransport,
) -> Result<ResolvedChannel, LookupError> {
    let channel_id = match channel {
        ChannelInput::Id(id) => id,
        ChannelInput::Url(url) => {
            resolved_id(&transport.send(&LookupRequest::ResolveUrl { url })?)?
        }
    };
    let body = transport.send(&LookupRequest::ChannelMetadata {
        channel_id: channel_id.clone(),
    })?;
    metadata(&body, &channel_id)
}
