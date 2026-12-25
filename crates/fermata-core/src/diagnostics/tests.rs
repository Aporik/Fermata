use std::collections::BTreeSet;

use serde_json::Value;

use super::*;
use crate::archive::VersionId;
use crate::queue::Failure;

/// Every field name an event may write. A new field fails the test until it is added here, after
/// checking that it can never hold a secret or name the signed-in account.
const FIELDS: &[&str] = &[
    // language_api
    "check",
    // translation
    "model",
    "translated",
    "cached",
    "retried",
    "at",
    "kind",
    "event",
    // app
    "version",
    "yt_dlp",
    "shown",
    "seconds",
    "connected",
    "on",
    // poll
    "channel",
    "youtube",
    "source",
    "mode",
    "due",
    "start",
    "duration_ms",
    "requests",
    "status",
    "outcome",
    "listed",
    "new",
    "backoff_until",
    // item, which a live chat poll also names
    "item",
    "title",
    "first",
    "class",
    "live",
    "scheduled",
    "published",
    // job
    "job",
    "purpose",
    "origin",
    "rule",
    "batch",
    "state",
    "round",
    "attempts",
    "next",
    "failure",
    "reason",
    "wait",
    "run",
    "end",
    "cookies",
    "bytes",
    // account
    "trigger",
    "renewed",
    // tool
    "manual",
    "tag",
    "from",
    "measured",
    "to",
    // notify
    "items",
    // recording
    "verdict",
    "dvr",
    "signed_in",
    "part",
    "index",
    "how",
    "broadcast",
    "ended",
    "parts",
    "versions",
    "unfinalized",
    // promotion
    "detail",
    "ended",
    "watch",
    "chat_replay",
    "height",
    "stage",
    "method",
    "verdict",
    "reasons",
    "defects",
    "match_rate",
    "decoding_ms",
    "elapsed_ms",
    "kept",
    "discarded",
    "excerpts",
    // setlist
    "high",
    "pages",
    "extra_pages",
    "extra_found",
    "reply_pages",
    "sources",
    // music
    "input",
    "local",
    "model_version",
    "paused_ms",
    "audio_seconds",
    "spans",
    "skipped_seconds",
    "segments",
    "prompt_version",
    "accepted",
    "rejected",
    "rejections",
    "unparsed",
    "excess",
    "shape",
    "blank",
    "korean",
    "reversed",
    "bounds",
    "overlong",
    "topic",
    "duplicates",
    "near_duplicates",
    "filler",
    "omitted",
    "device",
    "fallback",
    "load_ms",
    "generation_ms",
    "asset",
    "old_version",
    "new_version",
    "compressed_bytes",
    "wait_seconds",
    // chat replay
    "actions",
    "reached_ms",
];

/// Parts of names that would hold a secret or name the account.
const FORBIDDEN: &[&str] = &[
    "cookie_", "token", "page_id", "sync", "sapisid", "sid", "password", "email", "account_",
    "handle", "jar", "header", "url", "path", "detail", "message",
];

/// The one field that holds free error text, with the shape that may have it.
const ERROR_TEXT: (&str, &str) = ("promotion.save", "detail");

fn at(text: &str) -> Timestamp {
    format!("2026-12-{text}Z").parse().unwrap()
}

fn id<T: std::str::FromStr<Err: std::fmt::Debug>>(n: u32) -> T {
    format!("00000000-0000-4000-8000-{n:012}").parse().unwrap()
}

