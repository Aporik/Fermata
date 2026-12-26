use super::*;
use fermata_core::archive::{ChannelId, SourceId};
use fermata_core::rules::Condition;
use fermata_core::youtube::{
    catalog::{Request, Throttled, Transport, TransportError},
    playlists,
};
use std::collections::HashMap;

struct Paced<'a> {
    background: &'a Background,
    automatic: Option<(&'a Library, &'a str)>,
    /// A person waits for the next request, which goes at once.
    asked: bool,
    http: Http,
}

/// What a read that YouTube limits says.
const LIMITED: &str = "YouTube is limiting requests";

impl Transport for Paced<'_> {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        let asked = std::mem::take(&mut self.asked);
        let bg = self.background;
        let limited = || lock(&bg.backoff).until(Timestamp::now()).is_some();
        let stopped = || {
            bg.is_stopping()
                || self.automatic.is_some_and(|(library, id)| {
                    !bg.automation()
                        || !playlists::following(&lock(&library.workspace), id).unwrap_or(false)
                })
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
        self.paced(None, true)
    }

    /// `automatic` names the library and playlist of a read that following it started, which ends
    /// once automation goes off or the playlist is no longer followed.
    fn paced<'a>(&'a self, automatic: Option<(&'a Library, &'a str)>, asked: bool) -> Paced<'a> {
        Paced {
            background: self,
            automatic,
            asked,
            http: Http::default(),
        }
    }

    pub(crate) fn read_playlist(
        &self,
        library: &Library,
        downloads: &Downloads,
        id: &str,
        batch: Option<&Condition>,
    ) -> Result<Option<ChannelId>, String> {
        let source = SourceId::youtube(id);
        let old = playlists::current(&lock(&library.archive), &source).cloned();
        // A person who starts a batch waits for its first request.
        let mut transport = self.paced(batch.is_none().then_some((library, id)), batch.is_some());
        let playlist = playlists::confirmed(&mut transport, &source, old.as_ref())?;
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
            playlists::commit(&mut archive, &mut workspace, &playlist, batch)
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
            if !on {
                self.wait(generation, None);
                continue;
            }
            let now = Timestamp::now();
            let until = lock(&self.backoff).until(now);
            if until.is_some() {
                self.wait(generation, until);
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
