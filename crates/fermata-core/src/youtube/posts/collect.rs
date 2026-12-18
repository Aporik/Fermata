//! Collects, compares, and saves community posts and their images into the Archive.
//!
//! Each post saves with its body even when an image fails, and pending images retry alone under
//! the `Retries` row in the Workspace.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use jiff::Timestamp;
use serde_json::{Value, json};

use super::Post;
use super::convert::{
    convert_attachments, convert_run, has_different_image_bytes, has_pending_image,
    has_replaced_image_url, pending_images, reuse_history_images, same_structure_ignoring_images,
    set_image_file, stabilize_unknowns,
};
use super::http::{ImageError, ImageFetcher};
use super::images::record_initial_image_failure;
use crate::archive::post::{
    Audience, FirstRead, Post as ArchivePost, PostAttachment, Run as ArchiveRun, image_name,
};
use crate::archive::{self, Archive, ChannelId, SourceId};
use crate::index::Workspace;
use crate::queue::State;
use crate::youtube::Backoff;
use crate::youtube::catalog::Request;

pub use super::images::{ImageJobNext, run_next_image_job};

#[derive(Debug, thiserror::Error)]
pub enum CollectError {
    #[error("unexpected posts response: {0}")]
    Response(String),
    #[error(transparent)]
    Archive(#[from] archive::Error),
    #[error(transparent)]
    Workspace(#[from] crate::index::Error),
}

/// Which Posts tab request [`PageScan`] needs next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowseRequest {
    First { channel: String },
    Next { token: String },
}

impl BrowseRequest {
    /// InnerTube `browse` JSON body (without `context`).
    pub fn body(&self) -> Value {
        match self {
            Self::First { channel } => json!({
                "browseId": channel,
                "params": super::PARAMS,
            }),
            Self::Next { token } => json!({
                "continuation": token,
            }),
        }
    }

    /// Equivalent anonymous catalog [`Request`].
    pub fn to_catalog_request(&self) -> Request {
        match self {
            Self::First { channel } => Request::PostsFirst {
                channel: channel.clone(),
            },
            Self::Next { token } => Request::PostsNext {
                token: token.clone(),
            },
        }
    }
}

/// What saving one Posts page did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageOutcome {
    pub observed: usize,
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub images_saved: usize,
    pub images_failed: usize,
    pub has_more: bool,
}

/// One Posts tab scan (either page 1 only, or all pages via continuations).
#[derive(Clone, Debug)]
pub struct PageScan {
    owner: ChannelId,
    source: SourceId,
    read: Option<Listing>,
    all_pages: bool,
    token: Option<String>,
    seen_tokens: HashSet<String>,
    done: bool,
}

/// The read's identity and where its next page starts. It advances only once a page is saved
/// whole, so a page retried after an error keeps its positions and neighbors.
#[derive(Clone, Debug)]
struct Listing {
    started: Timestamp,
    id: uuid::Uuid,
    next: u64,
    last: Option<String>,
}

impl PageScan {
    pub fn first_page(owner: ChannelId, source: SourceId) -> Self {
        Self {
            owner,
            source,
            read: None,
            all_pages: false,
            token: None,
            seen_tokens: HashSet::new(),
            done: false,
        }
    }

