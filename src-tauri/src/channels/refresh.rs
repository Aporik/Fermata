use std::collections::{HashMap, VecDeque, hash_map::Entry};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, Ordering},
};
use std::thread;
use std::time::Instant;

use fermata_core::archive::{ChannelId, SourceId};
use fermata_core::channels;
use fermata_core::youtube::account::SignedOut;
use fermata_core::youtube::catalog::members::{Listed, SignedIn};
use fermata_core::youtube::catalog::{Feed, Http, Page, Scan, ScanMode, Transport};
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel as Events;

use super::{avatar, count};
use crate::diagnostics;
use crate::media::{Library, error, lock};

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
        created: u32,
        updated: u32,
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
    /// The background added or changed items of the channel or read more of them, or its avatar
    /// changed.
    Discovered { channel_id: ChannelId },
}

impl ScanEventDto {
    fn progress(channel_id: ChannelId, source: SourceId, pages: u32, page: Page) -> Self {
        Self::Progress {
            channel_id,
            source,
            pages,
            created: count(page.created),
            updated: count(page.updated),
        }
    }
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RefreshStatusDto {
    /// Background polling and automatic queueing are on.
    pub automation: bool,
    /// Requests sent by manual refreshes and background polling since launch.
    pub discovery_requests: u32,
    pub active: Vec<ChannelId>,
}

type Connect = Box<dyn Fn() -> Box<dyn Transport + Send> + Send + Sync>;
type Wake = Box<dyn Fn() + Send + Sync>;

/// Manual scans, one channel at a time, and the claims that background polls hold.
pub struct ChannelRuntime {
    active: Mutex<HashMap<ChannelId, ActiveScanState>>,
    listeners: Mutex<Vec<Events<ScanEventDto>>>,
    discovery_requests: AtomicU32,
    /// Opens a transport for each manual scan.
    connect: Connect,
    /// Lists members-only uploads after a full scan.
    signed_in: Arc<SignedIn>,
    /// Has the recorder look again, once a manual scan may have changed a stream's state.
    wake_recorder: Wake,
}

impl Default for ChannelRuntime {
    fn default() -> Self {
        Self::new(
            Arc::new(SignedIn::new(Arc::new(SignedOut))),
            Box::new(|| {}),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Refresh {
    Manual,
    Full,
}

struct ActiveScanState {
    /// A background poll holds the channel, and no manual scan has run yet.
    claimed: bool,
    /// What a manual scan reads. `None` under a claim, before its first source, and once
    /// [`ChannelRuntime::stop`] told it to end.
    in_flight: Option<(SourceId, Refresh)>,
    pending: VecDeque<(SourceId, Refresh)>,
}

impl ChannelRuntime {
    pub fn new(signed_in: Arc<SignedIn>, wake_recorder: Wake) -> Self {
        Self::with_transport(
            Box::new(|| Box::new(Http::default())),
            signed_in,
            wake_recorder,
        )
    }

    fn with_transport(connect: Connect, signed_in: Arc<SignedIn>, wake_recorder: Wake) -> Self {
        Self {
            active: Mutex::default(),
            listeners: Mutex::default(),
            discovery_requests: AtomicU32::default(),
            connect,
            signed_in,
            wake_recorder,
        }
    }

    pub fn subscribe(&self, listener: Events<ScanEventDto>) {
        lock(&self.listeners).push(listener);
    }

    pub(crate) fn emit(&self, event: ScanEventDto) {
        Self::send(&mut lock(&self.listeners), event);
    }

    fn send(listeners: &mut Vec<Events<ScanEventDto>>, event: ScanEventDto) {
        listeners.retain(|listener| listener.send(event.clone()).is_ok());
    }

    /// Saves the avatar at `url`, which a page of `source` named, and tells the windows if the
    /// channel's image changed.
    pub(crate) fn save_avatar(
        &self,
        library: &Library,
        channel_id: ChannelId,
        source: &SourceId,
        url: &str,
    ) {
        match avatar::save(library, channel_id, source, url) {
            Ok(false) => {}
            Ok(true) => self.emit(ScanEventDto::Discovered { channel_id }),
            Err(error) => eprintln!("avatar: {error}"),
        }
    }

    pub fn status(&self, automation: bool, background_requests: u64) -> RefreshStatusDto {
        let manual = u64::from(self.discovery_requests.load(Ordering::Relaxed));
        RefreshStatusDto {
            automation,
            discovery_requests: u32::try_from(manual + background_requests).unwrap_or(u32::MAX),
            active: lock(&self.active)
                .iter()
                .filter(|(_, state)| !state.claimed || !state.pending.is_empty())
                .map(|(id, _)| *id)
                .collect(),
        }
    }

    /// Holds `id` for one background request. `None` while a manual scan holds it. A manual
    /// refresh asked for meanwhile runs when the claim drops.
    pub fn claim(self: &Arc<Self>, library: &Arc<Library>, id: ChannelId) -> Option<Claim> {
        let mut active = lock(&self.active);
        if active.contains_key(&id) {
            return None;
        }
        active.insert(
            id,
            ActiveScanState {
                claimed: true,
                in_flight: None,
                pending: VecDeque::new(),
            },
        );
        Some(Claim {
            runtime: self.clone(),
            library: library.clone(),
            id,
        })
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
            claimed: false,
            in_flight: None,
            pending: sources.into_iter().map(|s| (s, refresh)).collect(),
        });
        Some(Worker {
            runtime: self.clone(),
            id,
            registered: true,
        })
    }

    /// Drops what the manual scans of `id` still have to do. The one that runs ends after its page.
    pub fn stop(&self, id: ChannelId) {
        if let Some(state) = lock(&self.active).get_mut(&id) {
            state.in_flight = None;
            state.pending.clear();
        }
    }

    /// Scans the sources of a channel that was just subscribed in full, from the first page of its
    /// members listing too, which an earlier subscription may have left midway.
    pub fn spawn_first_scan(
        self: &Arc<Self>,
        library: Arc<Library>,
        id: ChannelId,
        sources: Vec<SourceId>,
    ) {
        self.signed_in.start_over(&sources);
        self.spawn_channel_scan(library, id, sources, true);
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
            let mut transport = (self.connect)();
            thread::spawn(move || worker.run(&library, &mut transport));
        }
    }
}

pub struct Claim {
    runtime: Arc<ChannelRuntime>,
    library: Arc<Library>,
    id: ChannelId,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let pending = {
            let mut active = lock(&self.runtime.active);
            let pending = match active.get_mut(&self.id) {
                Some(state) if !state.pending.is_empty() => {
                    state.claimed = false;
                    true
                }
                _ => false,
            };
            if !pending {
                active.remove(&self.id);
            }
            pending
        };
        if pending {
            let worker = Worker {
                runtime: self.runtime.clone(),
                id: self.id,
                registered: true,
            };
            let library = self.library.clone();
            let mut transport = (self.runtime.connect)();
            thread::spawn(move || worker.run(&library, &mut transport));
        }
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
        state.in_flight = state.pending.pop_front();
        if let Some(next) = &state.in_flight {
            return Some(next.clone());
        }
        active.remove(&self.id);
        self.registered = false;
        None
    }

