//! Per-image retry jobs for community posts, under the `Retries` row in the Workspace.

use std::sync::{Mutex, MutexGuard};

use jiff::Timestamp;

use super::convert::{find_pending_url, set_image_file};
use super::http::{ImageError, ImageFetcher};
use crate::archive::post::image_name;
use crate::archive::{self, Archive, PostId};
use crate::index::Workspace;
use crate::index::posts::PostImageJob;
use crate::queue::{self, Failure, State};
use crate::youtube::Backoff;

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
                        Some(backoff),
                        now,
                    );
                }
            }
            workspace_guard.put_post_image_job(&job)?;
        }
        Err(error) => {
            apply_image_failure(&mut job, error, Some(backoff), now);
            lock(workspace).put_post_image_job(&job)?;
        }
    }
    Ok(ImageJobNext::Ran(job))
}

pub(super) fn record_initial_image_failure(
    workspace: &mut Workspace,
    backoff: Option<&Mutex<Backoff>>,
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
    backoff: Option<&Mutex<Backoff>>,
    now: Timestamp,
) {
    let detail = error.to_string();
    let failure = match error {
        ImageError::Limited(_) => {
            if let Some(backoff) = backoff {
                lock(backoff).throttled(now);
            }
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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
