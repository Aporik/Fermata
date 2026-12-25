//! One recording thread: records a stream and its chat, then concludes its job.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use fermata_core::MediaKind;
use fermata_core::archive::{ChannelId, ItemId, Provider};
use fermata_core::diagnostics::{
    Event, PartStop, Poll, PollOutcome, Promotion, Recording, RecordingEnd, RecordingEvent, Source,
};
use fermata_core::live::jobs as live_jobs;
use fermata_core::live::{
    self, BroadcastTime, Capture, Control, Pace, Probe, Probed, Prober, Status, Unknown,
};
use fermata_core::queue::{self, Job, SaveEnd};
use fermata_core::youtube::account::{Account as SaveAccount, Innertube};
use fermata_core::youtube::chat::live::{Collector, Store, Target as ChatTarget};
use fermata_core::youtube::download::Quality;
use jiff::Timestamp;
use tauri::{AppHandle, Manager};

use super::dto::GapDto;
use super::plan::{self, Outcome, Watch};
use super::supervisor::RETRY;
use super::{Recorder, RecordingStateDto};
use crate::account::{Account, Signing};
use crate::background::Background;
use crate::channels::{ChannelRuntime, ScanEventDto};
use crate::diagnostics;
use crate::media::{Library, lock};
use crate::tools::YtDlp;
use crate::youtube::download::Downloads;

/// What every recording uses.
pub(super) struct Context {
    pub(super) pages: Arc<Pages>,
    downloads: Arc<Downloads>,
    yt_dlp: Arc<YtDlp>,
    account: Arc<dyn SaveAccount + Send>,
    tools: PathBuf,
}

/// Asks streams' watch pages, also outside the supervisor, so it holds no handle to `Downloads`.
pub(super) struct Pages {
    pub(super) background: Arc<Background>,
    /// Tells the window of a start that a page gave.
    pub(super) runtime: Arc<ChannelRuntime>,
    pub(super) owner: Arc<dyn Innertube>,
    pub(super) prober: Arc<dyn Probe>,
}

/// Whether a watch page called a stream a YouTube Station.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StationCheck {
    Station,
    Other,
    Cancelled,
}

impl Context {
    pub(super) fn new(app: &AppHandle, background: &Arc<Background>) -> Self {
        let account: Arc<dyn SaveAccount + Send> = Arc::new(Signing::new(app));
        let (pacer, anonymous) = background.innertube();
        Self {
            pages: Arc::new(Pages {
                background: background.clone(),
                runtime: app.state::<Arc<ChannelRuntime>>().inner().clone(),
                owner: app.state::<Arc<Account>>().inner().clone(),
                prober: Arc::new(Prober::new(pacer, anonymous, account.clone())),
            }),
            downloads: app.state::<Arc<Downloads>>().inner().clone(),
            yt_dlp: app.state::<Arc<YtDlp>>().inner().clone(),
            account,
            tools: crate::tools::bundled_folder(),
        }
    }
}

impl Pages {
    /// Whether a session may sign requests. A stored one that still loads at launch may, and a
    /// signed-in probe waits for it.
    pub(super) fn is_signed_in(&self) -> bool {
        self.owner.signed_in()
    }

    /// Tells whether the item's stream is a YouTube Station.
    pub(super) fn check(
        &self,
        library: &Library,
        item: ItemId,
        signed_in: bool,
        stopped: &dyn Fn() -> bool,
    ) -> StationCheck {
        let Some(stream) = Stream::of(library, item) else {
            return StationCheck::Other;
        };
        probe_station_with(
            self.prober.as_ref(),
            &stream.video,
            signed_in,
            self.is_signed_in(),
            stopped,
            |probed, due| {
                self.log(probed, item, &stream, due);
                self.note(library, item, &stream, probed.status.broadcast_time());
            },
        )
    }

    /// Keeps the start that a page gave the item's broadcast, and has the window date the item by
    /// it.
    pub(super) fn note(
        &self,
        library: &Library,
        item: ItemId,
        stream: &Stream,
        time: Option<BroadcastTime>,
    ) {
        let Some(time) = time else {
            return;
        };
        match live::note_broadcast(&library.archive, &library.workspace, item, time) {
            Ok(true) => self.runtime.emit(ScanEventDto::Discovered {
                channel_id: stream.channel,
            }),
            Ok(false) => {}
            Err(error) => eprintln!("live: {error}"),
        }
    }