    /// Whether the scan that this runs was told to end. Only for use while it runs.
    fn stopped(&self) -> bool {
        (lock(&self.runtime.active).get(&self.id)).is_some_and(|state| state.in_flight.is_none())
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
        let mut pages = 0;
        let mut members_failed = false;
        let scanned = self
            .pages(
                library,
                transport,
                source,
                mode,
                &mut pages,
                &mut members_failed,
            )
            .and_then(|()| {
                if full && !self.stopped() {
                    lock(&library.workspace)
                        .mark_source_scanned(source, channels::now())
                        .map_err(error)?;
                }
                Ok(())
            });
        // A full scan, as at registration, lists members-only uploads even when a tab failed,
        // and so does any scan whose members feed failed, unless the Archive went away. A
        // listing that fails leaves the scan as it ended.
        if (full || members_failed) && library.connected() && !self.stopped() {
            list_members(
                &self.runtime.signed_in,
                library,
                channel_id,
                source,
                |page| {
                    self.runtime
                        .discovery_requests
                        .fetch_add(1, Ordering::Relaxed);
                    pages += 1;
                    self.runtime.emit(ScanEventDto::progress(
                        channel_id,
                        source.clone(),
                        pages,
                        page,
                    ));
                    !self.stopped()
                },
            );
        }
        scanned
    }

