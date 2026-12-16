use super::url::{ChannelInput, is_channel_id, parse_channel_input};
use crate::archive::SourceId;
use crate::youtube::catalog::{Http, TransportError};
use serde_json::{Value, json};

#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error("Enter a YouTube channel URL, handle or channel ID")]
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
}

#[derive(Debug, PartialEq, Eq)]
pub enum LookupRequest {
    ResolveUrl { url: String },
    ChannelMetadata { channel_id: String },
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
    Ok(ResolvedChannel {
        source: SourceId::youtube(id),
        name: name.into(),
        handle,
        avatar_url,
    })
}

pub fn resolve_channel(
    input: &str,
    transport: &mut impl LookupTransport,
) -> Result<ResolvedChannel, LookupError> {
    let channel_id = match parse_channel_input(input)? {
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