    /// Logs a probe that sent a request as a `live_probe` poll, which counts in the InnerTube
    /// budget.
    pub(super) fn log(&self, probed: &Probed, item: ItemId, stream: &Stream, due: Timestamp) {
        if !probed.sent {
            return;
        }
        let outcome = match &probed.status {
            Status::Unknown(Unknown::Limited) => PollOutcome::Throttled,
            Status::Unknown(Unknown::Network) => PollOutcome::Network,
            Status::Unknown(Unknown::Unreadable) => PollOutcome::Parse,
            Status::Gone { .. } => PollOutcome::Absent,
            _ => PollOutcome::Ok,
        };
        diagnostics::emit(Event::Poll(Poll {
            channel: stream.channel,
            youtube: stream.youtube.clone(),
            source: Source::LiveProbe,
            mode: diagnostics::log_mode(self.background.mode()),
            due,
            start: probed.start,
            duration_ms: u64::try_from(probed.took.as_millis()).unwrap_or(u64::MAX),
            requests: 1,
            status: probed.http,
            outcome,
            listed: usize::from(outcome == PollOutcome::Ok),
            new: Vec::new(),
            backoff_until: probed.backoff_until,
            item: Some(item),
        }));
    }
}

pub(super) fn probe_station_with(
    prober: &dyn Probe,
    video: &str,
    signed_in: bool,
    has_account: bool,
    stopped: &dyn Fn() -> bool,
    mut on_probe: impl FnMut(&Probed, Timestamp),
) -> StationCheck {
    let mut signed_in = signed_in;
    loop {
        let due = Timestamp::now();
        let Some(probed) = prober.probe(video, signed_in, Pace::Paced, stopped) else {
            return StationCheck::Cancelled;
        };
        on_probe(&probed, due);
        match probed.status {
            Status::Station => return StationCheck::Station,
            Status::Unknown(Unknown::SignIn) if !signed_in && has_account => signed_in = true,
            _ => return StationCheck::Other,
        }
    }
}

/// The YouTube names of a job's stream.
pub(crate) struct Stream {
    pub video: String,
    pub channel: ChannelId,
    /// The YouTube channel ID, empty when the channel has none.
    pub youtube: String,
}

impl Stream {
    /// `None` when the item is gone or has no YouTube video.
    pub(crate) fn of(library: &Library, item: ItemId) -> Option<Self> {
        let archive = lock(&library.archive);
        let catalog = archive.catalog();
        let entry = catalog.items.get(&item)?;
        let video = entry.record.youtube_source()?.id.clone();
        let youtube = catalog
            .channels
            .get(&entry.owner)
            .and_then(|channel| {
                channel
                    .record
                    .sources()
                    .iter()
                    .find(|source| source.provider == Provider::Youtube)
            })
            .map(|source| source.id.clone())
            .unwrap_or_default();
        Some(Self {
            video,
            channel: entry.owner,
            youtube,
        })
    }
}

impl Recorder {
    /// Records one stream until it ends, then concludes its job. A stop for quitting leaves the
    /// parts and the job for the next launch.
    pub(super) fn run(
        &self,
        library: &Arc<Library>,
        context: &Context,
        job: &Job,
        stream: &Stream,
        mut target: live::Target,
        control: &Control,
    ) {
        let item = target.item;
        let hold = context.yt_dlp.hold();
        let resolved = context.yt_dlp.resolve();
        let account = target.signed_in.then(|| context.account.clone());
        let temp = library.temp.join("live").join(item.to_string());
        let capture = resolved.as_ref().and_then(|resolved| {
            live::capture::YtDlp::new(
                resolved.path.clone(),
                &context.tools,
                job.quality,
                temp.clone(),
                account,
            )
        });
        let Some(capture) = capture else {
            drop((hold, target));
            let missing = Outcome::Failed("yt-dlp or ffmpeg is missing".into());
            self.conclude(library, context, job, &missing);
            return;
        };
        if !control.is_ended() {
            target.airing.start = live::broadcast_start(&target.folder, &target.airing);
            let started = target.airing.start.map(BroadcastTime::Started);
            (context.pages).note(library, item, stream, started);
        }
        let chat = start_chat(library, context, stream, &target);
        let ended = {
            let mut observe =
                |event: live::Event<'_>| self.observed(library, context, item, stream, &event);
            live::record(
                &target,
                &capture as &dyn Capture,
                context.pages.prober.as_ref(),
                control,
                &live::Config::default(),
                &mut observe,
            )
        };
        drop(capture);
        let _ = std::fs::remove_dir_all(&temp);
        if let Some(chat) = chat {
            let _report = match ended {
                Ok(live::Ended::Stopped) => chat.stop(),
                _ => chat.finish(),
            };
        }
        drop(resolved);
        drop(hold);
        let outcome = match ended {
            Ok(live::Ended::Stopped) => return,
            Err(error) => {
                self.broke_off(library, item, &error.to_string());
                return;
            }
            Ok(ended) => {
                let parts = live::part::list(&target.folder).map_or(0, |parts| parts.len());
                record(
                    item,
                    RecordingEvent::End {
                        ended: RecordingEnd::from(ended),
                        parts: u32::try_from(parts).unwrap_or(u32::MAX),
                    },
                );
                Outcome::Ended(ended)
            }
        };
        // Finalizing moves the item folder.
        drop(target);
        self.conclude(library, context, job, &outcome);
    }

