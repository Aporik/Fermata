//! Collects, compares, and saves community posts and their images into the Archive.
//!
//! Each post saves with its body even when an image fails, and pending images retry alone under
//! the `Retries` row in the Workspace.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use jiff::Timestamp;
use serde_json::{Value, json};

use super::http::{ImageError, ImageFetcher};
use super::{Attachment, Post, without_size};
use crate::archive::post::{
    Audience, Choice, Image as ArchiveImage, Link, Original, PollKind, Post as ArchivePost,
    PostAttachment, Run as ArchiveRun, image_name,
};
use crate::archive::{self, Archive, ChannelId, PostId, Published, SourceId};
use crate::index::Workspace;
use crate::index::posts::PostImageJob;
use crate::queue::{self, Failure, State};
use crate::youtube::Backoff;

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
    all_pages: bool,
    token: Option<String>,
    seen_tokens: HashSet<String>,
    done: bool,
}

impl PageScan {
    pub fn first_page(owner: ChannelId, source: SourceId) -> Self {
        Self {
            owner,
            source,
            all_pages: false,
            token: None,
            seen_tokens: HashSet::new(),
            done: false,
        }
    }

    pub fn all_pages(owner: ChannelId, source: SourceId) -> Self {
        Self {
            owner,
            source,
            all_pages: true,
            token: None,
            seen_tokens: HashSet::new(),
            done: false,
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

        let mut outcome = PageOutcome {
            observed: page.posts.len(),
            ..PageOutcome::default()
        };
        for post in &page.posts {
            if stop() {
                break;
            }
            let saved = save_observed_post(
                self.owner, post, seen, images, archive, workspace, backoff, stop,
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
pub fn save_observed_post(
    owner: ChannelId,
    observed: &Post,
    seen: Timestamp,
    images: &mut impl ImageFetcher,
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    backoff: &Mutex<Backoff>,
    stop: &dyn Fn() -> bool,
) -> Result<SavedPost, CollectError> {
    let source = SourceId::youtube(&observed.id);
    let plan = {
        let archive_guard = lock(archive);
        let workspace_guard = lock(workspace);
        plan_save(
            &archive_guard,
            &workspace_guard,
            owner,
            &source,
            observed,
            seen,
        )?
    };
    let Plan::Save {
        mut candidate,
        is_new,
        changed,
        url_only_image_change,
        to_fetch,
    } = plan
    else {
        return Ok(SavedPost {
            kind: PostChange::Skipped,
            images_saved: 0,
            images_failed: 0,
        });
    };

    if !is_new && !changed && to_fetch.is_empty() {
        return Ok(SavedPost {
            kind: PostChange::Unchanged,
            images_saved: 0,
            images_failed: 0,
        });
    }

    let post_id = candidate.id();
    let mut images_saved = 0;
    let mut images_failed = 0;

    if url_only_image_change {
        // Fetch replaced image URLs before saving so identical bytes produce no history revision.
        let mut payloads: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut failed: Vec<(String, String, ImageError)> = Vec::new();
        for (url_base, url) in &to_fetch {
            if stop() {
                break;
            }
            if lock(backoff).until(seen).is_some() {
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
                Err(error) => {
                    images_failed += 1;
                    failed.push((url_base.clone(), url.clone(), error));
                }
            }
        }
        let payload_slices: Vec<&[u8]> = payloads.values().map(Vec::as_slice).collect();
        let mut archive_guard = lock(archive);
        let mut workspace_guard = lock(workspace);
        let _saved =
            archive_guard.save_post(owner, &candidate, &payload_slices, &mut workspace_guard)?;
        for (url_base, url, error) in failed {
            record_initial_image_failure(
                &mut workspace_guard,
                backoff,
                post_id,
                &url_base,
                &url,
                error,
                seen,
            )?;
        }
        // Any remaining unfetched URLs (e.g. stopped early or backed off) stay queued.
        for (url_base, url) in &to_fetch {
            if has_pending_image(&candidate.attachments, url_base) {
                workspace_guard.ensure_post_image_job(post_id, url_base, url, seen)?;
            }
        }
        return Ok(SavedPost {
            kind: PostChange::Updated,
            images_saved,
            images_failed,
        });
    }

    // Save the post with its body immediately (with new images pending) and register waiting
    // image jobs, so an exit or failure between two images leaves the post and earlier images
    // intact and lets the next launch finish only the remaining ones.
    {
        let mut archive_guard = lock(archive);
        let mut workspace_guard = lock(workspace);
        if is_new || changed {
            let _saved = archive_guard.save_post(owner, &candidate, &[], &mut workspace_guard)?;
        }
        for (url_base, url) in &to_fetch {
            workspace_guard.ensure_post_image_job(post_id, url_base, url, seen)?;
        }
    }

    for (url_base, url) in &to_fetch {
        if stop() {
            break;
        }
        if lock(backoff).until(seen).is_some() {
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
                    let _saved = archive_guard.save_post(
                        owner,
                        &updated,
                        &[bytes.as_slice()],
                        &mut workspace_guard,
                    )?;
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
                    backoff,
                    post_id,
                    url_base,
                    url,
                    error,
                    seen,
                )?;
                images_failed += 1;
            }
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

/// What [`run_next_image_job`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageJobNext {
    Ran(PostImageJob),
    At(Timestamp),
    Idle,
}

/// Claims and runs one due pending post-image retry job under the `Retries` row.
pub fn run_next_image_job(
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    backoff: &Mutex<Backoff>,
    images: &mut impl ImageFetcher,
    clock: impl Fn() -> Timestamp,
) -> Result<ImageJobNext, crate::index::Error> {
    let started = clock();
    if let Some(until) = lock(backoff).until(started) {
        let next = lock(workspace).next_post_image_job_at()?;
        return Ok(match next {
            Some(at) => ImageJobNext::At(at.max(until)),
            None => ImageJobNext::Idle,
        });
    }

    let mut job = {
        let mut workspace_guard = lock(workspace);
        let Some(mut job) = workspace_guard.due_post_image_job(started)? else {
            return Ok(match workspace_guard.next_post_image_job_at()? {
                Some(at) => ImageJobNext::At(at),
                None => ImageJobNext::Idle,
            });
        };
        job.state = State::Running;
        job.attempts += 1;
        workspace_guard.put_post_image_job(&job)?;
        job
    };

    let fetch_url = {
        let archive_guard = lock(archive);
        archive_guard
            .catalog()
            .posts
            .get(&job.post)
            .and_then(|entry| find_pending_url(&entry.record.attachments, &job.url_base))
    };
    let Some(fetch_url) = fetch_url else {
        job.state = State::Done;
        job.at = None;
        job.failure = None;
        job.detail = None;
        lock(workspace).put_post_image_job(&job)?;
        return Ok(ImageJobNext::Ran(job));
    };

    let fetched = images.fetch(&fetch_url);
    let now = clock();
    match fetched {
        Ok(bytes) => {
            lock(backoff).succeeded(started);
            let name = image_name(&bytes);
            let mut archive_guard = lock(archive);
            let mut workspace_guard = lock(workspace);
            let existing = archive_guard
                .catalog()
                .posts
                .get(&job.post)
                .map(|entry| (entry.owner, entry.record.clone()));
            let save_result = if let Some((owner, mut updated)) = existing {
                if set_image_file(&mut updated.attachments, &job.url_base, &name) {
                    updated.observed = now.max(updated.observed);
                    archive_guard
                        .save_post(owner, &updated, &[bytes.as_slice()], &mut workspace_guard)
                        .map(|_| ())
                } else {
                    Ok(())
                }
            } else {
                Ok(())
            };
            match save_result {
                Ok(()) => {
                    job.state = State::Done;
                    job.at = None;
                    job.failure = None;
                    job.detail = None;
                }
                Err(archive::Error::Disconnected(_)) => {
                    job.attempts = job.attempts.saturating_sub(1);
                    job.state = State::Waiting;
                    job.at = Some(now);
                }
                Err(error) => {
                    apply_image_failure(
                        &mut job,
                        ImageError::Transient(error.to_string()),
                        backoff,
                        now,
                    );
                }
            }
            workspace_guard.put_post_image_job(&job)?;
        }
        Err(error) => {
            apply_image_failure(&mut job, error, backoff, now);
            lock(workspace).put_post_image_job(&job)?;
        }
    }
    Ok(ImageJobNext::Ran(job))
}

fn record_initial_image_failure(
    workspace: &mut Workspace,
    backoff: &Mutex<Backoff>,
    post: PostId,
    url_base: &str,
    url: &str,
    error: ImageError,
    now: Timestamp,
) -> Result<(), crate::index::Error> {
    let mut job = workspace.ensure_post_image_job(post, url_base, url, now)?;
    job.state = State::Running;
    job.attempts += 1;
    apply_image_failure(&mut job, error, backoff, now);
    workspace.put_post_image_job(&job)
}

fn apply_image_failure(
    job: &mut PostImageJob,
    error: ImageError,
    backoff: &Mutex<Backoff>,
    now: Timestamp,
) {
    let detail = error.to_string();
    let failure = match error {
        ImageError::Limited(_) => {
            lock(backoff).throttled(now);
            job.attempts = job.attempts.saturating_sub(1);
            job.failure = Some(Failure::Limited);
            job.detail = Some(detail);
            job.state = State::Waiting;
            job.at = Some(now);
            return;
        }
        ImageError::Unavailable(_) => Failure::Unavailable,
        ImageError::Transient(_) => Failure::Other,
        ImageError::Unsupported(_) => Failure::Unsupported,
    };
    job.failure = Some(failure);
    job.detail = Some(detail);
    let retry = match failure {
        Failure::Unsupported => None,
        Failure::Unavailable => {
            let first = *job.first_failure.get_or_insert(now);
            queue::next_retry(failure, job.attempts, first, now, "")
        }
        Failure::Other => {
            let first = *job.first_failure.get_or_insert(now);
            let seed = format!(
                "{}:post_image:{}:{}:{}",
                job.post, job.url_base, job.round, job.attempts
            );
            queue::next_retry(failure, job.attempts, first, now, &seed)
        }
        _ => None,
    };
    match retry {
        Some(at) => {
            job.state = State::Waiting;
            job.at = Some(at);
        }
        None => {
            job.state = State::Ended;
            job.at = None;
        }
    }
}

enum Plan {
    Skip,
    Save {
        candidate: ArchivePost,
        is_new: bool,
        changed: bool,
        url_only_image_change: bool,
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

    let (mut candidate, is_new, changed, url_only_image_change) = match existing {
        None => {
            let mut post = ArchivePost::new(source.clone(), audience, seen);
            post.body = body;
            post.attachments = attachments;
            post.published.clone_from(&observed.published);
            (post, true, true, false)
        }
        Some(entry) => {
            let old = &entry.record;
            stabilize_unknowns(&mut attachments, &old.attachments);
            let mut post = old.clone();
            post.audience = audience;
            post.body = body;
            post.attachments = attachments;
            post.published.clone_from(&observed.published);
            post.observed = seen.max(old.observed);
            carry_forward(&mut post, old);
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
        // Existing retry jobs keep their own retry schedule and budget across reads.
        if !is_new && workspace.post_image_job(post_id, &url_base)?.is_some() {
            continue;
        }
        to_fetch.push((url_base, url));
    }

    // Never keep a stale `observed` timestamp if nothing actually changed.
    if !is_new && !changed && to_fetch.is_empty() {
        candidate.observed = existing.unwrap().record.observed;
    }

    Ok(Plan::Save {
        candidate,
        is_new,
        changed,
        url_only_image_change: url_only_image_change && !to_fetch.is_empty(),
        to_fetch,
    })
}

fn convert_run(run: &super::Run) -> ArchiveRun {
    let non_empty = |value: &Option<String>| {
        value
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let link = non_empty(&run.video)
        .map(|video| Link::Video { video })
        .or_else(|| non_empty(&run.channel).map(|channel| Link::Channel { channel }))
        .or_else(|| non_empty(&run.hashtag).map(|hashtag| Link::Hashtag { hashtag }))
        .or_else(|| non_empty(&run.playlist).map(|playlist| Link::Playlist { playlist }))
        .or_else(|| non_empty(&run.url).map(|url| Link::Site { url }));
    ArchiveRun {
        text: run.text.clone(),
        bold: run.bold,
        italic: run.italics,
        link,
    }
}

fn convert_attachments(attachment: Option<&Attachment>, allow_repost: bool) -> Vec<PostAttachment> {
    let Some(attachment) = attachment else {
        return Vec::new();
    };
    match attachment {
        Attachment::Images(images) => images
            .iter()
            .filter(|image| !image.url.is_empty())
            .map(|image| {
                PostAttachment::Image(ArchiveImage {
                    url: image.url.clone(),
                    file: None,
                })
            })
            .collect(),
        Attachment::Video { id, title } => {
            let video = id.as_deref().filter(|s| !s.is_empty()).map(str::to_owned);
            let title = (!title.is_empty()).then(|| title.clone());
            if video.is_some() || title.is_some() {
                vec![PostAttachment::Video { video, title }]
            } else {
                vec![PostAttachment::Unknown {
                    kind: "videoRenderer".into(),
                    raw: json!({}),
                }]
            }
        }
        Attachment::Poll {
            kind,
            choices,
            total_votes,
        } => {
            if choices.is_empty() {
                return vec![PostAttachment::Unknown {
                    kind: "pollRenderer".into(),
                    raw: json!({}),
                }];
            }
            vec![PostAttachment::Poll {
                kind: match kind {
                    super::PollKind::Text => PollKind::Text,
                    super::PollKind::Image => PollKind::Image,
                },
                choices: choices
                    .iter()
                    .map(|choice| Choice {
                        text: choice.text.clone(),
                        image: choice
                            .image
                            .as_ref()
                            .filter(|i| !i.url.is_empty())
                            .map(|i| ArchiveImage {
                                url: i.url.clone(),
                                file: None,
                            }),
                        percentage: choice
                            .percentage
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                    })
                    .collect(),
                total: total_votes
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            }]
        }
        Attachment::Quiz { raw, .. } => vec![PostAttachment::Unknown {
            kind: "quizRenderer".into(),
            raw: raw.clone(),
        }],
        Attachment::Playlist { raw, .. } => vec![PostAttachment::Unknown {
            kind: "playlistRenderer".into(),
            raw: raw.clone(),
        }],
        Attachment::Repost(original) if allow_repost => {
            vec![PostAttachment::Repost(Original {
                post: original.id.clone(),
                author: original
                    .author
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                name: original
                    .author_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                body: original.body.iter().map(convert_run).collect(),
                attachments: convert_attachments(original.attachment.as_ref(), false),
                published: original.published.clone(),
            })]
        }
        Attachment::Repost(original) => vec![PostAttachment::Unknown {
            kind: "sharedPostRenderer".into(),
            raw: json!({ "postId": original.id }),
        }],
        Attachment::Unknown { kind, content } => vec![PostAttachment::Unknown {
            kind: if kind.is_empty() {
                "unknown".into()
            } else {
                kind.clone()
            },
            raw: content.clone(),
        }],
    }
}

/// Keeps the previously saved raw JSON of an `Unknown` attachment (including `quizRenderer` and
/// `playlistRenderer`) when its content did not count as an edit, so `Archive::save_post` does
/// not write a history revision on count or token churn.
fn stabilize_unknowns(new: &mut [PostAttachment], old: &[PostAttachment]) {
    if new.len() != old.len() {
        return;
    }
    for (new_att, old_att) in new.iter_mut().zip(old) {
        match (new_att, old_att) {
            (
                PostAttachment::Unknown {
                    kind: new_kind,
                    raw: new_raw,
                },
                PostAttachment::Unknown {
                    kind: old_kind,
                    raw: old_raw,
                },
            ) if new_kind == old_kind => {
                let parsed_old = super::attachment(old_raw);
                let parsed_new = super::attachment(new_raw);
                if !super::attachment_edited(&parsed_old, &parsed_new) {
                    new_raw.clone_from(old_raw);
                }
            }
            (PostAttachment::Repost(new_orig), PostAttachment::Repost(old_orig))
                if new_orig.post == old_orig.post =>
            {
                stabilize_unknowns(&mut new_orig.attachments, &old_orig.attachments);
            }
            _ => {}
        }
    }
}

/// Mirrors `ArchivePost::merge` carry-forward rules so we can tell before saving whether anything
/// changed and which image URLs already have a saved file.
fn carry_forward(new: &mut ArchivePost, old: &ArchivePost) {
    let mut saved: HashMap<String, String> = HashMap::new();
    collect_saved_images(&old.attachments, &mut saved);
    apply_saved_images(&mut new.attachments, &saved);
    retain_date(&mut new.published, &old.published);
    retain_details(&mut new.attachments, &old.attachments);
}

fn collect_saved_images(attachments: &[PostAttachment], saved: &mut HashMap<String, String>) {
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => {
                if let Some(file) = &image.file {
                    saved.insert(without_size(&image.url).to_owned(), file.clone());
                }
            }
            PostAttachment::Poll { choices, .. } => {
                for image in choices.iter().filter_map(|c| c.image.as_ref()) {
                    if let Some(file) = &image.file {
                        saved.insert(without_size(&image.url).to_owned(), file.clone());
                    }
                }
            }
            PostAttachment::Repost(original) => {
                collect_saved_images(&original.attachments, saved);
            }
            _ => {}
        }
    }
}

fn apply_saved_images(attachments: &mut [PostAttachment], saved: &HashMap<String, String>) {
    let retain = |image: &mut ArchiveImage| {
        if image.file.is_none()
            && let Some(file) = saved.get(without_size(&image.url))
        {
            image.file = Some(file.clone());
        }
    };
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => retain(image),
            PostAttachment::Poll { choices, .. } => {
                for image in choices.iter_mut().filter_map(|c| c.image.as_mut()) {
                    retain(image);
                }
            }
            PostAttachment::Repost(original) => {
                apply_saved_images(&mut original.attachments, saved)
            }
            _ => {}
        }
    }
}

fn retain_date(new: &mut Option<Published>, old: &Option<Published>) {
    if let Some(date) = old
        && new.as_ref().is_none_or(|d| {
            !matches!(d, Published::Exact { .. }) && d.precision() <= date.precision()
        })
    {
        new.clone_from(old);
    }
}

fn retain_details(new: &mut [PostAttachment], old: &[PostAttachment]) {
    use PostAttachment::*;
    for (new_att, old_att) in new.iter_mut().zip(old) {
        match (new_att, old_att) {
            (
                Video { video, title },
                Video {
                    video: id,
                    title: last,
                },
            ) if video.is_none() || video == id => {
                if video.is_none() && id.is_some() {
                    video.clone_from(id);
                    if last.is_some() {
                        title.clone_from(last);
                    }
                } else if title.is_none() {
                    title.clone_from(last);
                }
            }
            (Repost(new_orig), Repost(old_orig)) if new_orig.post == old_orig.post => {
                if new_orig.author.is_none() {
                    new_orig.author.clone_from(&old_orig.author);
                }
                if new_orig.name.is_none() {
                    new_orig.name.clone_from(&old_orig.name);
                }
                retain_date(&mut new_orig.published, &old_orig.published);
                retain_details(&mut new_orig.attachments, &old_orig.attachments);
            }
            (
                Poll {
                    kind,
                    choices,
                    total,
                },
                Poll {
                    kind: prev_kind,
                    choices: prev_choices,
                    total: prev_total,
                },
            ) if kind == prev_kind && same_choice_structure(choices, prev_choices) => {
                if total.is_none() {
                    total.clone_from(prev_total);
                }
                for (choice, old_choice) in choices.iter_mut().zip(prev_choices) {
                    if choice.percentage.is_none() {
                        choice.percentage.clone_from(&old_choice.percentage);
                    }
                }
            }
            _ => {}
        }
    }
}

fn same_choice_structure(a: &[Choice], b: &[Choice]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.text == y.text && x.image.is_some() == y.image.is_some())
}

fn same_structure_ignoring_images(old: &[PostAttachment], new: &[PostAttachment]) -> bool {
    use PostAttachment::*;
    old.len() == new.len()
        && old.iter().zip(new).all(|(a, b)| match (a, b) {
            (Image(_), Image(_)) => true,
            (
                Poll {
                    kind: x,
                    choices: a,
                    ..
                },
                Poll {
                    kind: y,
                    choices: b,
                    ..
                },
            ) => x == y && same_choice_structure(a, b),
            (Repost(a), Repost(b)) => {
                a.post == b.post
                    && a.body == b.body
                    && same_structure_ignoring_images(&a.attachments, &b.attachments)
            }
            (Video { video: a, .. }, Video { video: b, .. }) => {
                a.is_none() || b.is_none() || a == b
            }
            _ => a == b,
        })
}

fn has_replaced_image_url(old: &[PostAttachment], new: &[PostAttachment]) -> bool {
    use PostAttachment::*;
    old.iter().zip(new).any(|(a, b)| match (a, b) {
        (Image(a), Image(b)) => {
            a.file.is_some() && b.file.is_none() && without_size(&a.url) != without_size(&b.url)
        }
        (Poll { choices: a, .. }, Poll { choices: b, .. }) => a.iter().zip(b).any(|(x, y)| {
            matches!(
                (&x.image, &y.image),
                (Some(xi), Some(yi))
                    if xi.file.is_some()
                        && yi.file.is_none()
                        && without_size(&xi.url) != without_size(&yi.url)
            )
        }),
        (Repost(a), Repost(b)) => has_replaced_image_url(&a.attachments, &b.attachments),
        _ => false,
    })
}

fn pending_images(attachments: &[PostAttachment]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) if image.file.is_none() => {
                found.push((without_size(&image.url).to_owned(), image.url.clone()));
            }
            PostAttachment::Poll { choices, .. } => {
                for image in choices.iter().filter_map(|c| c.image.as_ref()) {
                    if image.file.is_none() {
                        found.push((without_size(&image.url).to_owned(), image.url.clone()));
                    }
                }
            }
            PostAttachment::Repost(original) => {
                found.extend(pending_images(&original.attachments));
            }
            _ => {}
        }
    }
    found
}

fn find_pending_url(attachments: &[PostAttachment], url_base: &str) -> Option<String> {
    pending_images(attachments)
        .into_iter()
        .find(|(base, _)| base == url_base)
        .map(|(_, url)| url)
}

fn has_pending_image(attachments: &[PostAttachment], url_base: &str) -> bool {
    find_pending_url(attachments, url_base).is_some()
}

fn set_image_file(attachments: &mut [PostAttachment], url_base: &str, file: &str) -> bool {
    let mut changed = false;
    for attachment in attachments {
        match attachment {
            PostAttachment::Image(image) => {
                if image.file.is_none() && without_size(&image.url) == url_base {
                    image.file = Some(file.to_owned());
                    changed = true;
                }
            }
            PostAttachment::Poll { choices, .. } => {
                for image in choices.iter_mut().filter_map(|c| c.image.as_mut()) {
                    if image.file.is_none() && without_size(&image.url) == url_base {
                        image.file = Some(file.to_owned());
                        changed = true;
                    }
                }
            }
            PostAttachment::Repost(original) => {
                changed |= set_image_file(&mut original.attachments, url_base, file);
            }
            _ => {}
        }
    }
    changed
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