    /// Saves each page of `source` in `mode`, and notes whether its members feed failed.
    fn pages(
        &self,
        library: &Library,
        transport: &mut impl Transport,
        source: &SourceId,
        mode: ScanMode,
        pages: &mut u32,
        members_failed: &mut bool,
    ) -> Result<(), String> {
        let mut scan = Scan::with_mode(self.id, source, mode);
        loop {
            if self.stopped() {
                return Ok(());
            }
            let Some(step) = scan.prepare(&lock(&library.archive)).map_err(error)? else {
                return Ok(());
            };
            self.runtime
                .discovery_requests
                .fetch_add(1, Ordering::Relaxed);
            let extra = step.is_extra();
            let (start, started) = (channels::now(), Instant::now());
            let fetched = match step.fetch(transport) {
                // The tabs are read, so a limit on what only adds to them loses nothing.
                Err(error) if extra && error.is_throttled() => return Ok(()),
                fetched => fetched.map_err(error)?,
            };
            if let Some((feed, error)) = fetched.skipped_feed() {
                diagnostics::skipped_feed(self.id, source, feed, start, started.elapsed(), error);
            }
            let saved = fetched.commit(&mut lock(&library.archive), &mut lock(&library.workspace));
            // The polls that follow find nothing new and would not wake it. A page that failed may
            // have recorded some of its sightings first.
            if !matches!(&saved, Ok((page, _)) if page.sightings.is_empty()) {
                (self.runtime.wake_recorder)();
            }
            let (page, next) = saved.map_err(error)?;
            scan = next;
            *members_failed |= page.feed == Some(Feed::Members) && page.skipped_error.is_some();
            if let Some(url) = &page.avatar {
                self.runtime.save_avatar(library, self.id, source, url);
            }
            *pages += 1;
            self.runtime.emit(ScanEventDto::progress(
                self.id,
                source.clone(),
                *pages,
                page,
            ));
        }
    }
}

