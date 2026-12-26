use super::*;
use fermata_core::archive::{ChannelId, SourceId};
use fermata_core::rules::{self, Batch, BatchId};
use fermata_core::youtube::{
    catalog::{Request, Throttled, Transport, TransportError},
    playlists,
};
use std::collections::HashMap;

struct Paced<'a> {
    background: &'a Background,
    read: Read<'a>,
    /// A person waits for the next request, which goes at once.
    asked: bool,
    http: Http,
}

/// What a read is for, which decides when it ends early.
#[derive(Clone, Copy)]
enum Read<'a> {
    /// A person waits for it.
    Asked,
    /// Following the playlist, which ends once automation goes off or it is no longer followed.
    Follow(&'a Library, &'a str),
    /// A batch, which ends once the batch no longer reads the playlist.
    Batch(&'a Library, BatchId, &'a str),
}

/// What a read that YouTube limits says.
const LIMITED: &str = "YouTube is limiting requests";

impl Transport for Paced<'_> {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        let asked = std::mem::take(&mut self.asked);
        let bg = self.background;
        let limited = || lock(&bg.backoff).until(Timestamp::now()).is_some();
        let read = self.read;
        let stopped = || {
            bg.is_stopping()
                || match read {
                    Read::Asked => false,
                    Read::Follow(library, id) => {
                        !bg.automation()
                            || !playlists::following(&lock(&library.workspace), id).unwrap_or(false)
                    }
                    Read::Batch(library, batch, id) => !reads(library, batch, id),
                }
        };
        if limited() {
            return Err(LIMITED.into());
        }
        let taken = if asked {
            bg.pacer.take_asked(&Timestamp::now, &stopped)
        } else {
            bg.pacer.take_page(&Timestamp::now, &stopped)
        };
        if !taken {
            return Err("playlist read paused".into());
        }
        // The slot can wait for probes, which may have hit a limit meanwhile.
        if limited() {
            return Err(LIMITED.into());
        }
        let now = Timestamp::now();
        let result = self.http.send(request);
        match &result {
            Ok(_) => lock(&bg.backoff).succeeded(now),
            Err(e) if e.is::<Throttled>() => {
                lock(&bg.backoff).throttled(now);
            }
            Err(_) => {}
        }
        result
    }
}

