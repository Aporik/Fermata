//! Lists a YouTube channel's public items and keeps each one as a metadata-only Archive item.
//!
//! A scan reads the RSS feed, then pages through the Videos, Shorts, and Live tabs. Each page is
//! saved before the next request, and nothing about the scan itself is stored. A later scan
//! starts again from the feed.

mod browse;
mod http;
mod merge;
pub mod order;
mod rss;
#[cfg(test)]
mod tests;

use crate::archive::TabOrder;
use std::collections::{HashMap, HashSet};
use std::mem;

use jiff::Timestamp;

use crate::archive::{self, Archive, ChannelId, Item, Published, Saved, SourceId};
use crate::index::Workspace;

pub use http::Http;
pub use merge::merge;

pub type TransportError = Box<dyn std::error::Error + Send + Sync>;

/// Every request a scan can make. None of them asks for one video's details or statistics.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    Rss { channel: String },
    BrowseFirst { channel: String, tab: Tab },
    BrowseNext { token: Token },
}

impl Request {
    pub fn category(&self) -> &'static str {
        match self {
            Self::Rss { .. } => "rss",
            Self::BrowseFirst { .. } => "browse-first",
            Self::BrowseNext { .. } => "browse-next",
        }
    }
}

pub use crate::archive::Tab;

impl Tab {
    fn following(self) -> Option<Self> {
        match self {
            Self::Videos => Some(Self::Shorts),
            Self::Shorts => Some(Self::Live),
            Self::Live => None,
        }
    }

    /// Selects the tab in a browse request.
    fn params(self) -> &'static str {
        match self {
            Self::Videos => "EgZ2aWRlb3PyBgQKAjoA",
            Self::Shorts => "EgZzaG9ydHPyBgUKA5oBAA%3D%3D",
            Self::Live => "EgdzdHJlYW1z8gYECgJ6AA%3D%3D",
        }
    }

    /// Ends the URL of the selected tab in a browse response.
    fn path(self) -> &'static str {
        match self {
            Self::Videos => "/videos",
            Self::Shorts => "/shorts",
            Self::Live => "/streams",
        }
    }
}

/// Continues a tab listing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Token(String);

impl Token {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Sends a request and returns the response body.
pub trait Transport {
    fn send(&mut self, request: &Request) -> Result<String, TransportError>;
}

/// One video as a listing showed it. Absent fields say nothing about the stored item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub video: SourceId,
    pub title: String,
    pub description: Option<String>,
    pub published: Option<Published>,
    /// Whole seconds.
    pub duration: Option<u32>,
    /// Canonical URLs.
    pub thumbnails: Vec<String>,
    pub seen: Timestamp,
}

#[derive(Debug, Default)]
struct Listing {
    observations: Vec<Observation>,
    next: Option<Token>,
}

/// What one response added to the Archive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub observed: usize,
    pub created: usize,
    pub updated: usize,
    /// Known by its source ID, but its record or owner is ambiguous on disk.
    pub skipped: usize,
    /// The records are saved. The next save or [`Archive::reindex`] repairs the index.
    pub index_stale: bool,
    /// The feed could not be read. The scan goes on with the tabs.
    pub feed_error: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{} request failed: {source}", request.category())]
    Transport {
        request: Request,
        source: TransportError,
    },
    #[error("unexpected {} response: {reason}", request.category())]
    Response { request: Request, reason: String },
    #[error(transparent)]
    Archive(#[from] archive::Error),
}

#[derive(Debug)]
enum State {
    Rss,
    Browse { tab: Tab, next: Option<Token> },
    Done,
}

/// Scans one YouTube channel into the Fermata channel `owner`. An error after the feed ends the
/// scan, and everything saved before it stays.
#[derive(Debug)]
pub struct Scan {
    owner: ChannelId,
    channel: String,
    state: State,
    prefix: Prefix,
}

impl Scan {
    pub fn new(owner: ChannelId, channel: &SourceId) -> Self {
        Self {
            owner,
            channel: channel.id.clone(),
            state: State::Rss,
            prefix: Prefix::default(),
        }
    }

