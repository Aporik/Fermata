//! Collects a broadcast's setlist sources: description chapters and timestamped comments.
//!
//! One check reads the watch page, then the first popular-order comment page, which includes the
//! pinned thread. For each thread whose top comment has at least three timed lines it appends
//! the top comment author's own replies. Only the first collection may read up to
//! [`EXTRA_PAGES`] more comment pages, under the `Setlists` row of the roadmap. A check sends
//! nothing itself: [`Fetch`] paces and sends each request. [`collect`] only forms the
//! observations, and the caller saves them through
//! [`Archive::save_setlist_sources`](crate::archive::Archive::save_setlist_sources).

mod http;
pub mod read;
#[cfg(test)]
mod tests;

use std::collections::HashSet;

use jiff::Timestamp;

use crate::archive::music::{Observation, Snapshot, SourceKind, Stamp};
use crate::library::lower;
use crate::music::parse;
use crate::queue::Context;

pub use http::{Http, Paced, Sent};
use read::{Access, Comment};

/// More popular-order comment pages the first collection may read.
pub const EXTRA_PAGES: u32 = 4;
/// Reply pages read per thread. Authors continue a list right after it, so later pages hold
/// only other people's replies.
pub const REPLY_PAGES: u32 = 10;
/// Timed lines that make a source a candidate.
const TIMED: usize = 3;
/// Song lines that make a comment good enough to stop reading more pages.
const RICH: usize = 5;

/// Title words that suggest the `singing` tag, compared after NFKC and lowercasing.
const SINGING: [&str; 12] = [
    "歌枠",
    "うた枠",
    "歌回",
    "カラオケ",
    "弾き語り",
    "노래방송",
    "노래 방송",
    "노래뱅",
    "노래방",
    "카라오케",
    "singing",
    "karaoke",
];

/// Whether a broadcast's title suggests the `singing` tag.
pub fn suggests_singing(title: &str) -> bool {
    lower_suggests_singing(&lower(title))
}

/// [`suggests_singing`] of a title that [`lower`] already gave.
pub(crate) fn lower_suggests_singing(title: &str) -> bool {
    SINGING.iter().any(|word| title.contains(word))
}

/// The requests of one check.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    Watch {
        video: String,
    },
    /// A comment or reply page of `/youtubei/v1/next`.
    Next {
        continuation: String,
    },
}

/// Why a request got no body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// HTTP 429 or 403, which a bot check also answers, or the context already backs off.
    Limited(Option<u16>),
    /// No session can sign the request, so nothing was sent.
    SignedOut,
    Status(u16),
    Network(String),
    /// The app stops, so nothing was sent.
    Stopped,
}

/// Paces and sends the requests of one check.
pub trait Fetch {
    fn send(&mut self, request: &Request, context: Context) -> Result<String, Refused>;
    /// Whether a signed-in request could be sent.
    fn signed_in(&self) -> bool;
    /// The last signed-in request came back signed out. Tells the account, and returns whether
    /// it is still signed in, so the check may try once more with a fresh session.
    fn expired(&mut self) -> bool;
    /// A page that `context` read was a bot check, so the context backs off.
    fn limited(&mut self, context: Context);
}

/// Why a check stopped. Nothing it read is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// YouTube limited the context, which stops the check.
    Limited(Option<u16>),
    /// Private, deleted, or blocked.
    Unavailable,
    /// Members-only or age-restricted, and no one is signed in.
    SignInRequired,
    /// A signed-in request came back signed out.
    Expired,
    /// Signed in, and the account still cannot watch it.
    NotEntitled,
    Status(u16),
    Network(String),
    /// A response was not what Fermata reads, or a continuation repeated.
    Unreadable(String),
    /// Saving what it read failed.
    Storage(String),
    Stopped,
}

