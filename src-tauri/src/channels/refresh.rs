use std::collections::{HashMap, VecDeque, hash_map::Entry};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use std::thread;

use fermata_core::archive::{ChannelId, SourceId};
use fermata_core::channels;
use fermata_core::youtube::catalog::{Http, Scan, ScanMode, Transport};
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
        continuing: bool,
        channel_id: ChannelId,
        source: SourceId,
    },
    Failed {
        continuing: bool,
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Refresh {
    Automatic,
    Manual,
    Full,
}

struct ActiveScanState {
    in_flight: Option<(SourceId, Refresh)>,
    pending: VecDeque<(SourceId, Refresh)>,
}

impl ChannelRuntime {
    pub fn subscribe(&self, listener: Events<ScanEventDto>) {
        lock(&self.listeners).push(listener);
    }

    fn emit(&self, event: ScanEventDto) {
        Self::send(&mut lock(&self.listeners), event);
    }

    fn send(listeners: &mut Vec<Events<ScanEventDto>>, event: ScanEventDto) {
        listeners.retain(|listener| listener.send(event.clone()).is_ok());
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
                let state = slot.get_mut();
                for source in sources {
                    if let Some((_, mode)) = state.pending.iter_mut().find(|(s, _)| *s == source) {
                        *mode = (*mode).max(refresh);
                    } else if state
                        .in_flight
                        .as_ref()
                        .is_none_or(|(s, current)| *s != source || *current < refresh)
                    {
                        state.pending.push_back((source, refresh));
                    }
                }
                return None;
            }
            Entry::Vacant(slot) => slot,
        };
        slot.insert(ActiveScanState {
            in_flight: None,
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
        self.refresh_with(library, Http::default)
            .map(|(queued, _)| queued)
    }

    fn refresh_with<T: Transport>(
        self: &Arc<Self>,
        library: Arc<Library>,
        transport: impl FnOnce() -> T + Send + 'static,
    ) -> Result<(u32, Option<thread::JoinHandle<()>>), String> {
        if self.is_paused() || self.queue_running.swap(true, Ordering::AcqRel) {
            return Ok((0, None));
        }
        let queue = Queue(self.clone());
        let targets: Vec<_> = {
            let archive = lock(&library.archive);
            let subscribed = lock(&library.workspace)
                .subscribed_channels()
                .map_err(error)?;
            subscribed
                .into_iter()
                .filter_map(|id| {
                    let channel = &archive.catalog().channels.get(&id)?.record;
                    (!channel.sources().is_empty()).then(|| (id, channel.sources().to_vec()))
                })
                .collect()
        };
        let queued = count(targets.len());
        let task = (queued > 0).then(|| {
            thread::spawn(move || {
                let mut transport = transport();
                for (id, sources) in targets {
                    if queue.0.is_paused() {
                        break;
                    }
                    if let Some(worker) = queue.0.reserve(id, sources, Refresh::Automatic) {
                        worker.run(&library, &mut transport);
                    }
                }
                drop(queue);
            })
        });
        Ok((queued, task))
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
    fn take_next(&mut self) -> Option<(SourceId, Refresh)> {
        let mut active = lock(&self.runtime.active);
        let state = active.get_mut(&self.id).unwrap();
        if self.runtime.is_paused() {
            state
                .pending
                .retain(|(_, mode)| *mode != Refresh::Automatic);
        }
        state.in_flight = state.pending.pop_front();
        if let Some(next) = &state.in_flight {
            return Some(next.clone());
        }
        active.remove(&self.id);
        self.registered = false;
        None
    }

    fn run(mut self, library: &Library, transport: &mut impl Transport) {
        let channel_id = self.id;
        let runtime = self.runtime.clone();
        let mut next = self.take_next();
        while let Some((source, refresh)) = next {
            let result = self.scan(library, transport, &source, refresh);
            let mut listeners = lock(&runtime.listeners);
            next = self.take_next();
            let continuing = next.is_some();
            ChannelRuntime::send(
                &mut listeners,
                match result {
                    Ok(()) => ScanEventDto::Finished {
                        channel_id,
                        source,
                        continuing,
                    },
                    Err(error) => ScanEventDto::Failed {
                        channel_id,
                        source,
                        continuing,
                        error,
                    },
                },
            );
        }
    }

    fn scan(
        &self,
        library: &Library,
        transport: &mut impl Transport,
        source: &SourceId,
        refresh: Refresh,
    ) -> Result<(), String> {
        let full = refresh == Refresh::Full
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
            if refresh == Refresh::Automatic && self.runtime.is_paused() {
                return Ok(());
            }
            let Some(step) = scan.prepare(&lock(&library.archive)).map_err(error)? else {
                break;
            };
            if refresh == Refresh::Automatic && self.runtime.is_paused() {
                return Ok(());
            }
            self.runtime
                .discovery_requests
                .fetch_add(1, Ordering::Relaxed);
            let fetched = step.fetch(transport).map_err(error)?;
            let (page, next) = fetched
                .commit(&mut lock(&library.archive), &mut lock(&library.workspace))
                .map_err(error)?;
            scan = next;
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
        change, detail,
        tests::{open, registered},
    };
    use fermata_core::youtube::catalog::{self, Request, TransportError};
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
        let events = observe(&runtime);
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
        let events = observe(&runtime);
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

    fn observe(runtime: &ChannelRuntime) -> mpsc::Receiver<Value> {
        let (tx, events) = mpsc::channel();
        runtime.subscribe(Events::new(move |body| {
            tx.send(body.deserialize::<Value>().unwrap()).unwrap();
            Ok(())
        }));
        events
    }

    struct OnFeed<F>(F);
    impl<F: FnMut(&str)> Transport for OnFeed<F> {
        fn send(&mut self, request: &Request) -> Result<String, TransportError> {
            if let Request::Rss { channel } = request {
                (self.0)(channel);
                return Ok(include_str!(
                    "../../../crates/fermata-core/src/youtube/catalog/fixtures/feed.xml"
                )
                .into());
            }
            Ok(include_str!(
                "../../../crates/fermata-core/src/youtube/catalog/fixtures/no-live-tab.json"
            )
            .into())
        }
    }

    #[test]
    fn full_follows_an_in_flight_recent_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let runtime = Arc::new(ChannelRuntime::default());
        let events = observe(&runtime);
        lock(&library.workspace)
            .mark_source_scanned(&summary.sources[0], channels::now())
            .unwrap();
        let worker = runtime
            .reserve(summary.id, summary.sources.clone(), Refresh::Automatic)
            .unwrap();
        worker.run(
            &library,
            &mut OnFeed(|_: &str| {
                assert!(
                    runtime
                        .reserve(summary.id, summary.sources.clone(), Refresh::Full)
                        .is_none()
                );
            }),
        );
        let events: Vec<_> = events.try_iter().collect();
        let finishes: Vec<_> = events
            .iter()
            .filter(|e| e["state"] == "finished")
            .map(|e| e["continuing"].as_bool().unwrap())
            .collect();
        assert_eq!(finishes, [true, false]);
        let starts: Vec<_> = events
            .iter()
            .filter(|e| e["state"] == "started")
            .map(|e| e["full"].as_bool().unwrap())
            .collect();
        assert_eq!(starts, [false, true]);
    }

    #[test]
    fn pause_stops_automatic_paging_but_manual_can_complete() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let runtime = Arc::new(ChannelRuntime::default());
        let events = observe(&runtime);
        for mode in [Refresh::Automatic, Refresh::Manual] {
            let worker = runtime
                .reserve(summary.id, summary.sources.clone(), mode)
                .unwrap();
            worker.run(&library, &mut OnFeed(|_: &str| runtime.set_paused(true)));
            assert_eq!(
                lock(&library.workspace)
                    .is_source_scanned(&summary.sources[0])
                    .unwrap(),
                mode == Refresh::Manual
            );
            assert_eq!(
                runtime.status().discovery_requests,
                if mode == Refresh::Manual { 5 } else { 1 }
            );
            assert_eq!(events.try_iter().last().unwrap()["state"], "finished");
        }
    }

    #[test]
    fn subscribed_queue_leaves_later_channels_available_for_manual_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let first = registered(&library);
        let second = change(&library, |a, w| {
            channels::register_youtube_channel(
                a,
                w,
                SourceId::youtube("UC0123456789abcdefghij_2"),
                "Other",
                channels::now(),
            )
        })
        .unwrap();
        let runtime = Arc::new(ChannelRuntime::default());
        let events = observe(&runtime);
        let (waiting, ready) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let (queued, task) = runtime
            .refresh_with(library.clone(), move || Listings { waiting, resume })
            .unwrap();
        assert_eq!(queued, 2);
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        let (current, later) = if first.id < second.id {
            (first, second)
        } else {
            (second, first)
        };
        assert_eq!(runtime.status().active, [current.id]);
        runtime.set_paused(true);
        let manual = runtime
            .reserve(later.id, later.sources.clone(), Refresh::Manual)
            .unwrap();
        manual.run(&library, &mut OnFeed(|_: &str| {}));
        assert!(
            lock(&library.workspace)
                .is_source_scanned(&later.sources[0])
                .unwrap()
        );
        release.send(()).unwrap();
        for expected in [later.id, current.id] {
            loop {
                let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
                if event["state"] == "finished" {
                    assert_eq!(event["channelId"], expected.to_string());
                    break;
                }
            }
        }
        task.unwrap().join().unwrap();
        assert!(runtime.status().active.is_empty());
    }
}