impl Background {
    /// Reads through the pacer for a read that a person waits for. Its first request takes
    /// [`fermata_core::youtube::Pacer::take_asked`], unless YouTube limits requests.
    pub(crate) fn asked_transport(&self) -> impl Transport + '_ {
        self.paced(Read::Asked)
    }

    fn paced<'a>(&'a self, read: Read<'a>) -> Paced<'a> {
        Paced {
            background: self,
            read,
            // A person who starts a batch watches it read.
            asked: !matches!(read, Read::Follow(..)),
            http: Http::default(),
        }
    }

    /// Reads playlist `id` for following it, or for `batch`.
    fn read_playlist(
        &self,
        library: &Library,
        downloads: &Downloads,
        id: &str,
        batch: Option<&Batch>,
    ) -> Result<Option<ChannelId>, String> {
        let source = SourceId::youtube(id);
        let old = playlists::current(&lock(&library.archive), &source).cloned();
        let read = match batch {
            Some(batch) => Read::Batch(library, batch.id, id),
            None => Read::Follow(library, id),
        };
        let playlist = playlists::confirmed(&mut self.paced(read), &source, old.as_ref())?;
        let jobs = {
            let mut archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            if batch.is_none()
                && !playlists::following(&workspace, id).map_err(|e| e.to_string())?
            {
                return Ok(None);
            }
            if playlists::current(&archive, &source) != old.as_ref() {
                return Err("playlist changed during read".into());
            }
            let condition = batch.map(|batch| &batch.condition);
            playlists::commit(&mut archive, &mut workspace, &playlist, condition)
        };
        // The queue transaction can succeed even if writing the playlist then fails.
        self.wake();
        let jobs = jobs.map_err(|e| e.to_string())?;
        if jobs.iter().any(|j| j.purpose == Purpose::Record)
            && let Some(recorder) = self.recorder.get().and_then(std::sync::Weak::upgrade)
        {
            recorder.wake();
        }
        jobs.iter().for_each(diagnostics::queued);
        downloads.ended_all(library, jobs);
        let publisher = (playlist.publisher.as_deref())
            .filter(|_| old.as_ref() != Some(&playlist))
            .and_then(|id| {
                let archive = lock(&library.archive);
                archive.catalog().channel_by_source(&SourceId::youtube(id))
            });
        Ok(publisher)
    }

    /// Reads the oldest playlist that a batch waits for, and records the read in the batch.
    /// Returns whether it recorded it, which a Workspace error prevents.
    fn read_for_batch(
        &self,
        library: &Library,
        downloads: &Downloads,
        runtime: &ChannelRuntime,
        batch: &Batch,
    ) -> bool {
        let Some(id) = batch.reading.first() else {
            return true;
        };
        let read = match self.read_playlist(library, downloads, id, Some(batch)) {
            Ok(_) => true,
            // A limit or a stop leaves the read for later.
            Err(_)
                if self.is_stopping() || lock(&self.backoff).until(Timestamp::now()).is_some() =>
            {
                return true;
            }
            Err(e) => {
                eprintln!("playlist for batch {}: {e}", batch.id.0);
                false
            }
        };
        let recorded = {
            let archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            rules::batch_read(
                &archive,
                &mut workspace,
                batch.id,
                id,
                read,
                Timestamp::now(),
            )
        };
        match recorded {
            Ok(jobs) => {
                let jobs = jobs.unwrap_or_default();
                jobs.iter().for_each(diagnostics::queued);
                downloads.ended_all(library, jobs);
                self.wake();
                runtime.emit(ScanEventDto::Discovered {
                    channel_id: batch.channel,
                });
                true
            }
            Err(e) => {
                eprintln!("playlist for batch {}: {e}", batch.id.0);
                false
            }
        }
    }

    /// Reads the playlists that batches wait for, then, while automation is on, the followed ones
    /// as they come due.
    pub(super) fn follow(
        &self,
        library: &Library,
        downloads: &Downloads,
        runtime: &ChannelRuntime,
    ) {
        let mut retries = HashMap::new();
        while !self.is_stopping() {
            let (state, generation) = self.snapshot();
            let on = state.automation;
            drop(state);
            let now = Timestamp::now();
            let batch = match lock(&library.workspace).reading_batch() {
                Ok(batch) => batch,
                Err(e) => {
                    eprintln!("playlist batches: {e}");
                    self.wait(generation, Some(now + RETRY));
                    continue;
                }
            };
            if batch.is_none() && !on {
                self.wait(generation, None);
                continue;
            }
            let until = lock(&self.backoff).until(now);
            if until.is_some() {
                self.wait(generation, until);
                continue;
            }
            if let Some(batch) = batch {
                if !library.refresh_connection() {
                    self.wait(generation, Some(now + RECONNECT));
                } else if !self.read_for_batch(library, downloads, runtime, &batch) {
                    self.wait(generation, Some(now + RETRY));
                }
                continue;
            }
            let next = {
                let archive = lock(&library.archive);
                let workspace = lock(&library.workspace);
                playlists::next(&archive, &workspace, &retries)
            };
            match next {
                Ok(Some((at, id))) if at <= now => {
                    if !library.refresh_connection() {
                        self.wait(generation, Some(now + RECONNECT));
                        continue;
                    }
                    match self.read_playlist(library, downloads, &id, None) {
                        Err(e) => {
                            eprintln!("playlist: {e}");
                            retries.insert(id, Timestamp::now() + SignedDuration::from_hours(1));
                        }
                        Ok(publisher) => {
                            retries.remove(&id);
                            if let Some(channel_id) = publisher {
                                runtime.emit(ScanEventDto::Discovered { channel_id });
                            }
                        }
                    }
                }
                Ok(next) => self.wait(generation, next.map(|(at, _)| at)),
                Err(_) => self.wait(generation, Some(now + RETRY)),
            }
        }
    }
}

/// Whether batch `id` still reads playlist `playlist`.
fn reads(library: &Library, id: BatchId, playlist: &str) -> bool {
    let batch = lock(&library.workspace).batch(id);
    batch.is_ok_and(|batch| batch.is_some_and(|b| b.reading.iter().any(|p| p == playlist)))
}