/// One sample of each event shape, with every optional field set.
fn samples() -> Vec<Event> {
    let job = Job {
        event: JobEvent::Ran,
        job: JobId(3),
        item: id(2),
        purpose: Purpose::Media,
        origin: Origin::Rule(RuleId(4)),
        state: JobState::Waiting,
        round: 1,
        attempts: 2,
        next: Some(at("02T00:00:00")),
        failure: Some(Failure::Other),
        reason: Some(FailureReason::Transient),
        wait: Some(Wait::Retry),
        run: Some(Run {
            start: at("01T00:00:00"),
            end: at("01T00:05:00"),
            yt_dlp: Some("2026.12.14".into()),
            cookies: true,
            bytes: 1024,
            outcome: RunOutcome::Failed,
        }),
    };
    vec![
        Event::App(App::Start {
            version: "0.1.0".into(),
            yt_dlp: Some("2026.12.14".into()),
        }),
        Event::App(App::Quit),
        Event::App(App::Window { shown: false }),
        Event::App(App::TickGap { seconds: 600 }),
        Event::App(App::Archive { connected: false }),
        Event::App(App::Automation { on: true }),
        Event::App(App::Leftovers {
            items: 2,
            bytes: 1024,
            kept: 1,
            failure: Some("Access is denied. (os error 5)".into()),
        }),
        Event::Poll(Poll {
            channel: id(1),
            youtube: "UC0000000000000000000001".into(),
            source: Source::LiveTab,
            mode: Mode::Tray,
            due: at("01T00:00:00"),
            start: at("01T00:00:01"),
            duration_ms: 420,
            requests: 1,
            status: Some(429),
            outcome: PollOutcome::Throttled,
            listed: 30,
            new: vec![id(2)],
            backoff_until: Some(at("01T00:15:01")),
            item: None,
        }),
        Event::Poll(Poll {
            channel: id(1),
            youtube: "UC0000000000000000000001".into(),
            source: Source::LiveChat,
            mode: Mode::Foreground,
            due: at("01T00:00:02"),
            start: at("01T00:00:02"),
            duration_ms: 200,
            requests: 1,
            status: Some(200),
            outcome: PollOutcome::Ok,
            listed: 12,
            new: Vec::new(),
            backoff_until: None,
            item: Some(id(2)),
        }),
        Event::Item(Item {
            item: id(2),
            channel: id(1),
            title: "Synthetic stream".into(),
            source: Source::Rss,
            first: true,
            class: Class::New,
            live: Some(Live::Upcoming),
            scheduled: Some(at("02T12:00:00")),
            published: Some(at("01T00:00:00")),
        }),
        Event::Job(job.clone()),
        Event::Job(Job {
            origin: Origin::Batch(BatchId(5)),
            ..job.clone()
        }),
        Event::Job(Job {
            origin: Origin::Manual,
            ..job.clone()
        }),
        Event::Job(Job {
            origin: Origin::Promotion,
            purpose: Purpose::Promote,
            ..job
        }),
        Event::Account(Account {
            trigger: Trigger::KeepAlive,
            outcome: AccountOutcome::SignedIn,
            renewed: true,
            duration_ms: 1500,
        }),
        Event::Tool(Tool::Check {
            manual: false,
            channel: "nightly".into(),
            outcome: ToolOutcome::Failed,
            tag: Some("2026.12.14".into()),
            failure: Some("signature".into()),
        }),
        Event::Tool(Tool::Rollback {
            from: "2026.12.14".into(),
            to: "2026.12.12".into(),
        }),
        Event::Tool(Tool::Channel {
            channel: "stable".into(),
        }),
        Event::Notify(Notify { items: 3 }),
        Event::Poll(Poll {
            channel: id(1),
            youtube: "UC0000000000000000000001".into(),
            source: Source::LiveProbe,
            mode: Mode::Tray,
            due: at("01T00:00:03"),
            start: at("01T00:00:03"),
            duration_ms: 300,
            requests: 1,
            status: Some(200),
            outcome: PollOutcome::Ok,
            listed: 1,
            new: Vec::new(),
            backoff_until: None,
            item: Some(id(2)),
        }),
        recording(RecordingEvent::Provisional),
        recording(RecordingEvent::Probe {
            verdict: LiveVerdict::Live,
        }),
        recording(RecordingEvent::Start {
            dvr: Some(true),
            seconds: Some(40),
            signed_in: false,
        }),
        recording(RecordingEvent::Part {
            part: 2,
            index: -20,
        }),
        recording(RecordingEvent::PartEnd {
            part: 2,
            bytes: 4096,
            how: PartStop::Stalled,
            broadcast: Some(722.0),
        }),
        recording(RecordingEvent::Gap {
            from: 700.0,
            to: 722.0,
        }),
        recording(RecordingEvent::Unplaced {
            part: 2,
            measured: 3.0,
        }),
        recording(RecordingEvent::End {
            ended: RecordingEnd::PostLive,
            parts: 2,
        }),
        recording(RecordingEvent::Finalized {
            versions: 2,
            unfinalized: 0,
        }),
        recording(RecordingEvent::Missed),
        recording(RecordingEvent::HandOff { job: JobId(7) }),
        Event::Promotion(Promotion::Begin {
            item: id(2),
            ended: at("01T02:00:00"),
        }),
        Event::Promotion(Promotion::Probe {
            item: id(2),
            due: at("01T02:05:00"),
            start: at("01T02:05:01"),
            duration_ms: 300,
            status: Some(200),
            outcome: PollOutcome::Ok,
            watch: Some(Watch::PostLive),
            chat_replay: false,
            height: None,
            next: Some(at("01T02:10:01")),
            backoff_until: None,
        }),
        Event::Promotion(Promotion::Save {
            item: id(2),
            stage: Stage::PostLive,
            outcome: StepOutcome::Failed,
            reason: Some(FailureReason::Transient),
            detail: Some("ERROR: [youtube] HTTP Error 503".into()),
            duration_ms: 60_000,
        }),
        Event::Promotion(Promotion::Switch {
            item: id(2),
            reason: Watch::Processed,
            duration_ms: 300_000,
        }),
        Event::Promotion(Promotion::Check {
            item: id(2),
            stage: Stage::PostLive,
            method: Method::Broadcast,
            verdict: Verdict::Equivalent,
            reasons: vec!["shorter".into()],
            defects: 0,
            match_rate: Some(0.97),
            decoding_ms: 5000,
            elapsed_ms: 6000,
        }),
        Event::Promotion(Promotion::Applied {
            item: id(2),
            stage: Stage::PostLive,
            outcome: Outcome::Excerpted {
                kept: id::<VersionId>(5),
                discarded: vec![id(6)],
                excerpts: vec![id(7)],
            },
            duration_ms: 900,
        }),
        Event::Promotion(Promotion::Settle {
            item: id(2),
            reason: SettleReason::VodCompared,
        }),
        Event::Promotion(Promotion::Trash {
            outcome: StepOutcome::Done,
            items: 1,
        }),
        Event::Summary(Summary {
            item: id(2),
            manual: false,
            input: Some(id(3)),
            model_version: Some(1),
            prompt_version: 3,
            duration_ms: 1000,
            paused_ms: 500,
            segments: 2,
            accepted: 4,
            rejected: 2,
            rejections: crate::summaries::Rejections {
                overlong: 1,
                topic: 1,
                ..Default::default()
            },
            duplicates: 1,
            near_duplicates: 1,
            filler: 1,
            omitted: 1,
            outcome: DetectionOutcome::Done,
        }),
        Event::LanguageRuntime(LanguageRuntime {
            tag: "b13368".into(),
            device: crate::archive::summary::Device::Cpu,
            fallback: Some(crate::language::Error::Backend),
            load_ms: 200,
            generation_ms: 800,
            outcome: RuntimeOutcome::Failed {
                failure: crate::language::Error::Rejected,
            },
        }),
        Event::LanguageApi(LanguageApi {
            check: true,
            requests: 4,
            duration_ms: 900,
            outcome: RuntimeOutcome::Failed {
                failure: crate::language::Error::KeyRefused,
            },
        }),
        Event::Translation(Translation::Load {
            model: "Hy-MT3-1.8B-Q4_K_M".into(),
            device: crate::archive::summary::Device::Cpu,
            fallback: Some(crate::language::Error::Timeout),
            load_ms: 900,
            outcome: RuntimeOutcome::Done,
        }),
        Event::Translation(Translation::Unload),
        Event::Translation(Translation::Lines(TranslationCounts {
            translated: 20,
            cached: 40,
            rejected: 1,
            retried: 2,
        })),
        Event::Transcript(Transcript {
            item: id(2),
            manual: true,
            input: Some(id(3)),
            model_version: Some(1),
            start: at("02T00:00:00"),
            duration_ms: 1500,
            paused_ms: 300,
            audio_seconds: 42.5,
            skipped_seconds: 2.5,
            segments: 3,
            outcome: DetectionOutcome::Done,
        }),
        Event::Detection(Detection {
            item: id(2),
            manual: false,
            input: DetectionInput::Local(id(3)),
            model_version: Some(2),
            start: at("02T00:00:00"),
            duration_ms: 1500,
            paused_ms: 300,
            audio_seconds: 42.5,
            spans: 1,
            outcome: DetectionOutcome::Failed {
                failure: DetectionFailure::Storage,
            },
        }),
        Event::MusicDownload(MusicDownload::Installed {
            asset: MusicAsset::Songdb,
            old_version: Some(2026120100000001),
            new_version: 2026120200000001,
            compressed_bytes: 9000,
            duration_ms: 42,
        }),
        Event::MusicDownload(MusicDownload::Failed {
            asset: MusicAsset::Detector,
            failure: "signature".into(),
            wait_seconds: 300,
        }),
        chat_replay(ChatReplayEvent::Start { signed_in: false }),
        chat_replay(ChatReplayEvent::Resume {
            signed_in: true,
            pages: 12,
            actions: 340,
            reached_ms: 600_000,
        }),
        chat_replay(ChatReplayEvent::Restart { pages: 12 }),
        chat_replay(ChatReplayEvent::End {
            outcome: RunOutcome::Failed,
            reason: Some(FailureReason::ChatNetwork),
            pages: 30,
            actions: 900,
            bytes: 2_000_000,
            reached_ms: 1_800_000,
            duration_ms: 75_000,
        }),
        Event::Setlist(Setlist {
            item: id(2),
            manual: false,
            first: true,
            start: at("02T00:10:00"),
            duration_ms: 95_000,
            outcome: SetlistOutcome::Done,
            high: false,
            requests: 4,
            bytes: 900_000,
            pages: 2,
            extra_pages: 1,
            extra_found: true,
            reply_pages: 1,
            sources: 2,
            signed_in: false,
            attempts: 0,
            next: Some(at("02T00:30:00")),
        }),
    ]
}