/// What one check read, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub requests: u32,
    pub bytes: u64,
    /// Comment pages read, extra pages included.
    pub pages: u32,
    pub extra_pages: u32,
    /// An extra page held a high-confidence source or a comment with five song lines.
    pub extra_found: bool,
    pub reply_pages: u32,
    /// The check ended signed in, because it started so or a page needed the account.
    pub signed_in: bool,
}

/// What a check found.
pub struct Collected {
    pub observations: Vec<Observation>,
    /// A high-confidence source was present.
    pub high: bool,
}

/// Reads `video`'s chapters and comments, starting in `start`. `first` allows the extra pages.
/// [`Stats::signed_in`] tells the context it ended in, failed or not.
pub fn collect(
    video: &str,
    first: bool,
    start: Context,
    fetch: &mut dyn Fetch,
    now: Timestamp,
    stats: &mut Stats,
) -> Result<Collected, Failed> {
    stats.signed_in = start == Context::SignedIn;
    let mut check = Check {
        fetch,
        context: start,
        stats,
        tokens: HashSet::new(),
        renewed: false,
    };
    let watch = loop {
        let body = check.send(&Request::Watch {
            video: video.to_owned(),
        })?;
        let watch = read::watch(&body).map_err(Failed::Unreadable)?;
        if watch.logged_out && check.context == Context::SignedIn {
            if check.renew() {
                continue;
            }
            return Err(Failed::Expired);
        }
        match watch.access {
            Access::Open => break watch,
            Access::Unavailable => return Err(Failed::Unavailable),
            Access::Limited => {
                check.fetch.limited(check.context);
                return Err(Failed::Limited(None));
            }
            Access::SignInRequired if check.context == Context::SignedIn => {
                return Err(Failed::NotEntitled);
            }
            Access::SignInRequired if check.fetch.signed_in() => {
                check.context = Context::SignedIn;
                check.stats.signed_in = true;
            }
            Access::SignInRequired => return Err(Failed::SignInRequired),
        }
    };
    let mut observations = Vec::new();
    let mut high = false;
    if let Some(chapters) = watch.chapters {
        let text = chapters
            .iter()
            .map(|chapter| format!("{} {}", clock(chapter.start_ms / 1000), chapter.title))
            .collect::<Vec<_>>()
            .join("\n");
        if songs(&text, &[], SourceKind::Chapters) >= TIMED {
            high = true;
            observations.push(Observation::Seen {
                snapshot: Snapshot {
                    kind: SourceKind::Chapters,
                    id: "chapters".into(),
                    text,
                    stamps: Vec::new(),
                    author_handle: None,
                    author_channel_id: None,
                    observed: now,
                },
                pinned: false,
                uploader: false,
            });
        } else {
            observations.push(Observation::ChaptersAbsent);
        }
    }
    let pages = if first { 1 + EXTRA_PAGES } else { 1 };
    let mut next = watch.comments;
    let mut rich = false;
    while let Some(token) = next.take() {
        let read = check.stats.pages;
        if read >= pages || (read > 0 && (high || rich)) {
            break;
        }
        let page = read::comments(&check.next(token)?).map_err(Failed::Unreadable)?;
        check.signed_out(page.logged_out)?;
        check.stats.pages += 1;
        let extra = check.stats.pages > 1;
        if extra {
            check.stats.extra_pages += 1;
        }
        for thread in page.threads {
            if timed(&thread.comment.text, &thread.comment.stamps) < TIMED {
                continue;
            }
            let mut comment = thread.comment;
            if let Some(token) = thread.replies {
                check.append_replies(&mut comment, token)?;
            }
            let strong = thread.pinned || comment.uploader;
            high |= strong;
            rich |= songs(&comment.text, &comment.stamps, SourceKind::Comment) >= RICH;
            observations.push(Observation::Seen {
                snapshot: Snapshot {
                    kind: SourceKind::Comment,
                    id: comment.id,
                    text: comment.text,
                    stamps: comment.stamps,
                    author_handle: comment.handle,
                    author_channel_id: comment.channel,
                    observed: now,
                },
                pinned: thread.pinned,
                uploader: comment.uploader,
            });
        }
        if extra && (high || rich) {
            check.stats.extra_found = true;
        }
        next = page.next;
    }
    Ok(Collected { observations, high })
}

