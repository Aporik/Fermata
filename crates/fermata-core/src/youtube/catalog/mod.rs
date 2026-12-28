//! Lists a YouTube channel's items and keeps each one as a metadata-only Archive item.
//!
//! A scan reads the public and members RSS feeds, then pages through the Videos, Shorts, and Live
//! tabs. It ends with the newest members-only uploads, which the tabs can leave out. Each page is
//! saved before the next request, and nothing about the scan itself is stored. A later scan starts
//! again from the feeds. The signed-in [`members`] listing pages through every members-only upload.

pub(crate) mod browse;
mod http;
pub mod members;
mod merge;
pub(super) mod playlist;
mod rss;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::mem;

use jiff::Timestamp;

use crate::archive::{self, Archive, Batch, ChannelId, Item, ItemId, Published, SourceId};
use crate::discovery::{self, Recorded, Sighting};
use crate::index::{self, Seen, SourceName, Workspace};

pub use http::Http;
use merge::merge;

pub type TransportError = Box<dyn std::error::Error + Send + Sync>;

/// Every request a scan can make. None of them asks for one video's details or statistics.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    Rss {
        channel: String,
        feed: Feed,
    },
    Playlist {
        browse_id: String,
        params: String,
    },
    BrowseFirst {
        channel: String,
        tab: Tab,
    },
    BrowseNext {
        token: Token,
    },
    /// The first page of the playlist `VLUUMO<id without UC>`.
    Members {
        channel: String,
    },
    /// The next page of that playlist, signed in.
    MembersNext {
        token: Token,
    },
    /// A video's watch page, read for promotion after its stream ended.
    Watch {
        video: String,
    },
    /// The first page of a channel's Posts tab, anonymous.
    PostsFirst {
        channel: String,
    },
    /// A continuation page of a channel's Posts tab, anonymous.
    PostsNext {
        token: String,
    },
}

impl Request {
    pub fn category(&self) -> &'static str {
        match self {
            Self::Rss {
                feed: Feed::Uploads,
                ..
            } => "rss",
            Self::Rss {
                feed: Feed::Members,
                ..
            } => "rss_members",
            Self::Playlist { .. } => "playlist",
            Self::BrowseFirst { .. } => "browse-first",
            Self::BrowseNext { .. } => "browse-next",
            Self::Members { .. } | Self::MembersNext { .. } => "members_scan",
            Self::Watch { .. } => "watch",
            Self::PostsFirst { .. } => "posts-first",
            Self::PostsNext { .. } => "posts-next",
        }
    }
}

pub use crate::archive::Tab;

/// One of a channel's two RSS feeds. Both are read anonymously and list about 15 newest items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feed {
    /// Public uploads, `channel_id=UC…`.
    Uploads,
    /// Members-only uploads, `playlist_id=UUMO…`. YouTube answers HTTP 404 for a channel without
    /// a membership program.
    Members,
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

    /// Fetches raw bytes of a post image URL at original size (`=s0`).
    fn fetch_image(
        &mut self,
        url: &str,
    ) -> Result<Vec<u8>, crate::youtube::posts::http::ImageError> {
        Err(crate::youtube::posts::http::ImageError::Unsupported(
            url.to_owned(),
        ))
    }
}

impl<T: Transport + ?Sized> Transport for Box<T> {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        (**self).send(request)
    }

    fn fetch_image(
        &mut self,
        url: &str,
    ) -> Result<Vec<u8>, crate::youtube::posts::http::ImageError> {
        (**self).fetch_image(url)
    }
}

/// One video as a listing showed it. Absent fields say nothing about the stored item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Observation {
    pub video: SourceId,
    pub title: String,
    /// Whether `title` is the creator's own. Tabs and playlists, read in English, show a title
    /// translation instead when the creator set one, and the feed shows the original.
    pub original_title: bool,
    pub description: Option<String>,
    pub published: Option<Published>,
    /// Whole seconds.
    pub duration: Option<u32>,
    /// Canonical URLs.
    pub thumbnails: Vec<String>,
    /// Set only by a listing that shows broadcast state.
    pub broadcast: Option<Broadcast>,
    pub marks: Seen,
    pub seen: Timestamp,
}

