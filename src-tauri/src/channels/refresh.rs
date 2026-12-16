use std::collections::{HashMap, VecDeque, hash_map::Entry};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use std::thread;

use fermata_core::archive::{ChannelId, SourceId};
use fermata_core::channels;
use fermata_core::youtube::catalog::{self, Http, Scan, ScanMode, Transport};
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel as Events;

use super::{count, error};
use crate::media::{Library, lock};

#[derive(Clone, Serialize, Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ScanEventDto {
    Started {
        channel_id: ChannelId,
        source: SourceId,
        full: bool,
    },
    Progress {
        channel_id: ChannelId,
        source: SourceId,
        pages: u32,
        observed: u32,
        created: u32,
        updated: u32,
        skipped: u32,
        feed_error: Option<String>,
        index_stale: bool,
    },
    Finished {
        channel_id: ChannelId,
        source: SourceId,
    },
    Failed {
        channel_id: ChannelId,
        source: SourceId,
        error: String,
    },
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RefreshStatusDto {
    pub paused: bool,
    pub discovery_requests: u32,
    pub active: Vec<ChannelId>,
}

#[derive(Default)]
pub struct ChannelRuntime {
    active: Mutex<HashMap<ChannelId, ActiveScanState>>,
    listeners: Mutex<Vec<Events<ScanEventDto>>>,
    paused: AtomicBool,
    discovery_requests: AtomicU32,
    queue_running: AtomicBool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refresh {
    Automatic,
    Manual,
    Full,
}

struct ActiveScanState {
    pending: VecDeque<(SourceId, Refresh)>,
}

impl ChannelRuntime {
    pub fn subscribe(&self, listener: Events<ScanEventDto>) {
        lock(&self.listeners).push(listener);
    }

    fn emit(&self, event: ScanEventDto) {
        lock(&self.listeners).retain(|listener| listener.send(event.clone()).is_ok());
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> RefreshStatusDto {
        RefreshStatusDto {
            paused: self.is_paused(),
            discovery_requests: self.discovery_requests.load(Ordering::Relaxed),
            active: lock(&self.active).keys().copied().collect(),
        }
    }

    fn reserve(
        self: &Arc<Self>,
        id: ChannelId,
        sources: Vec<SourceId>,
        refresh: Refresh,
    ) -> Option<Worker> {
        if sources.is_empty() {
            return None;
        }
        let mut active = lock(&self.active);
        let slot = match active.entry(id) {
            Entry::Occupied(mut slot) => {
                if refresh == Refresh::Full {
                    let pending = &mut slot.get_mut().pending;
                    for source in sources {
                        if let Some((_, mode)) = pending.iter_mut().find(|(s, _)| *s == source) {
                            *mode = refresh;
                        } else {
                            pending.push_back((source, refresh));
                        }
                    }
                }
                return None;
            }
            Entry::Vacant(slot) => slot,
        };
        slot.insert(ActiveScanState {
            pending: sources.into_iter().map(|s| (s, refresh)).collect(),
        });
        Some(Worker {
            runtime: self.clone(),
            id,
            registered: true,
        })
    }

    pub fn spawn_channel_scan(
        self: &Arc<Self>,
        library: Arc<Library>,
        id: ChannelId,
        sources: Vec<SourceId>,
        full: bool,
    ) {
        let refresh = if full { Refresh::Full } else { Refresh::Manual };
        if let Some(worker) = self.reserve(id, sources, refresh) {
            thread::spawn(move || worker.run(&library, &mut Http::default()));
        }
    }

    pub fn refresh_subscribed(self: &Arc<Self>, library: Arc<Library>) -> Result<u32, String> {
        if self.is_paused() || self.queue_running.swap(true, Ordering::AcqRel) {
            return Ok(0);
        }
        let queue = Queue(self.clone());
        let workers: Vec<_> = {
            let archive = lock(&library.archive);
            let subscribed = lock(&library.workspace)
                .subscribed_channels()
                .map_err(error)?;
            subscribed
                .into_iter()
                .filter_map(|id| {
                    let channel = &archive.catalog().channels.get(&id)?.record;
                    self.reserve(id, channel.sources().to_vec(), Refresh::Automatic)
                })
                .collect()
        };
        let queued = count(workers.len());
        if queued > 0 {
            thread::spawn(move || {
                let mut http = Http::default();
                for worker in workers {
                    worker.run(&library, &mut http);
                }
                drop(queue);
            });
        }
        Ok(queued)
    }
}

struct Queue(Arc<ChannelRuntime>);

impl Drop for Queue {
    fn drop(&mut self) {
        self.0.queue_running.store(false, Ordering::Release);
    }
}

struct Worker {
    runtime: Arc<ChannelRuntime>,
    id: ChannelId,
    registered: bool,
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.registered {
            lock(&self.runtime.active).remove(&self.id);
        }
    }
}

impl Worker {
    fn run(mut self, library: &Library, transport: &mut impl Transport) {
        loop {
            let (source, refresh) = {
                let mut active = lock(&self.runtime.active);
                let pending = &mut active.get_mut(&self.id).unwrap().pending;
                if self.runtime.is_paused() {
                    pending.retain(|(_, mode)| *mode != Refresh::Automatic);
                }
                let Some(next) = pending.front().cloned() else {
                    active.remove(&self.id);
                    self.registered = false;
                    return;
                };
                next
            };
            let channel_id = self.id;
            let event = match self.scan(library, transport, &source, refresh == Refresh::Full) {
                Ok(()) => ScanEventDto::Finished { channel_id, source },
                Err(error) => ScanEventDto::Failed {
                    channel_id,
                    source,
                    error,
                },
            };
            lock(&self.runtime.active)
                .get_mut(&self.id)
                .unwrap()
                .pending
                .pop_front();
            self.runtime.emit(event);
        }
    }