    /// Sends the next request and saves what it listed. Returns `None` once the scan has ended.
    pub fn step(
        &mut self,
        transport: &mut impl Transport,
        archive: &mut Archive,
        workspace: &mut Workspace,
    ) -> Result<Option<Page>, Error> {
        let state = mem::replace(&mut self.state, State::Done);
        let request = match &state {
            State::Rss => Request::Rss {
                channel: self.channel.clone(),
            },
            State::Browse { tab, next: None } => Request::BrowseFirst {
                channel: self.channel.clone(),
                tab: *tab,
            },
            State::Browse {
                next: Some(token), ..
            } => Request::BrowseNext {
                token: token.clone(),
            },
            State::Done => return Ok(None),
        };
        let (listing, feed_error) = match fetch(transport, request) {
            Ok(listing) => (listing, None),
            // The feed fails often on its own, and the Videos tab lists recent uploads too.
            Err(error) if matches!(state, State::Rss) => {
                (Listing::default(), Some(error.to_string()))
            }
            Err(error) => return Err(error),
        };
        if archive
            .catalog()
            .channel_by_source(&SourceId::youtube(&self.channel))
            != Some(self.owner)
        {
            return Err(archive::Error::UnknownChannel(self.owner).into());
        }
        let mut page = Page {
            feed_error,
            ..self.save(&listing.observations, archive, workspace)?
        };

        if let State::Browse { tab, ref next } = state {
            let source = SourceId::youtube(&self.channel);
            let channel = &archive.catalog().channels[&self.owner].record;
            let current = channel
                .orders
                .iter()
                .find(|o| o.source == source && o.tab == tab)
                .map_or(&[][..], |o| o.videos.as_slice());
            if next.is_none() {
                self.prefix = Prefix {
                    original: current.to_vec(),
                    ..Prefix::default()
                };
            }
            self.prefix
                .extend(listing.observations.iter().map(|o| o.video.id.as_str()));
            let videos = self.prefix.merged();
            if videos != current {
                let saved = archive.update_channel(self.owner, workspace, |channel| {
                    if let Some(order) = channel
                        .orders
                        .iter_mut()
                        .find(|o| o.source == source && o.tab == tab)
                    {
                        order.videos = videos;
                    } else {
                        channel.orders.push(TabOrder {
                            source,
                            tab,
                            videos,
                        });
                    }
                })?;
                page.index_stale = matches!(saved, Saved::IndexStale(_));
            }
        }
        self.state = match state {
            State::Rss => State::Browse {
                tab: Tab::Videos,
                next: None,
            },
            // An empty page ends the tab even if it offers a token, so a loop cannot run forever.
            State::Browse { tab, .. } => match listing.next {
                Some(token) if !listing.observations.is_empty() => State::Browse {
                    tab,
                    next: Some(token),
                },
                _ => tab
                    .following()
                    .map_or(State::Done, |tab| State::Browse { tab, next: None }),
            },
            State::Done => State::Done,
        };
        Ok(Some(page))
    }

    fn save(
        &self,
        observations: &[Observation],
        archive: &mut Archive,
        workspace: &mut Workspace,
    ) -> Result<Page, Error> {
        let mut page = Page {
            observed: observations.len(),
            ..Page::default()
        };
        for seen in observations {
            let saved = match archive.catalog().item_by_source(&seen.video) {
                None => {
                    let item = merge(Item::new(&seen.title, Some(seen.video.clone())), seen);
                    page.created += 1;
                    archive.create_item(self.owner, &item, None, &[], workspace)?
                }
                Some(id) => match archive.catalog().items.get(&id) {
                    None => {
                        page.skipped += 1;
                        continue;
                    }
                    Some(entry) if merge(entry.record.clone(), seen) == entry.record => continue,
                    Some(_) => {
                        page.updated += 1;
                        archive.update_item(id, None, &[], workspace, |item| {
                            *item = merge(item.clone(), seen);
                        })?
                    }
                },
            };
            page.index_stale = matches!(saved, Saved::IndexStale(_));
        }
        Ok(page)
    }
}

/// Recompute against the pre-scan list so page boundaries never change anchors.
#[derive(Default, Debug)]
struct Prefix {
    original: Vec<String>,
    seen: HashSet<String>,
    observed: Vec<String>,
}

impl Prefix {
    fn extend<'a>(&mut self, ids: impl Iterator<Item = &'a str>) {
        for id in ids {
            if self.seen.insert(id.to_owned()) {
                self.observed.push(id.to_owned());
            }
        }
    }

    fn merged(&self) -> Vec<String> {
        let mut after = HashMap::<Option<&str>, Vec<String>>::new();
        let mut anchor = None;
        for id in &self.original {
            if self.seen.contains(id) {
                anchor = Some(id.as_str());
            } else {
                after.entry(anchor).or_default().push(id.clone());
            }
        }
        // A wholly new first page precedes the entire known back catalog.
        if anchor.is_none() {
            return [self.observed.as_slice(), &self.original].concat();
        }
        let mut result = after.remove(&None).unwrap_or_default();
        for id in &self.observed {
            result.push(id.clone());
            if let Some(tail) = after.remove(&Some(id.as_str())) {
                result.extend(tail);
            }
        }
        result
    }
}

fn fetch(transport: &mut impl Transport, request: Request) -> Result<Listing, Error> {
    let body = match transport.send(&request) {
        Ok(body) => body,
        Err(source) => return Err(Error::Transport { request, source }),
    };
    let seen = Timestamp::now();
    let parsed = match &request {
        Request::Rss { .. } => rss::parse(&body, seen),
        Request::BrowseFirst { tab, .. } => browse::first(&body, *tab, seen),
        Request::BrowseNext { .. } => browse::next(&body, seen),
    };
    parsed.map_err(|reason| Error::Response { request, reason })
}

/// Drops the query, which differs between requests for the same image, and the numbered host.
fn canonical_thumbnail(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    let path = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|rest| rest.split_once('/'))
        .filter(|(host, _)| {
            host.strip_prefix('i')
                .and_then(|host| host.strip_suffix(".ytimg.com"))
                .is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|(_, path)| path);
    match path {
        Some(path) => format!("https://i.ytimg.com/{path}"),
        None => url.to_owned(),
    }
}