/// Lists every page of `source`'s members-only uploads that the signed-in account can see into
/// the channel `channel`, logs each page, and calls `saved` with each, which returns whether to
/// go on. Stops early when the signed-in context must wait. A listing that fails leaves what it saved.
pub(crate) fn list_members(
    signed_in: &SignedIn,
    library: &Library,
    channel: ChannelId,
    source: &SourceId,
    mut saved: impl FnMut(Page) -> bool,
) {
    let mut sent = 0;
    loop {
        let (start, started, before) = (channels::now(), Instant::now(), sent);
        let listed = signed_in.page(
            channel,
            source,
            start,
            &library.archive,
            &library.workspace,
            &mut sent,
        );
        diagnostics::listed(
            channel,
            source,
            start,
            started.elapsed(),
            sent - before,
            listed.as_ref(),
            signed_in.until(channels::now()),
        );
        match listed {
            Ok(Listed::More(page)) => {
                if !saved(page) {
                    return;
                }
            }
            Ok(Listed::Done(page)) => {
                page.map(saved);
                return;
            }
            Ok(Listed::Stopped(error)) => {
                if let Some(error) = error {
                    eprintln!("members_scan: {error}");
                }
                return;
            }
            Err(error) => return eprintln!("members_scan: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::{
        detail,
        tests::{MEMBERS_ONLY, Member, on_workspace, open, registered},
    };
    use fermata_core::diagnostics::{Event, PollOutcome, Source};
    use fermata_core::youtube::catalog::Broadcast;
    use fermata_core::youtube::catalog::{self, Request, TransportError};
    use serde_json::{Value, json};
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
    fn partial_results_are_readable_during_fetch() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let id = summary.id;
        let runtime = Arc::new(ChannelRuntime::default());
        let events = observe(&runtime);
        let (waiting, ready) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let worker = runtime
            .reserve(id, summary.sources.clone(), Refresh::Manual)
            .unwrap();
        let background = library.clone();
        let task =
            thread::spawn(move || worker.run(&background, &mut Listings { waiting, resume }));
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(runtime.status(false, 0).active, [id]);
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
                "started", "progress", "progress", "progress", "progress", "progress", "progress",
                "finished"
            ]
        );
        assert!(
            lock(&library.workspace)
                .is_source_scanned(&summary.sources[0])
                .unwrap()
        );
        assert!(runtime.status(false, 0).active.is_empty());
        assert_eq!(runtime.status(false, 3).discovery_requests, 9);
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
            // Both feeds fail without ending the scan.
            for _ in 0..2 {
                assert_eq!(events.try_recv().unwrap()["state"], "progress");
            }
            assert_eq!(events.try_recv().unwrap()["state"], "failed");
            assert!(runtime.status(false, 0).active.is_empty());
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
            if let Request::Rss { channel, .. } = request {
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
            .reserve(summary.id, summary.sources.clone(), Refresh::Manual)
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
    fn a_stopped_scan_ends_after_its_page_and_a_later_one_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let source = &summary.sources[0];
        let runtime = Arc::new(ChannelRuntime::default());
        let scanned = || lock(&library.workspace).is_source_scanned(source).unwrap();
        for again in [false, true] {
            let mut feeds = 0;
            let worker = runtime
                .reserve(summary.id, summary.sources.clone(), Refresh::Full)
                .unwrap();
            worker.run(
                &library,
                &mut OnFeed(|_: &str| {
                    feeds += 1;
                    if feeds == 1 {
                        runtime.stop(summary.id);
                        if again {
                            runtime.reserve(summary.id, summary.sources.clone(), Refresh::Full);
                        }
                    }
                }),
            );
            assert_eq!(feeds, if again { 3 } else { 1 });
            assert_eq!(scanned(), again);
            assert!(runtime.status(false, 0).active.is_empty());
        }
    }

    #[test]
    fn a_manual_refresh_during_a_background_poll_runs_when_the_claim_drops() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let (woke, wakes) = mpsc::channel();
        let runtime = Arc::new(ChannelRuntime::with_transport(
            Box::new(|| Box::new(OnFeed(|_: &str| {}))),
            Arc::new(SignedIn::new(Arc::new(SignedOut))),
            Box::new(move || {
                let _ = woke.send(());
            }),
        ));
        let events = observe(&runtime);
        let claim = runtime.claim(&library, summary.id).unwrap();
        assert!(runtime.claim(&library, summary.id).is_none());
        assert!(
            runtime
                .reserve(summary.id, summary.sources.clone(), Refresh::Manual)
                .is_none()
        );
        assert!(events.try_recv().is_err());
        assert!(wakes.try_recv().is_err());
        drop(claim);
        assert_eq!(
            events.recv_timeout(Duration::from_secs(5)).unwrap()["state"],
            "started"
        );
        // Without a pending refresh, a claim only releases the channel.
        while runtime.status(false, 0).active.contains(&summary.id) {
            thread::yield_now();
        }
        // Its feed listed new items.
        assert!(wakes.try_recv().is_ok());
        drop(runtime.claim(&library, summary.id).unwrap());
        assert!(runtime.status(false, 0).active.is_empty());
    }

    /// A channel whose Live tab lists one stream with this badge.
    struct Streams(&'static str);
    impl Transport for Streams {
        fn send(&mut self, request: &Request) -> Result<String, TransportError> {
            let live = matches!(
                request,
                Request::BrowseFirst {
                    tab: catalog::Tab::Live,
                    ..
                }
            );
            if !live {
                return OnFeed(|_: &str| {}).send(request);
            }
            let badges = json!([{"thumbnailBadgeViewModel": {"text": self.0}}]);
            let stream = json!({"richItemRenderer": {"content": {"lockupViewModel": {
                "contentId": "fakestream1",
                "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
                "contentImage": {"thumbnailViewModel": {"overlays": [
                    {"thumbnailBottomOverlayViewModel": {"badges": badges}}
                ]}},
                "metadata": {"lockupMetadataViewModel": {"title": {"content": "Stream"}}}
            }}}});
            let tab = json!({"tabRenderer": {
                "title": "Live",
                "endpoint": {"commandMetadata": {"webCommandMetadata": {
                    "url": "/@example/streams"
                }}},
                "selected": true,
                "content": {"richGridRenderer": {"contents": [stream]}}
            }});
            let browse = json!({"twoColumnBrowseResultsRenderer": {"tabs": [tab]}});
            Ok(json!({"contents": browse}).to_string())
        }
    }

    #[test]
    fn a_page_that_changed_a_stream_or_failed_to_save_wakes_the_recorder_before_the_scan_ends() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let (happens, happened) = mpsc::channel();
        let told = happens.clone();
        let read = library.clone();
        let runtime = Arc::new(ChannelRuntime::with_transport(
            Box::new(|| unreachable!()),
            Arc::new(SignedIn::new(Arc::new(SignedOut))),
            Box::new(move || {
                // The page is saved, and no lock is held, as the recorder reads it.
                let stream = SourceId::youtube("fakestream1");
                let item = lock(&read.archive).catalog().item_by_source(&stream);
                let known = item.and_then(|item| lock(&read.workspace).discovery(item).unwrap());
                let live = known.is_some_and(|known| known.broadcast == Some(Broadcast::Live));
                told.send(format!("woken, live: {live}")).unwrap();
            }),
        ));
        runtime.subscribe(Events::new(move |body| {
            let event = body.deserialize::<Value>().unwrap();
            let _ = happens.send(event["state"].as_str().unwrap().to_owned());
            Ok(())
        }));
        let scan = |badge| {
            let worker = runtime
                .reserve(summary.id, summary.sources.clone(), Refresh::Manual)
                .unwrap();
            worker.run(&library, &mut Streams(badge));
            happened.try_iter().collect::<Vec<_>>()
        };
        scan("Upcoming");

        let live = scan("LIVE");
        let wakes: Vec<_> = (live.iter())
            .enumerate()
            .filter(|(_, event)| event.starts_with("woken"))
            .collect();
        let [(at, wake)] = wakes[..] else {
            panic!("{live:?}");
        };
        assert_eq!(wake, "woken, live: true");
        assert_eq!(live[at + 1], "progress");
        assert_eq!(live.last().unwrap(), "finished");

        let same = scan("LIVE");
        assert!(!same.iter().any(|event| event.starts_with("woken")));

        on_workspace(
            &dir,
            "CREATE TRIGGER full BEFORE UPDATE ON discoveries
             BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
        );
        let failed = scan("Upcoming");
        assert_eq!(failed[failed.len() - 2..], ["woken, live: true", "failed"]);
    }

    #[test]
    fn only_a_full_scan_lists_the_members_only_uploads_the_account_can_see() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let member = Arc::new(Member::default());
        let runtime = Arc::new(ChannelRuntime::with_transport(
            Box::new(|| Box::new(OnFeed(|_: &str| {}))),
            Arc::new(SignedIn::new(member.clone())),
            Box::new(|| {}),
        ));
        let events = observe(&runtime);
        for refresh in [Refresh::Full, Refresh::Manual] {
            let worker = runtime
                .reserve(summary.id, summary.sources.clone(), refresh)
                .unwrap();
            worker.run(&library, &mut OnFeed(|_: &str| {}));
        }
        // Both pages of the playlist, once.
        assert_eq!(member.requests.load(Ordering::Relaxed), 2);
        let archive = lock(&library.archive);
        for video in MEMBERS_ONLY {
            assert!(
                archive
                    .catalog()
                    .item_by_source(&SourceId::youtube(video))
                    .is_some(),
                "{video}"
            );
        }
        let states: Vec<_> = events
            .try_iter()
            .map(|event| event["state"].as_str().unwrap().to_owned())
            .collect();
        // The feeds, the three tabs, the newest members-only uploads, and the two pages of the
        // signed-in playlist, then a recent scan.
        let full = states.iter().position(|state| state == "finished").unwrap();
        assert_eq!(
            states[..full]
                .iter()
                .filter(|state| *state == "progress")
                .count(),
            8
        );
        assert_eq!(runtime.status(false, 0).discovery_requests, 8 + 6);
    }

    #[test]
    fn a_limit_on_the_newest_members_only_uploads_keeps_the_scan_of_the_tabs() {
        struct Limited;
        impl Transport for Limited {
            fn send(&mut self, request: &Request) -> Result<String, TransportError> {
                match request {
                    Request::Members { .. } => Err(Box::new(catalog::Throttled(429))),
                    _ => OnFeed(|_: &str| {}).send(request),
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let runtime = Arc::new(ChannelRuntime::default());
        let events = observe(&runtime);
        let worker = runtime
            .reserve(summary.id, summary.sources.clone(), Refresh::Manual)
            .unwrap();
        worker.run(&library, &mut Limited);
        assert_eq!(events.try_iter().last().unwrap()["state"], "finished");
        assert!(
            lock(&library.workspace)
                .is_source_scanned(&summary.sources[0])
                .unwrap()
        );
    }

    #[test]
    fn a_failed_members_feed_or_a_failed_full_scan_still_lists_members_and_logs_each_page() {
        struct Failing {
            members_feed: bool,
        }
        impl Transport for Failing {
            fn send(&mut self, request: &Request) -> Result<String, TransportError> {
                match request {
                    Request::Rss {
                        feed: Feed::Members,
                        ..
                    } if self.members_feed => Err(ureq::Error::StatusCode(503).into()),
                    Request::BrowseFirst { .. } if !self.members_feed => Err("offline".into()),
                    _ => OnFeed(|_: &str| {}).send(request),
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        lock(&library.workspace)
            .mark_source_scanned(&summary.sources[0], channels::now())
            .unwrap();
        let member = Arc::new(Member::default());
        let runtime = Arc::new(ChannelRuntime::with_transport(
            Box::new(|| Box::new(OnFeed(|_: &str| {}))),
            Arc::new(SignedIn::new(member.clone())),
            Box::new(|| {}),
        ));
        let logged = crate::diagnostics::capture(|| {
            // A recent scan whose members feed answers 503, then a full scan whose tabs fail.
            for (refresh, members_feed) in [(Refresh::Manual, true), (Refresh::Full, false)] {
                let worker = runtime
                    .reserve(summary.id, summary.sources.clone(), refresh)
                    .unwrap();
                worker.run(&library, &mut Failing { members_feed });
            }
        });
        assert_eq!(member.requests.load(Ordering::Relaxed), 4);
        let listings = logged
            .iter()
            .filter(|event| {
                matches!(event, Event::Poll(poll)
                    if poll.source == Source::MembersScan && poll.outcome == PollOutcome::Ok)
            })
            .count();
        assert_eq!(listings, 4, "{logged:?}");
    }

    #[test]
    fn a_scan_logs_each_feed_it_skips_once_and_no_other_feed() {
        type Answer = fn() -> Result<String, TransportError>;
        struct Feeds {
            uploads: Answer,
            members: Answer,
        }
        impl Transport for Feeds {
            fn send(&mut self, request: &Request) -> Result<String, TransportError> {
                match request {
                    Request::Rss {
                        feed: Feed::Uploads,
                        ..
                    } => (self.uploads)(),
                    Request::Rss {
                        feed: Feed::Members,
                        ..
                    } => (self.members)(),
                    _ => OnFeed(|_: &str| {}).send(request),
                }
            }
        }
        let read: Answer = || {
            Ok(
                include_str!("../../../crates/fermata-core/src/youtube/catalog/fixtures/feed.xml")
                    .into(),
            )
        };
        let unavailable: Answer = || Err(ureq::Error::StatusCode(503).into());
        let offline: Answer = || Err("offline".into());
        let unreadable: Answer = || Ok("not a feed".into());
        let missing: Answer = || Err(catalog::NotFound.into());
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let summary = registered(&library);
        let runtime = Arc::new(ChannelRuntime::default());
        let logged = |refresh, uploads, members| {
            crate::diagnostics::capture(|| {
                let worker = runtime
                    .reserve(summary.id, summary.sources.clone(), refresh)
                    .unwrap();
                worker.run(&library, &mut Feeds { uploads, members });
            })
            .into_iter()
            .filter_map(|event| match event {
                Event::Poll(poll) if poll.source != Source::MembersScan => {
                    assert_eq!(
                        (poll.channel, &poll.youtube, poll.requests),
                        (summary.id, &summary.sources[0].id, 1)
                    );
                    Some((poll.source, poll.outcome, poll.status))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        let uploads = (Source::Rss, PollOutcome::Network, Some(503));
        let members = (Source::RssMembers, PollOutcome::Network, Some(503));
        for refresh in [Refresh::Full, Refresh::Manual] {
            assert_eq!(
                logged(refresh, unavailable, unavailable),
                [uploads, members]
            );
            assert_eq!(logged(refresh, unavailable, read), [uploads]);
            assert_eq!(logged(refresh, read, unavailable), [members]);
            assert_eq!(logged(refresh, read, read), []);
            // A channel without a membership program has no members feed to skip.
            assert_eq!(logged(refresh, read, missing), []);
        }
        assert_eq!(
            logged(Refresh::Manual, offline, unreadable),
            [
                (Source::Rss, PollOutcome::Network, None),
                (Source::RssMembers, PollOutcome::Parse, None),
            ]
        );
    }
}