struct Check<'a> {
    fetch: &'a mut dyn Fetch,
    context: Context,
    stats: &'a mut Stats,
    /// Every continuation sent, so a repeated one stops the check instead of looping.
    tokens: HashSet<String>,
    /// The account was told of expired cookies once.
    renewed: bool,
}

impl Check<'_> {
    fn send(&mut self, request: &Request) -> Result<String, Failed> {
        loop {
            let result = self.fetch.send(request, self.context);
            if !matches!(
                result,
                Err(Refused::Limited(None) | Refused::SignedOut | Refused::Stopped)
            ) {
                self.stats.requests += 1;
            }
            let failed = match result {
                Ok(body) => {
                    self.stats.bytes += body.len() as u64;
                    return Ok(body);
                }
                Err(Refused::Limited(status)) => Failed::Limited(status),
                Err(Refused::SignedOut) => Failed::Expired,
                Err(Refused::Status(401)) if self.context == Context::SignedIn => {
                    if self.renew() {
                        continue;
                    }
                    Failed::Expired
                }
                Err(Refused::Status(status)) => Failed::Status(status),
                Err(Refused::Network(error)) => Failed::Network(error),
                Err(Refused::Stopped) => Failed::Stopped,
            };
            return Err(failed);
        }
    }

    /// Fails a signed-in page that came back signed out. A continuation cannot be sent again, so
    /// only the account learns of it.
    fn signed_out(&mut self, logged_out: bool) -> Result<(), Failed> {
        if logged_out && self.context == Context::SignedIn {
            self.renew();
            return Err(Failed::Expired);
        }
        Ok(())
    }

    /// Tells the account that its cookies came back signed out, once per check. Returns whether
    /// to try again with a fresh session.
    fn renew(&mut self) -> bool {
        !std::mem::replace(&mut self.renewed, true) && self.fetch.expired()
    }

    fn next(&mut self, token: String) -> Result<String, Failed> {
        if !self.tokens.insert(token.clone()) {
            return Err(Failed::Unreadable("a continuation repeated".into()));
        }
        self.send(&Request::Next {
            continuation: token,
        })
    }

    /// Appends the replies of `comment`'s own author, each on a new line.
    fn append_replies(&mut self, comment: &mut Comment, token: String) -> Result<(), Failed> {
        let Some(author) = comment.channel.clone() else {
            return Ok(());
        };
        let mut next = Some(token);
        let mut pages = 0;
        while let Some(token) = next.take()
            && pages < REPLY_PAGES
        {
            let page = read::replies(&self.next(token)?).map_err(Failed::Unreadable)?;
            self.signed_out(page.logged_out)?;
            pages += 1;
            self.stats.reply_pages += 1;
            for reply in page.comments {
                if reply.channel.as_deref() != Some(author.as_str()) {
                    continue;
                }
                comment.text.push('\n');
                let offset = comment.text.encode_utf16().count();
                comment.text.push_str(&reply.text);
                comment
                    .stamps
                    .extend(reply.stamps.into_iter().map(|stamp| Stamp {
                        start: stamp.start + offset,
                        end: stamp.end + offset,
                    }));
            }
            next = page.next;
        }
        Ok(())
    }
}

/// `H:MM:SS`, as chapters become lines.
fn clock(seconds: u64) -> String {
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn timed(text: &str, stamps: &[Stamp]) -> usize {
    parse(text, stamps, SourceKind::Comment)
        .iter()
        .filter(|entry| entry.start.is_some())
        .count()
}

/// Timed lines that are songs, before any catalog match.
fn songs(text: &str, stamps: &[Stamp], kind: SourceKind) -> usize {
    parse(text, stamps, kind)
        .iter()
        .filter(|entry| entry.start.is_some() && entry.talk.is_none())
        .count()
}
