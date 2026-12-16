//! Lists a YouTube channel's public items and keeps each one as a metadata-only Archive item.
//!
//! A scan reads the RSS feed, then pages through the Videos, Shorts, and Live tabs. Each page is
//! saved before the next request, and nothing about the scan itself is stored. A later scan
//! starts again from the feed.

mod browse;
mod http;
mod merge;
mod rss;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::mem;

use jiff::Timestamp;

use crate::archive::{self, Archive, ChannelId, Item, Published, Saved, SourceId};
use crate::index::Workspace;

pub use http::Http;
use merge::merge;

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
pub(crate) struct Observation {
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
    BrowseFirst {
        tab: Tab,
    },
    BrowseNext {
        tab: Tab,
        token: Token,
        prefix: Prefix,
        seen_tokens: HashSet<String>,
    },
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanMode {
    Full,
    Recent,
}

#[derive(Debug)]
pub struct PreparedStep {
    owner: ChannelId,
    source: SourceId,
    mode: ScanMode,
    state: State,
    request: Request,
}

impl PreparedStep {
    pub fn request(&self) -> &Request {
        &self.request
    }
    pub fn tab(&self) -> Option<Tab> {
        match self.state {
            State::BrowseFirst { tab } | State::BrowseNext { tab, .. } => Some(tab),
            State::Rss | State::Done => None,
        }
    }
}

#[derive(Debug)]
pub struct FetchedStep {
    prepared: PreparedStep,
    listing: Listing,
    feed_error: Option<String>,
}

pub fn fetch_prepared(
    transport: &mut impl Transport,
    prepared: PreparedStep,
) -> Result<FetchedStep, Error> {
    let (listing, feed_error) = match fetch(transport, &prepared.request) {
        Ok(listing) => (listing, None),
        // The feed fails often on its own, and the Videos tab lists recent uploads too.
        Err(error) if matches!(prepared.state, State::Rss) => {
            (Listing::default(), Some(error.to_string()))
        }
        Err(error) => return Err(error),
    };

    Ok(FetchedStep {
        prepared,
        listing,
        feed_error,
    })
}

/// Scans one YouTube channel into the Fermata channel `owner`. An error after the feed ends the
/// scan, and everything saved before it stays.
#[derive(Debug)]
pub struct Scan {
    mode: ScanMode,
    owner: ChannelId,
    source: SourceId,
    state: State,
}

impl Scan {
    pub fn new(owner: ChannelId, channel: &SourceId) -> Self {
        Self::with_mode(owner, channel, ScanMode::Full)
    }

    pub fn owner(&self) -> ChannelId {
        self.owner
    }

    pub fn source(&self) -> &SourceId {
        &self.source
    }

    pub fn mode(&self) -> ScanMode {
        self.mode
    }

    pub fn is_done(&self) -> bool {
        matches!(self.state, State::Done)
    }

    pub fn with_mode(owner: ChannelId, channel: &SourceId, mode: ScanMode) -> Self {
        Self {
            mode,
            owner,
            source: channel.clone(),
            state: State::Rss,
        }
    }

    /// Sends the next request and saves what it listed. Returns `None` once the scan has ended.
    pub fn step(
        &mut self,
        transport: &mut impl Transport,
        archive: &mut Archive,
        workspace: &mut Workspace,
    ) -> Result<Option<Page>, Error> {
        let Some(prepared) = self.prepare(archive)? else {
            return Ok(None);
        };
        let fetched = fetch_prepared(transport, prepared)?;
        self.commit(fetched, archive, workspace).map(Some)
    }

