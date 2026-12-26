//! Pending post-image retries and one-time Posts tab batches run by the job thread.

use std::sync::Arc;

use fermata_core::archive::{ChannelId, Error as ArchiveError, SourceId};
use fermata_core::youtube::catalog::members::{SignedBrowse, SignedIn};
use fermata_core::youtube::catalog::{Http, Throttled, Transport};
use fermata_core::youtube::posts::collect::{
    CollectError, ImageJobNext, PageScan, run_next_image_job,
};
use jiff::Timestamp;

use super::{Background, RECONNECT, RETRY};
use crate::channels::{ChannelRuntime, ScanEventDto};
use crate::media::{Library, lock};

pub(super) enum Work {
    Ran,
    Wait(Option<Timestamp>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Anonymous,
    Members,
}

struct OneTimePosts {
    owner: ChannelId,
    source: SourceId,
    phase: Phase,
    scan: PageScan,
    /// The person who started the batch waits for its next request, which goes at once.
    asked: bool,
}

#[derive(Default)]
pub(super) struct Runner {
    http: Http,
    one_time: Option<OneTimePosts>,
}

impl Runner {
    /// Runs one pending post-image retry or one page of a one-time Posts batch (from
    /// `start_batch` with `Kind::Posts`), respecting the InnerTube pacer, channel claims, and
    /// anonymous/signed-in backoffs.
    pub(super) fn step(
        &mut self,
        background: &Background,
        library: &Arc<Library>,
        runtime: &Arc<ChannelRuntime>,
        signed_in: &SignedIn,
    ) -> Work {
        match run_next_image_job(
            &library.archive,
            &library.workspace,
            &background.backoff,
            &mut self.http,
            Timestamp::now,
        ) {
            Ok(ImageJobNext::Ran(_)) => return Work::Ran,
            Ok(ImageJobNext::At(at)) => {
                return match self.step_one_time(background, library, runtime, signed_in) {
                    Work::Ran => Work::Ran,
                    Work::Wait(other) => Work::Wait(Some(other.map_or(at, |o| o.min(at)))),
                };
            }
            Ok(ImageJobNext::Idle) => {}
            Err(error) => eprintln!("post_images: {error}"),
        }
        self.step_one_time(background, library, runtime, signed_in)
    }

    fn step_one_time(
        &mut self,
        background: &Background,
        library: &Arc<Library>,
        runtime: &Arc<ChannelRuntime>,
        signed_in: &SignedIn,
    ) -> Work {
        let now = Timestamp::now();
        let pending = match lock(&library.workspace).pending_posts_one_time() {
            Ok(pending) => pending,
            Err(error) => {
                eprintln!("posts_batch: {error}");
                return Work::Wait(Some(now + RETRY));
            }
        };
        // Removing its channel ends a batch.
        (self.one_time).take_if(|active| !pending.contains(&active.source));
        if self.one_time.is_none() {
            for source in pending {
                let owner = lock(&library.archive).catalog().channel_by_source(&source);
                if let Some(owner) = owner {
                    self.one_time = Some(OneTimePosts {
                        owner,
                        source: source.clone(),
                        phase: Phase::Anonymous,
                        scan: PageScan::all_pages(owner, source),
                        asked: true,
                    });
                    break;
                }
                finish_one_time(library, &source);
            }
        }
        let Some(mut active) = self.one_time.take() else {
            return Work::Wait(None);
        };
        match active.phase {
            Phase::Anonymous => {
                if let Some(until) = lock(&background.backoff).until(now) {
                    self.one_time = Some(active);
                    return Work::Wait(Some(until));
                }
            }
            Phase::Members => {
                if !signed_in.is_signed_in() {
                    finish_one_time(library, &active.source);
                    return Work::Ran;
                }
                if let Some(until) = signed_in.until(now) {
                    self.one_time = Some(active);
                    return Work::Wait(Some(until));
                }
            }
        }
        let Some(next_req) = active.scan.next_request() else {
            finish_one_time(library, &active.source);
            return Work::Ran;
        };
        let Some(_claim) = runtime.claim(library, active.owner) else {
            self.one_time = Some(active);
            return Work::Wait(Some(now + background.pacer.mode().spacing()));
        };
        let stopped = || background.is_stopping();
        let taken = if std::mem::take(&mut active.asked) {
            background.pacer.take_asked(&Timestamp::now, &stopped)
        } else {
            background.pacer.take_page(&Timestamp::now, &stopped)
        };
        if !taken {
            self.one_time = Some(active);
            return Work::Wait(None);
        }
        let now = Timestamp::now();
        let body = match active.phase {
            Phase::Members => {
                let mut sent = 0;
                match signed_in.send_browse(next_req.body(), now, &mut sent) {
                    SignedBrowse::Ok(body) => body,
                    SignedBrowse::SignedOut | SignedBrowse::NotFound => {
                        finish_one_time(library, &active.source);
                        return Work::Ran;
                    }
                    SignedBrowse::Stopped(_) => {
                        self.one_time = Some(active);
                        return Work::Wait(signed_in.until(Timestamp::now()));
                    }
                    SignedBrowse::Failed(error) => {
                        eprintln!("posts_batch: {error}");
                        finish_one_time(library, &active.source);
                        return Work::Ran;
                    }
                }
            }
            Phase::Anonymous => {
                let request = next_req.to_catalog_request();
                match self.http.send(&request) {
                    Ok(body) => {
                        lock(&background.backoff).succeeded(now);
                        body
                    }
                    Err(error) if error.is::<Throttled>() => {
                        let until = lock(&background.backoff).throttled(Timestamp::now());
                        self.one_time = Some(active);
                        return Work::Wait(Some(until));
                    }
                    Err(error) => {
                        eprintln!("posts_batch: {error}");
                        finish_one_time(library, &active.source);
                        return Work::Ran;
                    }
                }
            }
        };
        let outcome = active.scan.apply_page(
            &body,
            now,
            &mut self.http,
            &library.archive,
            &library.workspace,
            &background.backoff,
            &|| background.is_stopping(),
        );
        match outcome {
            Ok(outcome) => {
                if outcome.created + outcome.updated > 0 {
                    runtime.emit(ScanEventDto::Discovered {
                        channel_id: active.owner,
                    });
                }
                if background.is_stopping() {
                    // Keep `one_time = 1` in the Workspace so the next launch finishes the batch.
                    self.one_time = Some(active);
                    return Work::Wait(None);
                }
                if outcome.has_more {
                    self.one_time = Some(active);
                } else if active.phase == Phase::Anonymous {
                    let has_members = lock(&library.workspace)
                        .source_has_members_feed(&active.source)
                        .unwrap_or(false);
                    if has_members && signed_in.is_signed_in() {
                        let scan = PageScan::all_pages(active.owner, active.source.clone());
                        self.one_time = Some(OneTimePosts {
                            owner: active.owner,
                            source: active.source,
                            phase: Phase::Members,
                            scan,
                            asked: false,
                        });
                    } else {
                        finish_one_time(library, &active.source);
                    }
                } else {
                    finish_one_time(library, &active.source);
                }
            }
            Err(CollectError::Archive(ArchiveError::Disconnected(_))) => {
                self.one_time = Some(active);
                return Work::Wait(Some(Timestamp::now() + RECONNECT));
            }
            Err(error) => {
                eprintln!("posts_batch: {error}");
                finish_one_time(library, &active.source);
            }
        }
        Work::Ran
    }
}

fn finish_one_time(library: &Library, source: &SourceId) {
    if let Err(error) = lock(&library.workspace).clear_posts_one_time(source) {
        eprintln!("posts_batch: {error}");
    }
}