    fn scan(
        &self,
        library: &Library,
        transport: &mut impl Transport,
        source: &SourceId,
        force_full: bool,
    ) -> Result<(), String> {
        let full = force_full
            || !lock(&library.workspace)
                .is_source_scanned(source)
                .map_err(error)?;
        let channel_id = self.id;
        self.runtime.emit(ScanEventDto::Started {
            channel_id,
            source: source.clone(),
            full,
        });
        let mode = if full {
            ScanMode::Full
        } else {
            ScanMode::Recent
        };
        let mut scan = Scan::with_mode(channel_id, source, mode);
        let mut pages = 0;
        loop {
            let Some(step) = scan.prepare(&lock(&library.archive)).map_err(error)? else {
                break;
            };
            self.runtime
                .discovery_requests
                .fetch_add(1, Ordering::Relaxed);
            let fetched = catalog::fetch_prepared(transport, step).map_err(error)?;
            let page = scan
                .commit(
                    fetched,
                    &mut lock(&library.archive),
                    &mut lock(&library.workspace),
                )
                .map_err(error)?;
            pages += 1;
            self.runtime.emit(ScanEventDto::Progress {
                channel_id,
                source: source.clone(),
                pages,
                observed: count(page.observed),
                created: count(page.created),
                updated: count(page.updated),
                skipped: count(page.skipped),
                feed_error: page.feed_error,
                index_stale: page.index_stale,
            });
        }
        if full {
            lock(&library.workspace)
                .mark_source_scanned(source, channels::now())
                .map_err(error)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::{
        detail,
        tests::{open, registered},
    };
    use fermata_core::youtube::catalog::{Request, TransportError};
    use serde_json::Value;
    use std::sync::mpsc;
    use std::time::Duration;

    struct Listings {
        waiting: mpsc::Sender<()>,
        resume: mpsc::Receiver<()>,
    }

    impl Transport for Listings {
        fn send(&mut self, request: &Request) -> Result<String, TransportError> {
            if matches!(request, Request::Rss { .. }) {
                return Ok(include_str!(
                    "../../../crates/fermata-core/src/youtube/catalog/fixtures/feed.xml"
                )
                .into());
            }
            if matches!(
                request,
                Request::BrowseFirst {
                    tab: catalog::Tab::Videos,
                    ..
                }
            ) {
                self.waiting.send(())?;
                self.resume.recv_timeout(Duration::from_secs(5))?;
            }
            Ok(include_str!(
                "../../../crates/fermata-core/src/youtube/catalog/fixtures/no-live-tab.json"
            )
            .into())
        }
    }

    #[test]
    fn partial_results_are_readable_during_fetch_and_paused_navigation_is_local() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let id = summary.id;
        let runtime = Arc::new(ChannelRuntime::default());
        let (tx, events) = mpsc::channel();
        runtime.subscribe(Events::new(move |body| {
            tx.send(body.deserialize::<Value>().unwrap()).unwrap();
            Ok(())
        }));
        let (waiting, ready) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let worker = runtime
            .reserve(id, summary.sources.clone(), Refresh::Automatic)
            .unwrap();
        let background = library.clone();
        let task =
            thread::spawn(move || worker.run(&background, &mut Listings { waiting, resume }));
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(runtime.status().active, [id]);
        assert_eq!(runtime.refresh_subscribed(library.clone()).unwrap(), 0);
        assert!(!detail(&library, id).unwrap().items.is_empty());
        release.send(()).unwrap();
        task.join().unwrap();
        let events = events.try_iter().collect::<Vec<_>>();
        assert_eq!(events[0]["full"], true);
        assert_eq!(
            events
                .iter()
                .map(|e| e["state"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "started", "progress", "progress", "progress", "progress", "finished"
            ]
        );
        assert!(
            lock(&library.workspace)
                .is_source_scanned(&summary.sources[0])
                .unwrap()
        );
        assert!(runtime.status().active.is_empty());
        assert_eq!(runtime.status().discovery_requests, 4);
        runtime.set_paused(true);
        assert_eq!(runtime.refresh_subscribed(library.clone()).unwrap(), 0);
        for _ in 0..2 {
            assert!(!detail(&library, id).unwrap().items.is_empty());
        }
        assert_eq!(runtime.status().discovery_requests, 4);
    }

    #[test]
    fn failure_releases_the_channel_and_leaves_the_full_scan_pending() {
        struct Offline;
        impl Transport for Offline {
            fn send(&mut self, _: &Request) -> Result<String, TransportError> {
                Err("offline".into())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let runtime = Arc::new(ChannelRuntime::default());
        let (tx, events) = mpsc::channel();
        runtime.subscribe(Events::new(move |body| {
            tx.send(body.deserialize::<Value>().unwrap()).unwrap();
            Ok(())
        }));
        for _ in 0..2 {
            let worker = runtime
                .reserve(summary.id, summary.sources.clone(), Refresh::Manual)
                .unwrap();
            worker.run(&library, &mut Offline);
            let started = events.try_recv().unwrap();
            assert_eq!(started["state"], "started");
            assert_eq!(started["full"], true);
            assert!(events.try_recv().unwrap()["feedError"].is_string());
            assert_eq!(events.try_recv().unwrap()["state"], "failed");
            assert!(runtime.status().active.is_empty());
        }
    }
}