fn chat_replay(event: ChatReplayEvent) -> Event {
    Event::ChatReplay(ChatReplay { item: id(2), event })
}

fn recording(event: RecordingEvent) -> Event {
    Event::Recording(Recording { item: id(2), event })
}

/// Names each shape, so a new one fails to compile until [`samples`] covers it.
fn shape(event: &Event) -> &'static str {
    match event {
        Event::App(app) => match app {
            App::Start { .. } => "app.start",
            App::Quit => "app.quit",
            App::Window { .. } => "app.window",
            App::TickGap { .. } => "app.tick_gap",
            App::Archive { .. } => "app.archive",
            App::Automation { .. } => "app.automation",
            App::Leftovers { .. } => "app.leftovers",
        },
        Event::Poll(poll) if poll.source == Source::LiveChat => "poll.live_chat",
        Event::Poll(poll) if poll.source == Source::LiveProbe => "poll.live_probe",
        Event::Poll(_) => "poll",
        Event::Item(_) => "item",
        Event::Job(job) => match job.origin {
            Origin::Manual => "job.manual",
            Origin::Rule(_) => "job.rule",
            Origin::Batch(_) => "job.batch",
            Origin::Promotion => "job.promotion",
        },
        Event::Account(_) => "account",
        Event::Tool(tool) => match tool {
            Tool::Check { .. } => "tool.check",
            Tool::Rollback { .. } => "tool.rollback",
            Tool::Channel { .. } => "tool.channel",
        },
        Event::Notify(_) => "notify",
        Event::Recording(recording) => match recording.event {
            RecordingEvent::Provisional => "recording.provisional",
            RecordingEvent::Probe { .. } => "recording.probe",
            RecordingEvent::Start { .. } => "recording.start",
            RecordingEvent::Part { .. } => "recording.part",
            RecordingEvent::PartEnd { .. } => "recording.part_end",
            RecordingEvent::Gap { .. } => "recording.gap",
            RecordingEvent::Unplaced { .. } => "recording.unplaced",
            RecordingEvent::End { .. } => "recording.end",
            RecordingEvent::Finalized { .. } => "recording.finalized",
            RecordingEvent::Missed => "recording.missed",
            RecordingEvent::HandOff { .. } => "recording.hand_off",
        },
        Event::Promotion(promotion) => match promotion {
            Promotion::Begin { .. } => "promotion.begin",
            Promotion::Probe { .. } => "promotion.probe",
            Promotion::Save { .. } => "promotion.save",
            Promotion::Switch { .. } => "promotion.switch",
            Promotion::Check { .. } => "promotion.check",
            Promotion::Applied { .. } => "promotion.applied",
            Promotion::Settle { .. } => "promotion.settle",
            Promotion::Trash { .. } => "promotion.trash",
        },
        Event::ChatReplay(chat) => match chat.event {
            ChatReplayEvent::Start { .. } => "chat_replay.start",
            ChatReplayEvent::Resume { .. } => "chat_replay.resume",
            ChatReplayEvent::Restart { .. } => "chat_replay.restart",
            ChatReplayEvent::End { .. } => "chat_replay.end",
        },
        Event::Summary(_) => "summary",
        Event::LanguageRuntime(_) => "language_runtime",
        Event::LanguageApi(_) => "language_api",
        Event::Translation(translation) => match translation {
            Translation::Load { .. } => "translation.load",
            Translation::Unload => "translation.unload",
            Translation::Lines(_) => "translation.lines",
        },
        Event::Transcript(_) => "transcript",
        Event::Detection(_) => "detection",
        Event::MusicDownload(MusicDownload::Installed { .. }) => "installed",
        Event::MusicDownload(MusicDownload::Failed { .. }) => "download_failed",
        Event::Setlist(_) => "setlist",
    }
}

