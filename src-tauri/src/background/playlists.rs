use super::*;
use fermata_core::archive::{ChannelId, SourceId};
use fermata_core::index::Workspace;
use fermata_core::rules::{self, Batch};
use fermata_core::youtube::{
    catalog::{Request, Throttled, Transport, TransportError},
    playlists,
};
use std::collections::HashMap;

struct Paced<'a> {
    background: &'a Background,
    /// `None` for a read that a person waits for, which stays wanted.
    read: Option<Read<'a>>,
    /// A person waits for the next request, which goes at once.
    asked: bool,
    http: Http,
}

/// What a background read is for, which decides whether it is still wanted.
#[derive(Clone, Copy)]
enum Read<'a> {
    /// Following playlist `id`, wanted while automation is on and the playlist followed.
    Follow(&'a Library, &'a str),
    /// The first playlist that a batch still reads, wanted until the batch no longer reads it.
    Batch(&'a Library, &'a Batch, &'a str),
}

impl<'a> Read<'a> {
    fn library(self) -> &'a Library {
        match self {
            Read::Follow(library, _) | Read::Batch(library, ..) => library,
        }
    }

    fn wanted(self, bg: &Background, workspace: &Workspace) -> bool {
        match self {
            Read::Follow(_, id) => {
                bg.automation() && playlists::following(workspace, id).unwrap_or(false)
            }
            Read::Batch(_, batch, id) => workspace
                .batch(batch.id)
                .is_ok_and(|now| now.is_some_and(|b| b.reading.iter().any(|p| p == id))),
        }
    }
}

/// What a read that YouTube limits says.
const LIMITED: &str = "YouTube is limiting requests";

impl Transport for Paced<'_> {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        let asked = std::mem::take(&mut self.asked);
        let (bg, read) = (self.background, self.read);
        let limited = || lock(&bg.backoff).until(Timestamp::now()).is_some();
        let stopped = || {
            bg.is_stopping()
                || read.is_some_and(|read| !read.wanted(bg, &lock(&read.library().workspace)))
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

/// What the playlist thread does next.
enum Next {
    Batch(Box<Batch>),
    Follow(String),
    Wait(Option<Timestamp>),
}

impl Background {
    /// Reads through the pacer for a read that a person waits for. Its first request takes
    /// [`fermata_core::youtube::Pacer::take_asked`], unless YouTube limits requests.
    pub(crate) fn asked_transport(&self) -> impl Transport + '_ {
        self.paced(None)
    }

    fn paced<'a>(&'a self, read: Option<Read<'a>>) -> Paced<'a> {
        Paced {
            background: self,
            read,
            // A person who starts a batch watches it read.
            asked: !matches!(read, Some(Read::Follow(..))),
            http: Http::default(),
        }
    }

    /// Reads and commits the playlist of `read`, unless it is no longer wanted once read. Returns
    /// the publisher's channel when the playlist changed.
    fn read_playlist(
        &self,
        library: &Library,
        downloads: &Downloads,
        read: Read<'_>,
    ) -> Result<Option<ChannelId>, String> {
        let (id, batch) = match read {
            Read::Follow(_, id) => (id, None),
            Read::Batch(_, batch, id) => (id, Some(batch)),
        };
        let source = SourceId::youtube(id);
        let old = playlists::current(&lock(&library.archive), &source).cloned();
        let playlist = playlists::confirmed(&mut self.paced(Some(read)), &source, old.as_ref())?;
        let jobs = {
            let mut archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            if !read.wanted(self, &workspace) {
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

    /// Reads the first playlist that `batch` still reads, and records the read in the batch. A
    /// limit, a quit, a disconnected Archive, or a stopped batch leaves nothing to record, so the
    /// read stays for later. Fails when recording fails.
    fn read_for_batch(
        &self,
        library: &Library,
        downloads: &Downloads,
        runtime: &ChannelRuntime,
        batch: &Batch,
    ) -> Result<(), String> {
        let Some(id) = batch.reading.first() else {
            return Ok(());
        };
        let read = Read::Batch(library, batch, id);
        let succeeded = match self.read_playlist(library, downloads, read) {
            Ok(_) => true,
            Err(_)
                if self.is_stopping()
                    || lock(&self.backoff).until(Timestamp::now()).is_some()
                    || !library.refresh_connection()
                    || !read.wanted(self, &lock(&library.workspace)) =>
            {
                return Ok(());
            }
            Err(e) => {
                eprintln!("playlist for batch {}: {e}", batch.id.0);
                false
            }
        };
        let jobs = {
            let archive = lock(&library.archive);
            let mut workspace = lock(&library.workspace);
            let now = Timestamp::now();
            rules::batch_read(&archive, &mut workspace, batch.id, id, succeeded, now)
        };
        let jobs = jobs.map_err(|e| e.to_string())?.unwrap_or_default();
        jobs.iter().for_each(diagnostics::queued);
        downloads.ended_all(library, jobs);
        self.wake();
        runtime.emit(ScanEventDto::Discovered {
            channel_id: batch.channel,
        });
        Ok(())
    }

    /// Reads followed playlist `id`, which waits an hour after a failure.
    fn read_followed(
        &self,
        library: &Library,
        downloads: &Downloads,
        runtime: &ChannelRuntime,
        retries: &mut HashMap<String, Timestamp>,
        id: String,
    ) {
        match self.read_playlist(library, downloads, Read::Follow(library, &id)) {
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

    /// A batch's playlist first, even with automation off, then a followed playlist that is due
    /// while automation is on. Nothing reads while YouTube limits requests.
    fn next_read(
        &self,
        library: &Library,
        on: bool,
        retries: &HashMap<String, Timestamp>,
        now: Timestamp,
    ) -> Result<Next, String> {
        let batch = (lock(&library.workspace).reading_batch()).map_err(|e| e.to_string())?;
        if batch.is_none() && !on {
            return Ok(Next::Wait(None));
        }
        if let Some(until) = lock(&self.backoff).until(now) {
            return Ok(Next::Wait(Some(until)));
        }
        if let Some(batch) = batch {
            return Ok(Next::Batch(Box::new(batch)));
        }
        let archive = lock(&library.archive);
        let workspace = lock(&library.workspace);
        Ok(match playlists::next(&archive, &workspace, retries) {
            Ok(Some((at, id))) if at <= now => Next::Follow(id),
            Ok(next) => Next::Wait(next.map(|(at, _)| at)),
            Err(e) => return Err(e.to_string()),
        })
    }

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
            let next = match self.next_read(library, on, &retries, now) {
                Ok(next) => next,
                Err(e) => {
                    eprintln!("playlist: {e}");
                    self.wait(generation, Some(now + RETRY));
                    continue;
                }
            };
            match next {
                Next::Wait(until) => self.wait(generation, until),
                _ if !library.refresh_connection() => {
                    self.wait(generation, Some(now + RECONNECT));
                }
                Next::Batch(batch) => {
                    if let Err(e) = self.read_for_batch(library, downloads, runtime, &batch) {
                        eprintln!("playlist for batch {}: {e}", batch.id.0);
                        // The read woke every thread, this one included.
                        let generation = self.snapshot().1;
                        self.wait(generation, Some(Timestamp::now() + RETRY));
                    }
                }
                Next::Follow(id) => {
                    self.read_followed(library, downloads, runtime, &mut retries, id)
                }
            }
        }
    }
}