/// A stream that has not ended, as a tab listing showed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Broadcast {
    Live,
    Upcoming { scheduled: Option<Timestamp> },
}

#[derive(Debug, Default)]
struct Listing {
    observations: Vec<Observation>,
    /// Playlist entries listed without a title, as private and deleted videos are. Nothing can
    /// save them, but they count toward the page and the playlist's total.
    unavailable: usize,
    next: Option<Token>,
    /// How many videos a playlist's first page says it holds.
    total: Option<usize>,
    /// The playlist showed only an error alert, as to an account that is not a member.
    absent: bool,
    /// What YouTube calls the channel, on the first page of a tab.
    name: Option<SourceName>,
    /// The channel's profile image, on the first page of a tab.
    avatar: Option<String>,
}

/// What one response added to the Archive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub observed: usize,
    pub created: usize,
    pub updated: usize,
    /// Known by its source ID, but its record or owner is ambiguous on disk.
    pub skipped: usize,
    /// Why a feed or the members listing that only adds to the tabs could not be read. The scan
    /// goes on without it.
    pub skipped_error: Option<String>,
    /// Video IDs in the order the response listed them.
    pub videos: Vec<String>,
    /// Items that this response made [`New`](crate::discovery::Class::New), in listed order.
    pub new: Vec<ItemId>,
    /// Those of `new` that may be empty waiting rooms, since only a feed listed them.
    pub unsure: Vec<ItemId>,
    /// Items of a subscription that this response listed first, or whose class or broadcast
    /// state it changed, in listed order.
    pub sightings: Vec<Sighted>,
    /// The feed this response was.
    pub feed: Option<Feed>,
    /// The response was a tab, which alone shows broadcast state.
    pub tab: bool,
    /// The members feed answered HTTP 404, as it does for a channel without a membership program,
    /// or the members listing found no playlist that the account can see.
    pub absent: bool,
    /// Where YouTube serves the channel's profile image, on the first page of a tab.
    pub avatar: Option<String>,
}

/// One item that a response listed for the first time, or whose class or broadcast state changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sighted {
    pub item: ItemId,
    /// The stored title, which a translated listing title does not replace.
    pub title: String,
    pub published: Option<Published>,
    pub recorded: Recorded,
}

/// YouTube refused a request with HTTP 429 or 403, which a bot check also answers. A signed-in
/// request whose bot check came with HTTP 200 holds 200.
#[derive(Debug, thiserror::Error)]
#[error("YouTube limited requests (HTTP {0})")]
pub struct Throttled(pub u16);

/// YouTube answered HTTP 404.
#[derive(Debug, thiserror::Error)]
#[error("YouTube found nothing (HTTP 404)")]
pub struct NotFound;

/// No session may sign the request, or YouTube did not accept the one that did.
#[derive(Debug, thiserror::Error)]
#[error("not signed in")]
pub struct NotSignedIn;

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
    #[error(transparent)]
    Workspace(#[from] crate::index::Error),
}

impl Error {
    /// Whether the transport reported [`Throttled`].
    pub fn is_throttled(&self) -> bool {
        matches!(self, Self::Transport { source, .. } if source.is::<Throttled>())
    }

    /// Whether the channel has no members feed or playlist, which is normal without a membership
    /// program.
    pub fn is_missing_members_feed(&self) -> bool {
        matches!(
            self,
            Self::Transport {
                request: Request::Rss { feed: Feed::Members, .. } | Request::Members { .. },
                source,
            } if source.is::<NotFound>()
        )
    }