fn keys(value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                found.insert(key.clone());
                keys(value, found);
            }
        }
        Value::Array(values) => values.iter().for_each(|value| keys(value, found)),
        _ => {}
    }
}

#[test]
fn no_event_has_a_field_that_could_hold_a_secret_or_name_the_account() {
    let samples = samples();
    let shapes: BTreeSet<_> = samples.iter().map(shape).collect();
    assert_eq!(shapes.len(), samples.len(), "one sample per shape");
    let mut found = BTreeSet::new();
    for event in samples {
        let shape = shape(&event);
        let line = Line {
            at: at("01T00:00:00"),
            event,
        };
        let mut own = BTreeSet::new();
        keys(&serde_json::to_value(&line).unwrap(), &mut own);
        for key in &own {
            assert!(FIELDS.contains(&key.as_str()), "unreviewed field {key}");
            if (shape, key.as_str()) == ERROR_TEXT {
                continue;
            }
            let lower = key.to_lowercase();
            for part in FORBIDDEN {
                assert!(!lower.contains(part), "{key} looks like it holds {part}");
            }
        }
        found.extend(own);
    }
    // Every reviewed field is still written, so the list stays the whole schema.
    for field in FIELDS {
        assert!(found.contains(*field), "{field} is no longer written");
    }
}

