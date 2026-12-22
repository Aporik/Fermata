use serde_json::json;
use ureq::Agent;

use super::members::members_playlist;
use super::{Feed, NotFound, NotSignedIn, Request, Tab, Throttled, Transport, TransportError};
use crate::youtube::account::check;
use crate::youtube::http::{BROWSE, CLIENT, CLIENT_VERSION, agent};
use crate::youtube::posts::{
    self,
    http::{HttpImages, ImageError, ImageFetcher},
};

const FEED: &str = "https://www.youtube.com/feeds/videos.xml";
const WATCH: &str = "https://www.youtube.com/watch";

/// Sends requests to YouTube without an API key. Only the account's own requests send cookies,
/// which they add themselves, so the members listing never goes through here.
///
/// Uses the operating system's TLS and certificate store, so a proxy that the system trusts works.
pub struct Http {
    agent: Agent,
    images: HttpImages,
}

impl Default for Http {
    fn default() -> Self {
        Self {
            agent: agent(),
            images: HttpImages::default(),
        }
    }
}

/// Selects the tab in a browse request.
fn params(tab: Tab) -> &'static str {
    match tab {
        Tab::Videos => "EgZ2aWRlb3PyBgQKAjoA",
        Tab::Shorts => "EgZzaG9ydHPyBgUKA5oBAA%3D%3D",
        Tab::Live => "EgdzdHJlYW1z8gYECgJ6AA%3D%3D",
    }
}

impl Transport for Http {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        let response = match request {
            Request::Rss {
                channel,
                feed: Feed::Uploads,
            } => self.agent.get(FEED).query("channel_id", channel).call(),
            Request::Rss {
                channel,
                feed: Feed::Members,
            } => {
                let id = channel
                    .strip_prefix("UC")
                    .ok_or("not a YouTube channel ID")?;
                let playlist = format!("UUMO{id}");
                self.agent.get(FEED).query("playlist_id", &playlist).call()
            }
            Request::Playlist { browse_id, params } => {
                self.post(BROWSE, json!({"browseId": browse_id, "params": params}))
            }
            Request::BrowseFirst { channel, tab } => self.post(
                BROWSE,
                json!({
                    "browseId": channel, "params": params(*tab)
                }),
            ),
            Request::BrowseNext { token } => self.post(
                BROWSE,
                json!({
                    "continuation": token.as_str()
                }),
            ),
            Request::Members { channel } => {
                self.post(BROWSE, json!({ "browseId": members_playlist(channel)? }))
            }
            Request::MembersNext { .. } => return Err(NotSignedIn.into()),
            // English, and past the content warning, so the player response is the video's.
            Request::Watch { video } => (self.agent.get(WATCH))
                .query("v", video)
                .query("hl", "en")
                .query("has_verified", "1")
                .query("bpctr", "9999999999")
                .call(),
            Request::PostsFirst { channel } => self.post(
                BROWSE,
                json!({
                    "browseId": channel,
                    "params": posts::PARAMS,
                }),
            ),
            Request::PostsNext { token } => self.post(
                BROWSE,
                json!({
                    "continuation": token.as_str(),
                }),
            ),
        };
        let response = match response {
            Err(ureq::Error::StatusCode(code @ (403 | 429))) => return Err(Throttled(code).into()),
            Err(ureq::Error::StatusCode(404)) => return Err(NotFound.into()),
            response => response?,
        };
        Ok(response.into_body().read_to_string()?)
    }

    fn fetch_image(&mut self, url: &str) -> Result<Vec<u8>, ImageError> {
        self.images.fetch_bytes(url)
    }
}

impl ImageFetcher for Http {
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>, ImageError> {
        self.images.fetch_bytes(url)
    }
}

impl Http {
    pub(crate) fn post(
        &self,
        endpoint: &str,
        mut body: serde_json::Value,
    ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        body["context"] = json!({
            // Relative dates are parsed as English, so the language is fixed.
            "client": { "clientName": CLIENT, "clientVersion": CLIENT_VERSION, "hl": "en", "gl": "US",
                "timeZone": "UTC", "utcOffsetMinutes": 0 }
        });
        self.agent
            .post(endpoint)
            .content_type("application/json")
            .send(body.to_string())
    }
}

impl check::Client for Http {
    fn send(&self, request: check::Request) -> Option<(u16, String)> {
        let mut builder = self
            .agent
            .post(request.url)
            .config()
            .http_status_as_error(false)
            .build()
            .content_type("application/json");
        for (name, value) in request.headers {
            builder = builder.header(name, value);
        }
        let mut response = builder.send(request.body).ok()?;
        let status = response.status().as_u16();
        Some((status, response.body_mut().read_to_string().ok()?))
    }
}