    /// The HTTP status that failed the request, when YouTube answered with one.
    pub fn status(&self) -> Option<u16> {
        let Self::Transport { source, .. } = self else {
            return None;
        };
        if let Some(Throttled(code)) = source.downcast_ref() {
            return Some(*code);
        }
        if source.is::<NotFound>() {
            return Some(404);
        }
        match source.downcast_ref() {
            Some(ureq::Error::StatusCode(code)) => Some(*code),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
enum State {
    Rss(Feed),
    Members(Playlist),
    BrowseFirst {
        tab: Tab,
    },
    BrowseNext {
        tab: Tab,
        token: Token,
        prefix: Prefix,
        seen_tokens: HashSet<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanMode {
    /// Both feeds, then every tab to its end, then the first page of the members listing.
    Full,
    /// Both feeds, then each tab until a page lists a video it already listed, then the first page
    /// of the members listing.
    Recent,
    /// Only one feed. A failed feed fails the scan.
    Feed(Feed),
    /// Only the first page of the Live tab.
    Live,
    /// Every page of the signed-in members listing.
    Members,
}

#[derive(Debug)]
pub struct PreparedStep {
    target: Target,
    state: State,
    request: Request,
}

#[derive(Debug)]
pub struct FetchedStep {
    prepared: PreparedStep,
    listing: Listing,
    skipped_error: Option<Error>,
    absent: bool,
}

impl PreparedStep {
    /// The step ends a scan whose tabs are all read, and only adds to them.
    pub fn is_extra(&self) -> bool {
        matches!(self.state, State::Members(_)) && self.target.mode != ScanMode::Members
    }

    pub fn fetch(self, transport: &mut impl Transport) -> Result<FetchedStep, Error> {
        self.fetch_at(transport, Timestamp::now())
    }

    /// Fetches as if the listing were read at `seen`.
    pub fn fetch_at(
        self,
        transport: &mut impl Transport,
        seen: Timestamp,
    ) -> Result<FetchedStep, Error> {
        let (listing, skipped_error, absent) = match fetch(transport, &self.request, seen) {
            Ok(listing) => {
                let absent = listing.absent;
                (listing, None, absent)
            }
            // The feed fails often on its own, and the Videos tab lists recent uploads too. The
            // members listing only adds to the tabs. A limit still fails, so that callers back off.
            Err(error)
                if matches!(self.state, State::Rss(_) | State::Members(_))
                    && !matches!(self.target.mode, ScanMode::Feed(_) | ScanMode::Members)
                    && !error.is_throttled() =>
            {
                let absent = error.is_missing_members_feed();
                let skipped_error = (!absent).then_some(error);
                (Listing::default(), skipped_error, absent)
            }
            Err(error) => return Err(error),
        };

        Ok(FetchedStep {
            prepared: self,
            listing,
            skipped_error,
            absent,
        })
    }
}

#[derive(Debug, Clone)]
struct Target {
    mode: ScanMode,
    owner: ChannelId,
    source: SourceId,
}

/// Scans one YouTube channel into the Fermata channel `owner`. An error after the feed ends the
/// scan, and everything saved before it stays.
#[derive(Clone, Debug)]
pub struct Scan {
    target: Target,
    state: Option<State>,
}

impl Scan {
    pub fn new(owner: ChannelId, channel: &SourceId) -> Self {
        Self::with_mode(owner, channel, ScanMode::Full)
    }

    pub fn with_mode(owner: ChannelId, channel: &SourceId, mode: ScanMode) -> Self {
        Self {
            target: Target {
                mode,
                owner,
                source: channel.clone(),
            },
            state: Some(match mode {
                ScanMode::Live => State::BrowseFirst { tab: Tab::Live },
                ScanMode::Full | ScanMode::Recent => State::Rss(Feed::Uploads),
                ScanMode::Feed(feed) => State::Rss(feed),
                ScanMode::Members => State::Members(Playlist::default()),
            }),
        }
    }

    /// Skips the feeds of a full or recent scan, for the monitor, whose polls read them.
    pub fn without_feeds(mut self) -> Self {
        if matches!(self.target.mode, ScanMode::Full | ScanMode::Recent) {
            self.state = Some(State::BrowseFirst { tab: Tab::Videos });
        }
        self
    }

    /// Sends the next request and saves what it listed. Returns `None` once the scan has ended.
    pub fn step(
        &mut self,
        transport: &mut impl Transport,
        archive: &mut Archive,
        workspace: &mut Workspace,
    ) -> Result<Option<Page>, Error> {
        let done = Scan {
            target: self.target.clone(),
            state: None,
        };
        let Some(prepared) = mem::replace(self, done).prepare(archive)? else {
            return Ok(None);
        };
        let (page, next) = prepared.fetch(transport)?.commit(archive, workspace)?;
        *self = next;
        Ok(Some(page))
    }

    /// Whether the scan has sent its last request.
    pub fn is_done(&self) -> bool {
        self.state.is_none()
    }

    /// Transfers the scan state to the request. Only a successful commit resumes the scan.
    pub fn prepare(self, archive: &Archive) -> Result<Option<PreparedStep>, Error> {
        let Some(state) = self.state else {
            return Ok(None);
        };
        let request = match &state {
            State::Rss(feed) => Request::Rss {
                channel: self.target.source.id.clone(),
                feed: *feed,
            },
            State::BrowseFirst { tab } => Request::BrowseFirst {
                channel: self.target.source.id.clone(),
                tab: *tab,
            },
            State::BrowseNext { token, .. } => Request::BrowseNext {
                token: token.clone(),
            },
            State::Members(playlist) => match &playlist.token {
                None => Request::Members {
                    channel: self.target.source.id.clone(),
                },
                Some(token) => Request::MembersNext {
                    token: token.clone(),
                },
            },
        };
        self.target.channel(archive)?;
        Ok(Some(PreparedStep {
            target: self.target,
            state,
            request,
        }))
    }
}

impl FetchedStep {
    /// The feed that failed, when the scan goes on without it, and why.
    pub fn skipped_feed(&self) -> Option<(Feed, &Error)> {
        match (&self.prepared.state, &self.skipped_error) {
            (State::Rss(feed), Some(error)) => Some((*feed, error)),
            _ => None,
        }
    }

    pub fn commit(
        self,
        archive: &mut Archive,
        workspace: &mut Workspace,
    ) -> Result<(Page, Scan), Error> {
        let Self {
            prepared:
                PreparedStep {
                    target,
                    state,
                    request,
                },
            mut listing,
            skipped_error,
            absent,
        } = self;
        let skipped_error = skipped_error.map(|error| error.to_string());
        if matches!(state, State::Rss(Feed::Members) | State::Members(_)) {
            for seen in &mut listing.observations {
                seen.marks.members = Some(true);
            }
        }
        let channel = target.channel(archive)?;
        let (tab, mut prefix, mut seen_tokens) = match state {
            State::Rss(feed) => {
                let mut page = target.save(&listing.observations, false, archive, workspace)?;
                if feed == Feed::Members && skipped_error.is_none() {
                    workspace.set_source_members_feed(&target.source, !absent)?;
                }
                page.skipped_error = skipped_error;
                page.feed = Some(feed);
                page.absent = absent;
                let state = match (target.mode, feed) {
                    (ScanMode::Feed(_), _) => None,
                    (_, Feed::Uploads) => Some(State::Rss(Feed::Members)),
                    (_, Feed::Members) => Some(State::BrowseFirst { tab: Tab::Videos }),
                };
                return Ok((page, Scan { target, state }));
            }
            State::Members(playlist) => {
                let mut page = target.save(&listing.observations, false, archive, workspace)?;
                page.skipped_error = skipped_error;
                page.absent = absent;
                // Without the account's session a scan reads the newest page alone.
                let next = if target.mode == ScanMode::Members {
                    playlist.after(listing).map_err(|reason| Error::Response {
                        request,
                        reason: reason.into(),
                    })?
                } else {
                    None
                };
                let state = next.map(State::Members);
                return Ok((page, Scan { target, state }));
            }
            State::BrowseFirst { tab } => (
                tab,
                Prefix {
                    original: channel.record.order(&target.source, tab).to_vec(),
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
        };
        prefix.extend(listing.observations.iter().map(|o| o.video.id.as_str()));
        if target.mode == ScanMode::Live
            || target.mode == ScanMode::Recent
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
        let changed = videos != channel.record.order(&target.source, tab);
        let mut page = target.save(&listing.observations, true, archive, workspace)?;
        page.avatar = listing.avatar;
        if let Some(name) = &listing.name {
            workspace.name_source(&target.source, name)?;
        }
        if changed {
            let _saved = archive.update_channel(target.owner, workspace, |channel| {
                channel.set_order(target.source.clone(), tab, videos);
            })?;
        }
        let state = match listing.next {
            Some(token) if !listing.observations.is_empty() => Some(State::BrowseNext {
                tab,
                token,
                prefix,
                seen_tokens,
            }),
            _ if target.mode == ScanMode::Live => None,
            _ => match browse::following(tab) {
                Some(tab) => Some(State::BrowseFirst { tab }),
                None => (workspace.source_has_members_feed(&target.source)?)
                    .then(|| State::Members(Playlist::default())),
            },
        };
        Ok((page, Scan { target, state }))
    }
}
impl Target {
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

    /// Saves what a listing showed. `tabs` says the listing shows broadcast state. The Archive
    /// comes first, then one transaction writes the rows of every item saved, also when the save
    /// of a later one fails.
    fn save(
        &self,
        observations: &[Observation],
        tabs: bool,
        archive: &mut Archive,
        workspace: &mut Workspace,
    ) -> Result<Page, Error> {
        let mut page = Page {
            observed: observations.len(),
            videos: observations.iter().map(|o| o.video.id.clone()).collect(),
            tab: tabs,
            ..Page::default()
        };
        let listing = workspace.listing(self.owner, &self.source)?;
        let mut batch = archive.batch(self.owner);
        let mut listed = Vec::with_capacity(observations.len());
        let saved = observations.iter().try_for_each(|seen| {
            listed.extend(save_item(seen, &mut batch, &mut page)?);
            Ok(())
        });
        let noted = batch.index(workspace, |workspace| {
            (listed.into_iter())
                .try_for_each(|item| note(item, tabs, listing.as_ref(), workspace, &mut page))
        });
        saved.map_err(Error::Archive)?;
        noted?;
        Ok(page)
    }
}

/// An item that a listing showed, as it is in the Archive now.
struct Listed<'a> {
    item: ItemId,
    title: String,
    /// The page counts it as created or updated.
    counted: bool,
    /// See [`Sighting::aired`].
    aired: bool,
    seen: &'a Observation,
}

/// Creates the item of `seen` or adds what the listing told of it. `None` when its record or owner
/// is ambiguous.
fn save_item<'a>(
    seen: &'a Observation,
    batch: &mut Batch,
    page: &mut Page,
) -> archive::Result<Option<Listed<'a>>> {
    let Some(item) = batch.catalog().item_by_source(&seen.video) else {
        let mut item = Item::new("", Some(seen.video.clone()));
        merge(&mut item, seen);
        page.created += 1;
        batch.create_item(&item)?;
        return Ok(Some(Listed {
            item: item.id(),
            aired: aired(&item),
            title: item.title,
            counted: true,
            seen,
        }));
    };
    let Some(entry) = batch.catalog().items.get(&item) else {
        page.skipped += 1;
        return Ok(None);
    };
    let mut candidate = entry.record.clone();
    merge(&mut candidate, seen);
    let counted = candidate != entry.record;
    if counted {
        page.updated += 1;
        batch.update_item(item, |item| merge(item, seen))?;
    }
    Ok(Some(Listed {
        item,
        aired: aired(&candidate),
        title: candidate.title,
        counted,
        seen,
    }))
}

fn aired(item: &Item) -> bool {
    item.started().is_some() || item.duration.is_some()
}

/// Records what the listing told of an item beside its record.
fn note(
    listed: Listed,
    tabs: bool,
    listing: Option<&discovery::Listing>,
    workspace: &mut Workspace,
    page: &mut Page,
) -> index::Result<()> {
    let Listed {
        item,
        title,
        counted,
        aired,
        seen,
    } = listed;
    if workspace.note_marks(item, seen.marks)? && !counted {
        page.updated += 1;
    }
    if tabs
        && let Some(Broadcast::Upcoming {
            scheduled: Some(at),
        }) = seen.broadcast
    {
        workspace.note_schedule(item, at)?;
    }
    let shows = aired || tabs && seen.broadcast.is_some();
    let revealed = shows && workspace.show_room(item)?;
    // A stream that airs or is scheduled has no date, and would count as old in a listing that
    // does not show its state. The Live tab classifies it.
    if let Some(listing) = listing
        && (tabs || seen.published.is_some())
    {
        let sighting = Sighting {
            published: seen.published.clone(),
            broadcast: tabs.then_some(seen.broadcast),
            aired,
            seen: seen.seen,
        };
        let recorded = workspace.record_discovery(listing, item, &sighting)?;
        if recorded.became_new() || revealed {
            page.new.push(item);
            if !shows && seen.marks == Seen::default() {
                workspace.add_room(item)?;
                page.unsure.push(item);
            }
        }
        if recorded.changed() {
            page.sightings.push(Sighted {
                item,
                title,
                published: seen.published.clone(),
                recorded,
            });
        }
    }
    Ok(())
}

/// How far the members listing got.
#[derive(Clone, Default, Debug)]
struct Playlist {
    /// `None` before the first page.
    token: Option<Token>,
    /// Entries the first page listed.
    first: usize,
    listed: usize,
    total: Option<usize>,
    seen_tokens: HashSet<String>,
}

impl Playlist {
    /// The state after a page that showed `listing`, or `None` once the playlist ended. A page
    /// after the first that lists nothing ends it only when the first page was short or the
    /// count reached the playlist's total, so a cut-off listing never looks complete.
    fn after(mut self, listing: Listing) -> Result<Option<Self>, &'static str> {
        let first = self.token.is_none();
        let entries = listing.observations.len() + listing.unavailable;
        if first {
            self.first = entries;
            self.total = listing.total;
        }
        self.listed += entries;
        match listing.next {
            Some(token) if entries > 0 => {
                if !self.seen_tokens.insert(token.0.clone()) {
                    return Err("repeated continuation token");
                }
                self.token = Some(token);
                Ok(Some(self))
            }
            _ if first || entries > 0 => Ok(None),
            _ if self.first < playlist::PAGE || self.total.is_some_and(|t| self.listed >= t) => {
                Ok(None)
            }
            _ => Err("the playlist ended before its count"),
        }
    }
}

/// Recompute against the pre-scan list so page boundaries never change anchors.
#[derive(Clone, Default, Debug)]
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

fn fetch(
    transport: &mut impl Transport,
    request: &Request,
    seen: Timestamp,
) -> Result<Listing, Error> {
    let body = match transport.send(request) {
        Ok(body) => body,
        Err(source) => {
            return Err(Error::Transport {
                request: request.clone(),
                source,
            });
        }
    };
    let parsed = match request {
        Request::Rss { .. } => rss::parse(&body, seen),
        Request::BrowseFirst { tab, .. } => browse::first(&body, *tab, seen),
        Request::BrowseNext { .. } => browse::next(&body, seen),
        Request::Members { .. } => playlist::first(&body, seen),
        Request::MembersNext { .. } => playlist::next(&body, seen),
        Request::Playlist { .. } | Request::Watch { .. } => {
            Err("a watch page lists no items".to_owned())
        }
        Request::PostsFirst { .. } | Request::PostsNext { .. } => {
            Err("a posts tab lists no video items".to_owned())
        }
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