#[test]
fn lines_read_back_as_written() {
    for event in samples() {
        let line = Line {
            at: at("01T00:00:00"),
            event,
        };
        let text = serde_json::to_string(&line).unwrap();
        assert!(!text.contains('\n'));
        assert!(
            text.starts_with(r#"{"at":"2026-12-01T00:00:00Z","kind":"#),
            "{text}"
        );
        assert_eq!(serde_json::from_str::<Line>(&text).unwrap(), line);
    }
}

#[test]
fn only_a_failed_attempt_carries_the_jobs_failure() {
    let job = queue::Job {
        id: JobId(1),
        item: id(2),
        purpose: Purpose::Media,
        quality: crate::youtube::download::Quality::Best,
        origin: queue::Origin::User,
        state: queue::State::Cancelled,
        at: None,
        round: 1,
        attempts: 1,
        first_failure: None,
        ready_from: None,
        failure: Some(Failure::Outdated),
        reason: Some(FailureReason::Outdated),
        detail: None,
        session: None,
        context: queue::Context::Anonymous,
        sign_in: None,
        extra: false,
    };
    let event = |outcome| {
        let run = Run {
            start: at("01T00:00:00"),
            end: at("01T00:01:00"),
            yt_dlp: None,
            cookies: false,
            bytes: 0,
            outcome,
        };
        let event = Job::new(JobEvent::Ran, &job, Some(run));
        (event.failure, event.reason)
    };
    assert_eq!(event(RunOutcome::Cancelled), (None, None));
    assert_eq!(event(RunOutcome::Interrupted), (None, None));
    assert_eq!(
        event(RunOutcome::Failed),
        (Some(Failure::Outdated), Some(FailureReason::Outdated))
    );
}
