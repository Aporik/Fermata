//! YouTube responses made up for the catalog scan, which is the only public way to record
//! discoveries and to save a listed page as the app does.

use fermata_core::archive::{Archive, ChannelId, SourceId};
use fermata_core::index::Workspace;
use fermata_core::youtube::catalog::{
    FetchedStep, Page, Request, Scan, ScanMode, Transport, TransportError,
};
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::Result;

/// Answers every request with the same body.
pub struct Answer(pub String);

impl Transport for Answer {
    fn send(&mut self, _: &Request) -> std::result::Result<String, TransportError> {
        Ok(self.0.clone())
    }
}

/// Fails every request, for code that must send none.
pub struct Offline;

impl Transport for Offline {
    fn send(&mut self, request: &Request) -> std::result::Result<String, TransportError> {
        Err(format!("unexpected {} request", request.category()).into())
    }
}

/// The first page of `mode`'s listing as if read at `seen`, ready to save.
pub fn fetch(
    archive: &Archive,
    (owner, source): (ChannelId, &SourceId),
    mode: ScanMode,
    body: String,
    seen: Timestamp,
) -> Result<FetchedStep> {
    let step = Scan::with_mode(owner, source, mode)
        .without_feeds()
        .prepare(archive)?
        .ok_or("the scan has ended")?;
    Ok(step.fetch_at(&mut Answer(body), seen)?)
}

/// Saves that page.
pub fn list(
    archive: &mut Archive,
    workspace: &mut Workspace,
    channel: (ChannelId, &SourceId),
    mode: ScanMode,
    body: String,
    seen: Timestamp,
) -> Result<Page> {
    let fetched = fetch(archive, channel, mode, body, seen)?;
    Ok(fetched.commit(archive, workspace)?.0)
}

/// An upload feed of videos, each with its ID, title and publication time.
pub fn feed<'a>(videos: impl IntoIterator<Item = (&'a str, &'a str, Timestamp)>) -> String {
    let entries: String = (videos.into_iter())
        .map(|(id, title, at)| {
            format!(
                "<entry><yt:videoId>{id}</yt:videoId><title>{title}</title>\
                 <published>{at}</published></entry>"
            )
        })
        .collect();
    format!(
        "<feed xmlns=\"http://www.w3.org/2005/Atom\" \
         xmlns:yt=\"http://www.youtube.com/xml/schemas/2015\">{entries}</feed>"
    )
}

/// The first page of the tab whose URL ends in `path`, without a next page.
pub fn tab(path: &str, videos: Vec<Value>) -> String {
    let contents: Vec<Value> = (videos.into_iter())
        .map(|video| json!({"richItemRenderer": {"content": {"lockupViewModel": video}}}))
        .collect();
    json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {
        "selected": true,
        "endpoint": {"commandMetadata": {"webCommandMetadata": {"url": format!("/@bench{path}")}}},
        "content": {"richGridRenderer": {"contents": contents}},
    }}]}}})
    .to_string()
}

/// One video of a tab. `badge` is its length, `LIVE` or `Upcoming`, and `date` the text beside its
/// views.
pub fn video(id: &str, title: &str, badge: &str, date: &str) -> Value {
    json!({
        "contentId": id,
        "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
        "contentImage": {"thumbnailViewModel": {
            "image": {"sources": [{"url": format!("https://i.ytimg.com/vi/{id}/hq720.jpg")}]},
            "overlays": [{"thumbnailBottomOverlayViewModel": {"badges": [
                {"thumbnailBadgeViewModel": {"text": badge}}
            ]}}],
        }},
        "metadata": {"lockupMetadataViewModel": {
            "title": {"content": title},
            "metadata": {"contentMetadataViewModel": {"metadataRows": [{"metadataParts": [
                {"text": {"content": "1.2K views"}},
                {"text": {"content": date}},
            ]}]}},
        }},
    })
}