    fn channel<'a>(&self, archive: &'a Archive) -> Result<&'a archive::ChannelEntry, Error> {
        let catalog = archive.catalog();
        let channel = catalog
            .channels
            .get(&self.owner)
            .filter(|entry| entry.record.sources().contains(&self.source))
            .filter(|_| catalog.channel_by_source(&self.source) == Some(self.owner))
            .ok_or(archive::Error::UnknownChannel(self.owner))?;
        Ok(channel)
    }

    /// Transfers the scan state to the request. Only a successful commit resumes the scan.
    pub fn prepare(&mut self, archive: &Archive) -> Result<Option<PreparedStep>, Error> {
        let state = mem::replace(&mut self.state, State::Done);
        let request = match &state {
            State::Rss => Request::Rss {
                channel: self.source.id.clone(),
            },
            State::BrowseFirst { tab } => Request::BrowseFirst {
                channel: self.source.id.clone(),
                tab: *tab,
            },
            State::BrowseNext { token, .. } => Request::BrowseNext {
                token: token.clone(),
            },
            State::Done => return Ok(None),
        };
        self.channel(archive)?;
        Ok(Some(PreparedStep {
            owner: self.owner,
            source: self.source.clone(),
            mode: self.mode,
            state,
            request,
        }))
    }

    pub fn fetch_prepared(
        transport: &mut impl Transport,
        prepared: PreparedStep,
    ) -> Result<FetchedStep, Error> {
        fetch_prepared(transport, prepared)
    }

    pub fn commit(
        &mut self,
        fetched: FetchedStep,
        archive: &mut Archive,
        workspace: &mut Workspace,
    ) -> Result<Page, Error> {
        let FetchedStep {
            prepared,
            listing,
            feed_error,
        } = fetched;
        let PreparedStep {
            owner,
            source,
            mode,
            state,
            request,
        } = prepared;
        if owner != self.owner || source != self.source || mode != self.mode || !self.is_done() {
            return Err(Error::Response {
                request,
                reason: "step belongs to a different scan".into(),
            });
        }
        let channel = self.channel(archive)?;
        let (tab, mut prefix, mut seen_tokens) = match state {
            State::Rss => {
                let mut page = self.save(&listing.observations, archive, workspace)?;
                page.feed_error = feed_error;
                self.state = State::BrowseFirst { tab: Tab::Videos };
                return Ok(page);
            }
            State::BrowseFirst { tab } => (
                tab,
                Prefix {
                    original: channel.record.order(&self.source, tab).to_vec(),
                    ..Prefix::default()
                },
                HashSet::new(),
            ),
            State::BrowseNext {
                tab,
                prefix,
                seen_tokens,
                ..
            } => (tab, prefix, seen_tokens),
            State::Done => unreachable!(),
        };
        prefix.extend(listing.observations.iter().map(|o| o.video.id.as_str()));
        let mut listing = listing;
        if self.mode == ScanMode::Recent
            && (prefix.original.is_empty()
                || prefix.original.iter().any(|id| prefix.seen.contains(id)))
        {
            listing.next = None;
        }
        if let Some(token) = &listing.next
            && !seen_tokens.insert(token.0.clone())
        {
            return Err(Error::Response {
                request,
                reason: "repeated continuation token".into(),
            });
        }
        let videos = prefix.merged();
        let changed = videos != channel.record.order(&self.source, tab);
        let mut page = self.save(&listing.observations, archive, workspace)?;
        if changed {
            let saved = archive.update_channel(self.owner, workspace, |channel| {
                channel.set_order(self.source.clone(), tab, videos);
            })?;
            page.index_stale = matches!(saved, Saved::IndexStale(_));
        }
        self.state = match listing.next {
            Some(token) if !listing.observations.is_empty() => State::BrowseNext {
                tab,
                token,
                prefix,
                seen_tokens,
            },
            _ => browse::following(tab).map_or(State::Done, |tab| State::BrowseFirst { tab }),
        };
        Ok(page)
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
                    let mut item = Item::new("", Some(seen.video.clone()));
                    merge(&mut item, seen);
                    page.created += 1;
                    archive.create_item(self.owner, &item, None, &[], workspace)?
                }
                Some(id) => match archive.catalog().items.get(&id) {
                    None => {
                        page.skipped += 1;
                        continue;
                    }
                    Some(entry) => {
                        let mut candidate = entry.record.clone();
                        merge(&mut candidate, seen);
                        if candidate == entry.record {
                            continue;
                        }
                        page.updated += 1;
                        archive.update_item(id, None, &[], workspace, |item| merge(item, seen))?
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
        let first = self.original.iter().find(|id| self.seen.contains(*id));
        let mut result = Vec::new();
        for id in &self.observed {
            if Some(id) == first {
                result.extend(after.remove(&None).unwrap_or_default());
            }
            result.push(id.clone());
            if let Some(tail) = after.remove(&Some(id.as_str())) {
                result.extend(tail);
            }
        }
        result
    }
}

fn fetch(transport: &mut impl Transport, request: &Request) -> Result<Listing, Error> {
    let body = match transport.send(request) {
        Ok(body) => body,
        Err(source) => {
            return Err(Error::Transport {
                request: request.clone(),
                source,
            });
        }
    };
    let seen = Timestamp::now();
    let parsed = match request {
        Request::Rss { .. } => rss::parse(&body, seen),
        Request::BrowseFirst { tab, .. } => browse::first(&body, *tab, seen),
        Request::BrowseNext { .. } => browse::next(&body, seen),
    };
    parsed.map_err(|reason| Error::Response {
        request: request.clone(),
        reason,
    })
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