    /// Reports what a running recording did.
    fn observed(
        &self,
        library: &Library,
        context: &Context,
        item: ItemId,
        stream: &Stream,
        event: &live::Event<'_>,
    ) {
        match event {
            live::Event::Started { part, index } => {
                record(
                    item,
                    RecordingEvent::Part {
                        part: *part,
                        index: *index,
                    },
                );
                self.update(item, |state| {
                    if let RecordingStateDto::Recording { part: current, .. } = state {
                        *current = *part;
                    }
                });
            }
            live::Event::Broadcast { .. } => {}
            live::Event::Ended {
                part,
                bytes,
                end,
                broadcast,
            } => {
                record(
                    item,
                    RecordingEvent::PartEnd {
                        part: *part,
                        bytes: *bytes,
                        how: PartStop::from(*end),
                        broadcast: *broadcast,
                    },
                );
                self.update(item, |state| {
                    if let RecordingStateDto::Recording { bytes: total, .. } = state {
                        *total += bytes;
                    }
                });
            }
            live::Event::Gap { from, to } => {
                record(
                    item,
                    RecordingEvent::Gap {
                        from: *from,
                        to: *to,
                    },
                );
                self.update(item, |state| {
                    if let RecordingStateDto::Recording { gaps, .. } = state {
                        gaps.push(GapDto {
                            from: *from,
                            to: *to,
                        });
                    }
                });
            }
            live::Event::Unplaced { part, at } => {
                record(
                    item,
                    RecordingEvent::Unplaced {
                        part: *part,
                        measured: *at,
                    },
                );
            }
            live::Event::Probed(probed) => {
                context.pages.log(probed, item, stream, probed.start);
                let time = probed.status.broadcast_time();
                context.pages.note(library, item, stream, time);
            }
        }
    }

    /// Puts a job whose storage failed back to waiting, keeping its parts, so the supervisor
    /// probes its stream again and resumes or finalizes it.
    pub(super) fn interrupted(&self, library: &Library, item: ItemId, error: &str) {
        eprintln!("live: {item}: {error}");
        if let Err(error) = live_jobs::interrupted(&mut lock(&library.workspace), item) {
            eprintln!("live: {error}");
        }
        {
            let mut state = lock(&self.state);
            state.finalizing.remove(&item);
            if let Some(watch) = state.watches.get_mut(&item) {
                // Parts found from now on open a window of probes again.
                watch.found = None;
            }
        }
        self.emit(
            item,
            RecordingStateDto::Waiting {
                next: None,
                said: None,
            },
        );
    }

    /// Finalizes whatever parts the item holds, ends its job, and hands the item to its `promote`
    /// job, or to a media save when nothing was received and the person did not end it. A storage
    /// error leaves the job waiting instead.
    pub(super) fn conclude(
        &self,
        library: &Arc<Library>,
        context: &Context,
        job: &Job,
        outcome: &Outcome,
    ) {
        let item = job.item;
        let (mut versions, mut unfinalized) = (0, 0);
        let parts = has_parts(library, item);
        // Parts on a drive that went away look like none.
        if !parts && !library.refresh_connection() {
            return self.interrupted(library, item, "the Archive is disconnected");
        }
        if parts {
            lock(&self.state).finalizing.insert(item);
            self.emit(item, RecordingStateDto::Finalizing);
            let was_live = is_live(library, item);
            let kind = match job.quality {
                Quality::Audio => MediaKind::Audio,
                _ => MediaKind::Video,
            };
            let finalized = match live::finalize(&**library, &context.tools, item, kind) {
                Ok(finalized) => finalized,
                Err(error) => return self.interrupted(library, item, &error.to_string()),
            };
            for part in finalized {
                match part.outcome {
                    Ok(_) => versions += 1,
                    Err(error) => {
                        eprintln!("live: part {} of {item}: {error}", part.part);
                        unfinalized += 1;
                    }
                }
            }
            if !was_live && is_live(library, item) {
                record(item, RecordingEvent::Provisional);
            }
            // A part that failed because the Archive went away is finalized once it returns.
            if unfinalized > 0 && !library.refresh_connection() {
                return self.interrupted(library, item, "the Archive is disconnected");
            }
            record(
                item,
                RecordingEvent::Finalized {
                    versions,
                    unfinalized,
                },
            );
        }
        let (ended, state) = self.end(library, item, outcome, versions, unfinalized);
        let mut save = None;
        match ended {
            Ok(end) => {
                save = end.save;
                if let Some(next) = end.next {
                    diagnostics::queued(&next);
                    record(item, RecordingEvent::HandOff { job: next.id });
                    if let Some(ended) = end.began {
                        diagnostics::emit(Event::Promotion(Promotion::Begin { item, ended }));
                    }
                }
            }
            Err(error) => eprintln!("live: {error}"),
        }
        if matches!(state, RecordingStateDto::Missed { .. }) {
            record(item, RecordingEvent::Missed);
        }
        lock(&self.state).finalizing.remove(&item);
        library.pictures.collect(item);
        // Before the recording's end, so the window shows no gap between them.
        context.downloads.promotion_changed(library, item);
        self.emit(item, state);
        // After the recording's end, on which the window forgets the save.
        match save {
            Some(SaveEnd::Dropped) => context.downloads.dropped(vec![item]),
            Some(SaveEnd::Failed(job)) => context.downloads.ended(library, job),
            None => {}
        }
        // A finished recording frees yt-dlp, so the queue's next save may run now.
        context.pages.background.wake();
    }