    pub fn all_pages(owner: ChannelId, source: SourceId) -> Self {
        Self {
            all_pages: true,
            ..Self::first_page(owner, source)
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn next_request(&self) -> Option<BrowseRequest> {
        if self.done {
            return None;
        }
        Some(match &self.token {
            None => BrowseRequest::First {
                channel: self.source.id.clone(),
            },
            Some(token) => BrowseRequest::Next {
                token: token.clone(),
            },
        })
    }

    /// Parses one response body, saves every post on it (fetching new images outside locks), and
    /// advances to the next continuation token when `all_pages` is set.
    #[expect(clippy::too_many_arguments, reason = "one per lock and collaborator")]
    pub fn apply_page(
        &mut self,
        body: &str,
        seen: Timestamp,
        images: &mut impl ImageFetcher,
        archive: &Mutex<Archive>,
        workspace: &Mutex<Workspace>,
        backoff: &Mutex<Backoff>,
        stop: &dyn Fn() -> bool,
    ) -> Result<PageOutcome, CollectError> {
        let page = if self.token.is_none() {
            super::first(body, seen)
        } else {
            super::next(body, seen)
        }
        .map_err(CollectError::Response)?;

        let listing = self.read.get_or_insert_with(|| Listing {
            started: seen,
            id: uuid::Uuid::new_v4(),
            next: 0,
            last: None,
        });
        let mut outcome = PageOutcome {
            observed: page.posts.len(),
            ..PageOutcome::default()
        };
        let mut stopped_early = false;
        for (index, post) in page.posts.iter().enumerate() {
            if stop() {
                stopped_early = true;
                break;
            }
            let above = match index.checked_sub(1) {
                Some(previous) => Some(&page.posts[previous].id),
                None => listing.last.as_ref(),
            };
            let read = FirstRead {
                started: listing.started,
                id: listing.id,
                position: listing.next + index as u64,
                after: above
                    .filter(|above| !above.is_empty() && **above != post.id)
                    .cloned(),
            };
            let saved = save_observed_post(
                self.owner, post, seen, read, images, archive, workspace, backoff, stop,
            )?;
            match saved.kind {
                PostChange::Created => outcome.created += 1,
                PostChange::Updated => outcome.updated += 1,
                PostChange::Unchanged => {}
                PostChange::Skipped => outcome.skipped += 1,
            }
            outcome.images_saved += saved.images_saved;
            outcome.images_failed += saved.images_failed;
        }

        if stopped_early {
            outcome.has_more = true;
            return Ok(outcome);
        }
        listing.next += page.posts.len() as u64;
        if let Some(post) = page.posts.last() {
            listing.last = Some(post.id.clone());
        }

        if !self.all_pages {
            self.done = true;
        } else if let Some(next_token) = page.next {
            if !self.seen_tokens.insert(next_token.clone()) {
                return Err(CollectError::Response("repeated continuation token".into()));
            }
            self.token = Some(next_token);
        } else {
            self.done = true;
        }
        outcome.has_more = !self.done;
        Ok(outcome)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostChange {
    Created,
    Updated,
    Unchanged,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedPost {
    pub kind: PostChange,
    pub images_saved: usize,
    pub images_failed: usize,
}

/// Compares `observed` with any saved record, saves it via [`Archive::save_post`], fetches any
/// new images outside locks, and records pending image retry jobs under the `Retries` row.
#[expect(clippy::too_many_arguments, reason = "one per lock and collaborator")]
fn save_observed_post(
    owner: ChannelId,
    observed: &Post,
    seen: Timestamp,
    read: FirstRead,
    images: &mut impl ImageFetcher,
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    backoff: &Mutex<Backoff>,
    stop: &dyn Fn() -> bool,
) -> Result<SavedPost, CollectError> {
    let source = SourceId::youtube(&observed.id);
    let plan = {
        let mut archive_guard = lock(archive);
        let mut workspace_guard = lock(workspace);
        let plan = plan_save(
            &archive_guard,
            &workspace_guard,
            owner,
            &source,
            observed,
            seen,
            read,
        )?;
        match plan {
            Plan::Skip => {
                return Ok(SavedPost {
                    kind: PostChange::Skipped,
                    images_saved: 0,
                    images_failed: 0,
                });
            }
            Plan::Unchanged => {
                return Ok(SavedPost {
                    kind: PostChange::Unchanged,
                    images_saved: 0,
                    images_failed: 0,
                });
            }
            Plan::UrlOnlyImageChange {
                candidate,
                old_attachments,
                to_fetch,
            } => PlannedWork::UrlOnlyImageChange {
                candidate: Box::new(candidate),
                old_attachments,
                to_fetch,
            },
            Plan::Save {
                candidate,
                is_new,
                changed,
                to_fetch,
            } => {
                // Save the post with its body immediately (with new images pending) and claim
                // inline image jobs while still holding both locks, so an exit or failure between
                // two images leaves the post and earlier images intact and prevents the retry
                // worker from racing on the same URL.
                let post_id = candidate.id();
                if is_new || changed {
                    let _saved =
                        archive_guard.save_post(owner, &candidate, &[], &mut workspace_guard)?;
                }
                for (url_base, url) in &to_fetch {
                    workspace_guard.claim_inline_post_image_job(post_id, url_base, url)?;
                }
                PlannedWork::Inline {
                    post_id,
                    is_new,
                    changed,
                    to_fetch,
                }
            }
        }
    };

    match plan {
        PlannedWork::UrlOnlyImageChange {
            candidate,
            old_attachments,
            to_fetch,
        } => save_url_only_image_change(
            owner,
            *candidate,
            &old_attachments,
            &to_fetch,
            seen,
            images,
            archive,
            workspace,
            backoff,
            stop,
        ),
        PlannedWork::Inline {
            post_id,
            is_new,
            changed,
            to_fetch,
        } => fetch_inline_images(
            post_id, is_new, changed, &to_fetch, seen, images, archive, workspace, backoff, stop,
        ),
    }
}

#[expect(clippy::too_many_arguments, reason = "one per lock and collaborator")]
fn save_url_only_image_change(
    owner: ChannelId,
    mut candidate: ArchivePost,
    old_attachments: &[PostAttachment],
    to_fetch: &[(String, String)],
    seen: Timestamp,
    images: &mut impl ImageFetcher,
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    backoff: &Mutex<Backoff>,
    stop: &dyn Fn() -> bool,
) -> Result<SavedPost, CollectError> {
    // Fetch replaced image URLs before saving so identical bytes produce no history revision.
    let post_id = candidate.id();
    let mut payloads: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut failed: Vec<(String, String, ImageError, bool)> = Vec::new();
    let mut images_saved = 0;
    let mut images_failed = 0;

    for (url_base, url) in to_fetch {
        if stop() || lock(backoff).until(seen).is_some() {
            break;
        }
        match images.fetch(url) {
            Ok(bytes) => {
                lock(backoff).succeeded(seen);
                let name = image_name(&bytes);
                set_image_file(&mut candidate.attachments, url_base, &name);
                payloads.insert(name, bytes);
                images_saved += 1;
            }
            Err(error @ ImageError::Limited(_)) => {
                lock(backoff).throttled(seen);
                images_failed += 1;
                failed.push((url_base.clone(), url.clone(), error, true));
                break;
            }
            Err(error) => {
                images_failed += 1;
                failed.push((url_base.clone(), url.clone(), error, false));
            }
        }
    }

    let proved_edit = has_different_image_bytes(old_attachments, &candidate.attachments);
    let all_replaced_fetched = !has_replaced_image_url(old_attachments, &candidate.attachments);
    if !all_replaced_fetched && !proved_edit {
        // Leave the saved record untouched until the replaced image can be fetched and compared,
        // avoiding a speculative history revision if its bytes turn out to match.
        return Ok(SavedPost {
            kind: PostChange::Unchanged,
            images_saved: 0,
            images_failed,
        });
    }

    let payload_slices: Vec<&[u8]> = payloads.values().map(Vec::as_slice).collect();
    let mut archive_guard = lock(archive);
    let mut workspace_guard = lock(workspace);
    if let Some(existing) = archive_guard.catalog().posts.get(&post_id) {
        candidate.observed = candidate.observed.max(existing.record.observed);
    }
    let _saved =
        archive_guard.save_post(owner, &candidate, &payload_slices, &mut workspace_guard)?;
    for (url_base, url, error, already_throttled) in failed {
        record_initial_image_failure(
            &mut workspace_guard,
            (!already_throttled).then_some(backoff),
            post_id,
            &url_base,
            &url,
            error,
            seen,
        )?;
    }
    // Any remaining unfetched URLs (e.g. stopped early or backed off) stay queued.
    for (url_base, url) in to_fetch {
        if has_pending_image(&candidate.attachments, url_base) {
            workspace_guard.ensure_post_image_job(post_id, url_base, url, seen)?;
        }
    }
    Ok(SavedPost {
        kind: if proved_edit {
            PostChange::Updated
        } else {
            PostChange::Unchanged
        },
        images_saved,
        images_failed,
    })
}

#[expect(clippy::too_many_arguments, reason = "one per lock and collaborator")]
fn fetch_inline_images(
    post_id: crate::archive::PostId,
    is_new: bool,
    changed: bool,
    to_fetch: &[(String, String)],
    seen: Timestamp,
    images: &mut impl ImageFetcher,
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    backoff: &Mutex<Backoff>,
    stop: &dyn Fn() -> bool,
) -> Result<SavedPost, CollectError> {
    let mut images_saved = 0;
    let mut images_failed = 0;
    let mut next_unclaimed = 0;

    for (idx, (url_base, url)) in to_fetch.iter().enumerate() {
        if stop() || lock(backoff).until(seen).is_some() {
            break;
        }
        match images.fetch(url) {
            Ok(bytes) => {
                lock(backoff).succeeded(seen);
                let name = image_name(&bytes);
                let mut archive_guard = lock(archive);
                let mut workspace_guard = lock(workspace);
                let existing = archive_guard
                    .catalog()
                    .posts
                    .get(&post_id)
                    .map(|entry| (entry.owner, entry.record.clone()));
                if let Some((owner, mut updated)) = existing
                    && set_image_file(&mut updated.attachments, url_base, &name)
                {
                    updated.observed = seen.max(updated.observed);
                    if let Err(error) = archive_guard.save_post(
                        owner,
                        &updated,
                        &[bytes.as_slice()],
                        &mut workspace_guard,
                    ) {
                        for (remaining_base, _) in &to_fetch[idx..] {
                            let _ = workspace_guard.release_inline_post_image_job(
                                post_id,
                                remaining_base,
                                seen,
                            );
                        }
                        return Err(error.into());
                    }
                }
                if let Some(mut job) = workspace_guard.post_image_job(post_id, url_base)? {
                    job.state = State::Done;
                    job.at = None;
                    job.failure = None;
                    job.detail = None;
                    workspace_guard.put_post_image_job(&job)?;
                }
                images_saved += 1;
            }
            Err(error) => {
                let mut workspace_guard = lock(workspace);
                record_initial_image_failure(
                    &mut workspace_guard,
                    Some(backoff),
                    post_id,
                    url_base,
                    url,
                    error,
                    seen,
                )?;
                images_failed += 1;
            }
        }
        next_unclaimed = idx + 1;
    }

    if next_unclaimed < to_fetch.len() {
        let mut workspace_guard = lock(workspace);
        for (url_base, _) in &to_fetch[next_unclaimed..] {
            workspace_guard.release_inline_post_image_job(post_id, url_base, seen)?;
        }
    }

    Ok(SavedPost {
        kind: if is_new {
            PostChange::Created
        } else if changed || images_saved > 0 {
            PostChange::Updated
        } else {
            PostChange::Unchanged
        },
        images_saved,
        images_failed,
    })
}

enum Plan {
    Skip,
    Unchanged,
    UrlOnlyImageChange {
        candidate: ArchivePost,
        old_attachments: Vec<PostAttachment>,
        to_fetch: Vec<(String, String)>,
    },
    Save {
        candidate: ArchivePost,
        is_new: bool,
        changed: bool,
        to_fetch: Vec<(String, String)>,
    },
}

enum PlannedWork {
    UrlOnlyImageChange {
        candidate: Box<ArchivePost>,
        old_attachments: Vec<PostAttachment>,
        to_fetch: Vec<(String, String)>,
    },
    Inline {
        post_id: crate::archive::PostId,
        is_new: bool,
        changed: bool,
        to_fetch: Vec<(String, String)>,
    },
}

fn plan_save(
    archive: &Archive,
    workspace: &Workspace,
    owner: ChannelId,
    source: &SourceId,
    observed: &Post,
    seen: Timestamp,
    read: FirstRead,
) -> Result<Plan, CollectError> {
    let catalog = archive.catalog();
    let existing = match catalog.post_by_source(source) {
        None => None,
        Some(id) => match catalog.posts.get(&id) {
            Some(entry) if entry.owner == owner => Some(entry),
            // Ambiguous or owned by another channel: leave it alone.
            _ => return Ok(Plan::Skip),
        },
    };

    let audience = if observed.members_only {
        Audience::Members
    } else {
        Audience::Public
    };
    let body: Vec<ArchiveRun> = observed.body.iter().map(convert_run).collect();
    let mut attachments = convert_attachments(observed.attachment.as_ref(), true);

    let (candidate, is_new, changed, url_only_image_change) = match existing {
        None => {
            let mut post = ArchivePost::from_read(source.clone(), audience, seen, read);
            post.body = body;
            post.attachments = attachments;
            post.published.clone_from(&observed.published);
            (post, true, true, false)
        }
        Some(entry) => {
            let old = &entry.record;
            stabilize_unknowns(&mut attachments, &old.attachments);
            reuse_history_images(&mut attachments, &entry.history, &entry.missing);
            let mut post = old.clone();
            post.audience = audience;
            post.body = body;
            post.attachments = attachments;
            post.published.clone_from(&observed.published);
            post.observed = seen.max(old.observed);
            let _edited = post.merge(old);
            let changed = post.audience != old.audience
                || post.body != old.body
                || post.attachments != old.attachments
                || post.published != old.published;
            let url_only = post.body == old.body
                && same_structure_ignoring_images(&old.attachments, &post.attachments)
                && has_replaced_image_url(&old.attachments, &post.attachments);
            (post, false, changed, url_only)
        }
    };

    let post_id = candidate.id();
    let mut to_fetch = Vec::new();
    let mut seen_bases = HashSet::new();
    for (url_base, url) in pending_images(&candidate.attachments) {
        if !seen_bases.insert(url_base.clone()) {
            continue;
        }
        // Existing active/ended retry jobs keep their own retry schedule and budget across reads;
        // a previously Done job does not block fetching if a removed image URL is re-added.
        if !is_new
            && workspace
                .post_image_job(post_id, &url_base)?
                .is_some_and(|job| job.state != State::Done)
        {
            continue;
        }
        to_fetch.push((url_base, url));
    }

    if !is_new && !changed && to_fetch.is_empty() {
        return Ok(Plan::Unchanged);
    }

    if url_only_image_change && !to_fetch.is_empty() {
        let old_attachments = existing
            .expect("url_only_image_change requires an existing post")
            .record
            .attachments
            .clone();
        return Ok(Plan::UrlOnlyImageChange {
            candidate,
            old_attachments,
            to_fetch,
        });
    }

    Ok(Plan::Save {
        candidate,
        is_new,
        changed,
        to_fetch,
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