    /// Ends the item's job in the queue. Reads whether the person ended it under the Workspace's
    /// lock, as [`super::cancel`] tells it, so a cancel is either seen here or finds the save that
    /// follows. A job whose end cannot be written stays open and is tried again after [`RETRY`],
    /// with the person's cancel and the versions that this try saved. Returns what the window shows,
    /// which counts the versions of every try.
    pub(super) fn end(
        &self,
        library: &Library,
        item: ItemId,
        outcome: &Outcome,
        versions: u32,
        unfinalized: u32,
    ) -> (queue::Result<live_jobs::End>, RecordingStateDto) {
        let archive = lock(&library.archive);
        let mut workspace = lock(&library.workspace);
        let (finished, signed_in, saved) = {
            let state = lock(&self.state);
            let watch = state.watches.get(&item);
            (
                state.finish.contains_key(&item),
                watch.is_some_and(|watch| watch.signed_in),
                versions + watch.map_or(0, |watch| watch.saved),
            )
        };
        let context = if signed_in {
            queue::Context::SignedIn
        } else {
            queue::Context::Anonymous
        };
        let (ending, concluded) = plan::conclusion(outcome, finished, saved, unfinalized, context);
        let ended = live_jobs::end(&archive, &mut workspace, item, ending, Timestamp::now());
        let mut state = lock(&self.state);
        if ended.is_ok() {
            state.watches.remove(&item);
            state.finish.remove(&item);
        } else {
            let again = Some(Timestamp::now() + RETRY);
            let watch = Watch {
                hold: again,
                signed_in,
                saved,
                ..Watch::default()
            };
            state.watches.insert(item, watch);
            if let Some(finish) = state.finish.get_mut(&item) {
                *finish = again;
            }
        }
        let concluded = RecordingStateDto::concluded(concluded, saved, unfinalized);
        (ended, concluded)
    }
}

/// Whether the item's record says it was live, as its first recording version makes it.
fn is_live(library: &Library, item: ItemId) -> bool {
    (lock(&library.archive).catalog().items.get(&item))
        .is_some_and(|entry| entry.record.live.is_some())
}

/// Whether parts wait in the item's `recording/` folder.
pub(super) fn has_parts(library: &Library, item: ItemId) -> bool {
    let folder = lock(&library.archive).item_folder(item);
    folder.is_ok_and(|folder| {
        live::part::list(&folder.join(live::part::FOLDER)).is_ok_and(|parts| !parts.is_empty())
    })
}

/// Whether `job` waits until its item, one of `hidden`, shows again. A recording that holds parts
/// goes on, to finish them.
pub(super) fn held(library: &Library, job: &Job, hidden: &HashSet<ItemId>) -> bool {
    job.is_held(hidden) && !has_parts(library, job.item)
}

/// Starts collecting the stream's chat beside its recording.
fn start_chat(
    library: &Arc<Library>,
    context: &Context,
    stream: &Stream,
    target: &live::Target,
) -> Option<Collector> {
    let background = context.pages.background.clone();
    let (channel, youtube) = (stream.channel, stream.youtube.clone());
    let chat = ChatTarget {
        item: target.item,
        video: target.video.clone(),
        start: target.airing.start.unwrap_or_else(Timestamp::now),
        signed_in: target.signed_in,
    };
    let store: Arc<dyn Store> = library.clone();
    let started = Collector::start(chat, store, context.account.clone(), move |polled| {
        diagnostics::emit(polled.event(
            channel,
            youtube.clone(),
            diagnostics::log_mode(background.mode()),
        ));
    });
    match started {
        Ok(collector) => Some(collector),
        Err(error) => {
            eprintln!("live: chat of {}: {error}", target.item);
            None
        }
    }
}

pub(super) fn record(item: ItemId, event: RecordingEvent) {
    diagnostics::emit(Event::Recording(Recording { item, event }));
}
