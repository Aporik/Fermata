//! What the alpha log says, computed from the lines and what the Workspace and Archive hold.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fermata_core::archive::{ChannelId, ItemId};
use fermata_core::diagnostics::{
    AccountOutcome, Event, JobEvent, JobState, Line, Live, Mode, Origin, PollOutcome,
    Promotion as PromotionEvent, RecordingEvent, Source, Trigger,
};
use fermata_core::queue::{Failure, Purpose};
use fermata_core::youtube::download::FailureReason;
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;

/// Everything the report reads.
#[derive(Default)]
pub struct Inputs {
    /// Lines in the window, oldest first.
    pub lines: Vec<Line>,
    /// Lines that could not be read.
    pub unreadable: usize,
    /// Each discovery's class and first sighting, from the Workspace.
    pub discoveries: HashMap<ItemId, (String, Timestamp)>,
    /// What each saved item's info.json says.
    pub info: HashMap<ItemId, Info>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// When the stream actually started.
    pub started: Option<Timestamp>,
    pub duration_s: Option<i64>,
    pub was_live: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub from: Option<Timestamp>,
    pub to: Option<Timestamp>,
    pub lines: usize,
    pub unreadable: usize,
    pub requests: Requests,
    pub live: LiveDetection,
    /// From first seeing an upcoming stream to its scheduled start.
    pub lead: Stats,
    pub vod: Vod,
    pub idle: Vec<Idle>,
    pub rules: Rules,
    pub saves: Saves,
    pub session: Session,
    pub recordings: Recordings,
    pub promotion: Promotion,
    pub setlists: Setlists,
}

#[derive(Debug, Default, Serialize)]
pub struct Setlists {
    /// Checks by outcome.
    pub checks: BTreeMap<String, u64>,
    /// First collections, which may read extra comment pages.
    pub first: u64,
    /// First collections that read extra pages.
    pub extra: u64,
    /// Extra pages read.
    pub extra_pages: u64,
    /// First collections whose extra pages found a qualifying source.
    pub extra_found: u64,
    pub requests: u64,
    pub bytes: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Promotion {
    /// Promotion steps by `event/detail`, such as `check/post_live/equivalent` or
    /// `settle/vod_compared`.
    pub steps: BTreeMap<String, u64>,
    /// How long comparisons took.
    pub check_ms: Stats,
}

#[derive(Debug, Default, Serialize)]
pub struct Requests {
    /// Requests per UTC day, by `source/mode`.
    pub by_day: BTreeMap<String, BTreeMap<String, u64>>,
    /// The most requests in one clock hour, by mode.
    pub peak_hour: BTreeMap<String, u64>,
    /// Requests per hour over the hours that sent any, by mode.
    pub mean_hour: BTreeMap<String, f64>,
    /// Limited polls by HTTP status.
    pub throttled: BTreeMap<String, u64>,
    /// Saves that met a bot check.
    pub bot_checks: u64,
    /// Members feed requests that found none, as for a channel without a membership program.
    pub members_absent: u64,
    /// Signed-in members listing pages by outcome, skips and failures included.
    pub members_listing: BTreeMap<String, u64>,
    pub backed_off_minutes: i64,
}

/// Durations in seconds.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub count: usize,
    pub p50: Option<i64>,
    pub p90: Option<i64>,
    pub max: Option<i64>,
}

impl Stats {
    fn of(mut seconds: Vec<i64>) -> Self {
        seconds.sort_unstable();
        // Nearest rank.
        let at = |share: usize| {
            let rank = (share * seconds.len()).div_ceil(100).max(1);
            seconds.get(rank - 1).copied()
        };
        Self {
            count: seconds.len(),
            p50: at(50),
            p90: at(90),
            max: seconds.last().copied(),
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct LiveDetection {
    /// The first poll that saw a stream live, minus its actual or scheduled start, by the mode
    /// of that poll.
    pub delay: BTreeMap<String, Stats>,
    /// Streams seen live whose start is unknown.
    pub unknown_start: usize,
    /// New streams that no listing showed upcoming or live.
    pub after_end: Vec<Seen>,
}

#[derive(Debug, Serialize)]
pub struct Seen {
    pub item: ItemId,
    pub title: String,
    /// What listed it first.
    pub source: String,
    /// The stream's length in seconds, when info.json says.
    pub length: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
pub struct Vod {
    /// First listed minus the feed's publication time, by the feed that gave it.
    pub delay: BTreeMap<String, Stats>,
    /// New items that only a recent or full scan found.
    pub fallback_only: Vec<Seen>,
}

#[derive(Debug, Serialize)]
pub struct Idle {
    pub channel: ChannelId,
    pub youtube: String,
    pub source: String,
    pub polls: usize,
    /// Polls that found nothing new.
    pub empty: usize,
    pub share: f64,
}

#[derive(Debug, Default, Serialize)]
pub struct Rules {
    /// Items queued by each rule.
    pub queued: BTreeMap<String, usize>,
    /// Items that rules queued more than once.
    pub twice: Vec<ItemId>,
    /// Items that a rule queued though they are not new.
    pub not_new: Vec<(ItemId, String)>,
}

#[derive(Debug, Default, Serialize)]
pub struct Saves {
    /// From discovery to the end of the attempt that saved it.
    pub discovery_to_saved: Stats,
    /// Failed attempts by failure class.
    pub failures: BTreeMap<String, u64>,
    /// Attempts after a job's first in a round.
    pub retries: u64,
    /// Attempts that failed as outdated, with the yt-dlp tag they ran.
    pub outdated: Vec<(ItemId, Option<String>)>,
}

#[derive(Debug, Default, Serialize)]
pub struct Session {
    /// Refreshes by `trigger/outcome`.
    pub refreshes: BTreeMap<String, u64>,
    pub expiry_signals: u64,
    pub signed_out: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Recordings {
    pub started: u64,
    /// From the stream's actual start to the start of its recording.
    pub start_delay: Stats,
    /// Parts after the first of each recording.
    pub reconnects: u64,
    pub gaps: u64,
    /// Broadcast seconds that gaps left, rounded up.
    pub gap_seconds: i64,
    /// Recordings by how they ended.
    pub ended: BTreeMap<String, u64>,
    /// Parts that could not become versions.
    pub unfinalized: u64,
    /// Streams that ended before a probe found them live.
    pub missed: u64,
    /// Probe verdicts that changed an item's live state.
    pub verdicts: BTreeMap<String, u64>,
}

/// The serialized name of a unit variant.
fn name(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "?".to_owned())
}

fn seconds(from: Timestamp, to: Timestamp) -> i64 {
    from.duration_until(to).as_secs()
}

/// What the log says about one item.
#[derive(Default)]
struct Story {
    title: String,
    /// The first listing in the window, if it was the first ever.
    first: Option<(Timestamp, Source)>,
    class: Option<String>,
    upcoming: Option<Timestamp>,
    scheduled: Option<Timestamp>,
    live: Option<(Timestamp, Mode)>,
    published: Option<(Timestamp, Source)>,
    tabbed: bool,
}

pub fn report(inputs: &Inputs) -> Report {
    let mut report = Report {
        from: inputs.lines.first().map(|line| line.at),
        to: inputs.lines.last().map(|line| line.at),
        lines: inputs.lines.len(),
        unreadable: inputs.unreadable,
        ..Report::default()
    };
    let mut modes: HashMap<(ChannelId, Source), Mode> = HashMap::new();
    let mut hours: BTreeMap<(String, i64), u64> = BTreeMap::new();
    let mut backoffs = Vec::new();
    let mut idle: BTreeMap<(ChannelId, String, String), (usize, usize)> = BTreeMap::new();
    let mut stories: BTreeMap<ItemId, Story> = BTreeMap::new();
    let mut rule_items: BTreeMap<ItemId, usize> = BTreeMap::new();
    let mut rule_sets: BTreeMap<String, BTreeSet<ItemId>> = BTreeMap::new();
    let mut rounds: HashMap<(i64, u32), u64> = HashMap::new();
    let mut saved = Vec::new();
    let mut delays = Vec::new();
    let mut check_ms = Vec::new();
    for line in &inputs.lines {
        match &line.event {
            Event::Poll(poll) => {
                modes.insert((poll.channel, poll.source), poll.mode);
                let mode = name(poll.mode);
                *report
                    .requests
                    .by_day
                    .entry(line.at.to_string()[..10].to_owned())
                    .or_default()
                    .entry(format!("{}/{mode}", name(poll.source)))
                    .or_default() += u64::from(poll.requests);
                // Live chat follows YouTube's pace and its own backoff, apart from the pacers
                // whose budget and backoffs these measure. `by_day` still counts it.
                let paced = poll.source != Source::LiveChat;
                if paced {
                    *hours
                        .entry((mode, line.at.as_second().div_euclid(3600)))
                        .or_default() += u64::from(poll.requests);
                }
                if poll.outcome == PollOutcome::Throttled {
                    let status = poll
                        .status
                        .map_or("none".to_owned(), |code| code.to_string());
                    *report.requests.throttled.entry(status).or_default() += 1;
                }
                if poll.source == Source::MembersScan {
                    *report
                        .requests
                        .members_listing
                        .entry(name(poll.outcome))
                        .or_default() += 1;
                } else if poll.outcome == PollOutcome::Absent && paced {
                    report.requests.members_absent += 1;
                }
                if let Some(until) = poll.backoff_until.filter(|_| paced) {
                    backoffs.push((poll.start, until));
                }
                let polled = matches!(
                    poll.source,
                    Source::LiveTab | Source::Rss | Source::RssMembers
                );
                if polled && matches!(poll.outcome, PollOutcome::Ok | PollOutcome::Empty) {
                    let counts = idle
                        .entry((poll.channel, poll.youtube.clone(), name(poll.source)))
                        .or_default();
                    counts.0 += 1;
                    counts.1 += usize::from(poll.new.is_empty());
                }
            }
            Event::Item(item) => {
                let story = stories.entry(item.item).or_default();
                story.title.clone_from(&item.title);
                story.class = Some(name(item.class));
                if item.first {
                    story.first.get_or_insert((line.at, item.source));
                }
                if item.source == Source::LiveTab {
                    story.tabbed = true;
                }
                if let Some(at) = item.published {
                    story.published.get_or_insert((at, item.source));
                }
                if item.scheduled.is_some() {
                    story.scheduled = item.scheduled;
                }
                match item.live {
                    Some(Live::Upcoming) => {
                        story.upcoming.get_or_insert(line.at);
                    }
                    Some(Live::Live) if story.live.is_none() => {
                        let mode = modes
                            .get(&(item.channel, item.source))
                            .copied()
                            .unwrap_or(Mode::Foreground);
                        story.live = Some((line.at, mode));
                    }
                    _ => {}
                }
            }
            Event::Job(job) => match job.event {
                JobEvent::Queued => {
                    if let (Origin::Rule(rule), Purpose::Media) = (job.origin, job.purpose) {
                        *rule_items.entry(job.item).or_default() += 1;
                        rule_sets
                            .entry(rule.0.to_string())
                            .or_default()
                            .insert(job.item);
                    }
                }
                JobEvent::Ran => {
                    let attempts = rounds.entry((job.job.0, job.round)).or_default();
                    *attempts += 1;
                    if *attempts > 1 {
                        report.saves.retries += 1;
                    }
                    if job.reason == Some(FailureReason::BotCheck) {
                        report.requests.bot_checks += 1;
                    }
                    if let Some(failure) = job.failure {
                        *report.saves.failures.entry(name(failure)).or_default() += 1;
                        if failure == Failure::Outdated {
                            let tag = job.run.as_ref().and_then(|run| run.yt_dlp.clone());
                            report.saves.outdated.push((job.item, tag));
                        }
                    }
                    if job.purpose == Purpose::Media
                        && job.state == JobState::Done
                        && let Some(run) = &job.run
                    {
                        saved.push((job.item, run.end));
                    }
                }
            },
            Event::Account(account) => {
                let key = format!("{}/{}", name(account.trigger), name(account.outcome));
                *report.session.refreshes.entry(key).or_default() += 1;
                if account.trigger == Trigger::ExpirySignal {
                    report.session.expiry_signals += 1;
                }
                if account.outcome == AccountOutcome::SignedOut {
                    report.session.signed_out += 1;
                }
            }
            Event::Recording(recording) => {
                let recordings = &mut report.recordings;
                match &recording.event {
                    RecordingEvent::Start { seconds, .. } => {
                        recordings.started += 1;
                        delays.extend(*seconds);
                    }
                    RecordingEvent::Part { part, .. } if *part > 1 => recordings.reconnects += 1,
                    RecordingEvent::Gap { from, to } => {
                        recordings.gaps += 1;
                        #[expect(clippy::cast_possible_truncation, reason = "seconds of a stream")]
                        let seconds = (to - from).max(0.0).ceil() as i64;
                        recordings.gap_seconds += seconds;
                    }
                    RecordingEvent::End { ended, .. } => {
                        *recordings.ended.entry(name(ended)).or_default() += 1;
                    }
                    RecordingEvent::Finalized { unfinalized, .. } => {
                        recordings.unfinalized += u64::from(*unfinalized);
                    }
                    RecordingEvent::Missed => recordings.missed += 1,
                    RecordingEvent::Probe { verdict } => {
                        *recordings.verdicts.entry(name(verdict)).or_default() += 1;
                    }
                    RecordingEvent::Provisional
                    | RecordingEvent::Part { .. }
                    | RecordingEvent::PartEnd { .. }
                    | RecordingEvent::Unplaced { .. }
                    | RecordingEvent::HandOff { .. } => {}
                }
            }
            Event::Promotion(event) => {
                let key = match event {
                    PromotionEvent::Begin { .. } => "begin".to_owned(),
                    PromotionEvent::Probe { watch, outcome, .. } => match watch {
                        Some(watch) => format!("probe/{}", name(watch)),
                        None => format!("probe/{}", name(outcome)),
                    },
                    PromotionEvent::Save { stage, outcome, .. } => {
                        format!("save/{}/{}", name(stage), name(outcome))
                    }
                    PromotionEvent::Switch { reason, .. } => format!("switch/{}", name(reason)),
                    PromotionEvent::Check {
                        stage,
                        verdict,
                        elapsed_ms,
                        ..
                    } => {
                        check_ms.push(*elapsed_ms as i64);
                        format!("check/{}/{}", name(stage), name(verdict))
                    }
                    PromotionEvent::Applied { stage, outcome, .. } => {
                        let kind = serde_json::to_value(outcome)
                            .ok()
                            .and_then(|value| value.get("kind")?.as_str().map(str::to_owned))
                            .unwrap_or_default();
                        format!("applied/{}/{kind}", name(stage))
                    }
                    PromotionEvent::Settle { reason, .. } => format!("settle/{}", name(reason)),
                    PromotionEvent::Trash { outcome, .. } => format!("trash/{}", name(outcome)),
                };
                *report.promotion.steps.entry(key).or_default() += 1;
            }
            Event::Setlist(check) => {
                let setlists = &mut report.setlists;
                *setlists.checks.entry(name(check.outcome)).or_default() += 1;
                setlists.first += u64::from(check.first);
                setlists.extra += u64::from(check.extra_pages > 0);
                setlists.extra_pages += u64::from(check.extra_pages);
                setlists.extra_found += u64::from(check.extra_found);
                setlists.requests += u64::from(check.requests);
                setlists.bytes += check.bytes;
            }
            Event::App(_)
            | Event::Tool(_)
            | Event::Notify(_)
            | Event::Detection(_)
            | Event::ChatReplay(_)
            | Event::Summary(_)
            | Event::LanguageRuntime(_)
            | Event::LanguageApi(_)
            | Event::Translation(_)
            | Event::Transcript(_)
            | Event::MusicDownload(_) => {}
        }
    }
    report.recordings.start_delay = Stats::of(delays);
    report.promotion.check_ms = Stats::of(check_ms);

    for ((mode, _), count) in &hours {
        let peak = report.requests.peak_hour.entry(mode.clone()).or_default();
        *peak = (*peak).max(*count);
    }
    for mode in report.requests.peak_hour.keys() {
        let counts: Vec<_> = hours
            .iter()
            .filter(|((key, _), _)| key == mode)
            .map(|(_, count)| *count)
            .collect();
        let mean = counts.iter().sum::<u64>() as f64 / counts.len() as f64;
        report.requests.mean_hour.insert(mode.clone(), mean);
    }
    report.requests.backed_off_minutes = merged(backoffs).as_mins();

    let class = |item: &ItemId, story: &Story| {
        inputs
            .discoveries
            .get(item)
            .map(|(class, _)| class.clone())
            .or_else(|| story.class.clone())
    };
    let mut live_delays: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut leads = Vec::new();
    let mut vod_delays: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (item, story) in &stories {
        let info = inputs.info.get(item);
        let is_new = class(item, story).as_deref() == Some("new");
        let stream = story.upcoming.is_some() || story.live.is_some();
        if let Some((seen, mode)) = story.live {
            match info.and_then(|info| info.started).or(story.scheduled) {
                Some(start) => live_delays
                    .entry(name(mode))
                    .or_default()
                    .push(seconds(start, seen)),
                None => report.live.unknown_start += 1,
            }
        }
        if let (Some(seen), Some(scheduled)) = (story.upcoming, story.scheduled) {
            leads.push(seconds(seen, scheduled));
        }
        let Some((first, source)) = story.first else {
            continue;
        };
        let seen = |length| Seen {
            item: *item,
            title: story.title.clone(),
            source: name(source),
            length,
        };
        let was_live = story.tabbed || info.is_some_and(|info| info.was_live);
        if is_new && was_live && !stream {
            report
                .live
                .after_end
                .push(seen(info.and_then(|info| info.duration_s)));
        }
        if is_new
            && !stream
            && !was_live
            && let Some((published, feed)) = story.published
        {
            vod_delays
                .entry(name(feed))
                .or_default()
                .push(seconds(published, first));
        }
        if is_new && matches!(source, Source::RecentScan | Source::FullScan) {
            report.vod.fallback_only.push(seen(None));
        }
    }
    report.live.delay = live_delays
        .into_iter()
        .map(|(mode, delays)| (mode, Stats::of(delays)))
        .collect();
    report.lead = Stats::of(leads);
    report.vod.delay = vod_delays
        .into_iter()
        .map(|(feed, delays)| (feed, Stats::of(delays)))
        .collect();
    report.idle = idle
        .into_iter()
        .map(|((channel, youtube, source), (polls, empty))| Idle {
            channel,
            youtube,
            source,
            polls,
            empty,
            share: empty as f64 / polls as f64,
        })
        .collect();

    report.rules.queued = rule_sets
        .into_iter()
        .map(|(rule, items)| (rule, items.len()))
        .collect();
    for (item, count) in rule_items {
        if count > 1 {
            report.rules.twice.push(item);
        }
        let story = stories.get(&item);
        let class = inputs
            .discoveries
            .get(&item)
            .map(|(class, _)| class.clone())
            .or_else(|| story.and_then(|story| story.class.clone()));
        if let Some(class) = class.filter(|class| class != "new") {
            report.rules.not_new.push((item, class));
        }
    }

    let delays = saved
        .into_iter()
        .filter_map(|(item, end)| {
            let found = inputs
                .discoveries
                .get(&item)
                .map(|(_, at)| *at)
                .or_else(|| stories.get(&item)?.first.map(|(at, _)| at))?;
            Some(seconds(found, end))
        })
        .collect();
    report.saves.discovery_to_saved = Stats::of(delays);
    report
}

/// The total length of `spans`, counting overlaps once.
fn merged(mut spans: Vec<(Timestamp, Timestamp)>) -> SignedDuration {
    spans.sort();
    let mut total = SignedDuration::ZERO;
    let mut current: Option<(Timestamp, Timestamp)> = None;
    for (start, end) in spans {
        current = match current {
            Some((from, to)) if start <= to => Some((from, to.max(end))),
            Some((from, to)) => {
                total += from.duration_until(to);
                Some((start, end))
            }
            None => Some((start, end)),
        };
    }
    if let Some((from, to)) = current {
        total += from.duration_until(to);
    }
    total
}

fn stats(stats: &Stats) -> String {
    match (stats.p50, stats.p90, stats.max) {
        (Some(p50), Some(p90), Some(max)) => format!(
            "n={} p50={} p90={} max={}",
            stats.count,
            span(p50),
            span(p90),
            span(max)
        ),
        _ => "n=0".to_owned(),
    }
}

fn span(seconds: i64) -> String {
    let sign = if seconds < 0 { "-" } else { "" };
    let seconds = seconds.abs();
    match seconds {
        0..60 => format!("{sign}{seconds}s"),
        60..3600 => format!("{sign}{}m{:02}s", seconds / 60, seconds % 60),
        _ => format!("{sign}{}h{:02}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// The report as text.
pub fn text(report: &Report) -> String {
    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    let window = |at: Option<Timestamp>| at.map_or("-".to_owned(), |at| at.to_string());
    line(format!(
        "Alpha report {} to {}: {} lines, {} unreadable",
        window(report.from),
        window(report.to),
        report.lines,
        report.unreadable
    ));

    line("\n## Requests".into());
    for (day, counts) in &report.requests.by_day {
        let counts: Vec<_> = counts.iter().map(|(key, n)| format!("{key}={n}")).collect();
        line(format!("{day}  {}", counts.join(" ")));
    }
    for (mode, peak) in &report.requests.peak_hour {
        let mean = report
            .requests
            .mean_hour
            .get(mode)
            .copied()
            .unwrap_or_default();
        line(format!(
            "{mode}: peak {peak}/h, mean {mean:.1}/h over active hours"
        ));
    }
    let throttled: Vec<_> = report
        .requests
        .throttled
        .iter()
        .map(|(status, n)| format!("{status}={n}"))
        .collect();
    line(format!(
        "throttled polls: {}; bot checks in saves: {}; backed off {} min; no members feed: {}",
        if throttled.is_empty() {
            "0".to_owned()
        } else {
            throttled.join(" ")
        },
        report.requests.bot_checks,
        report.requests.backed_off_minutes,
        report.requests.members_absent
    ));
    let listing: Vec<_> = report
        .requests
        .members_listing
        .iter()
        .map(|(outcome, n)| format!("{outcome}={n}"))
        .collect();
    line(format!(
        "members listing: {}",
        if listing.is_empty() {
            "0".to_owned()
        } else {
            listing.join(" ")
        }
    ));

    line("\n## Live detection".into());
    for (mode, delay) in &report.live.delay {
        line(format!("{mode}: {}", stats(delay)));
    }
    line(format!("start unknown: {}", report.live.unknown_start));
    line(format!(
        "lead from upcoming to scheduled start: {}",
        stats(&report.lead)
    ));
    line(format!(
        "first seen after it ended: {}",
        report.live.after_end.len()
    ));
    for seen in &report.live.after_end {
        let length = seen.length.map_or("?".to_owned(), span);
        line(format!(
            "  {} {} ({length}) via {}",
            seen.item, seen.title, seen.source
        ));
    }

    line("\n## Uploads".into());
    for (feed, delay) in &report.vod.delay {
        line(format!("{feed}: {}", stats(delay)));
    }
    line(format!(
        "found only by a fallback scan: {}",
        report.vod.fallback_only.len()
    ));
    for seen in &report.vod.fallback_only {
        line(format!(
            "  {} {} via {}",
            seen.item, seen.title, seen.source
        ));
    }

    line("\n## Polls that found nothing new".into());
    for idle in &report.idle {
        line(format!(
            "{} {}: {}/{} ({:.0}%)",
            idle.youtube,
            idle.source,
            idle.empty,
            idle.polls,
            idle.share * 100.0
        ));
    }

    line("\n## Rules".into());
    for (rule, count) in &report.rules.queued {
        line(format!("rule {rule}: {count} items"));
    }
    line(format!("queued twice: {}", report.rules.twice.len()));
    for item in &report.rules.twice {
        line(format!("  {item}"));
    }
    line(format!(
        "queued though not new: {}",
        report.rules.not_new.len()
    ));
    for (item, class) in &report.rules.not_new {
        line(format!("  {item} {class}"));
    }

    line("\n## Saves".into());
    line(format!(
        "discovery to saved: {}",
        stats(&report.saves.discovery_to_saved)
    ));
    let failures: Vec<_> = report
        .saves
        .failures
        .iter()
        .map(|(class, n)| format!("{class}={n}"))
        .collect();
    line(format!("failed attempts: {}", failures.join(" ")));
    line(format!("retries: {}", report.saves.retries));
    for (item, tag) in &report.saves.outdated {
        line(format!(
            "  outdated {item} with {}",
            tag.as_deref().unwrap_or("?")
        ));
    }

    line("\n## Session".into());
    for (key, n) in &report.session.refreshes {
        line(format!("{key}: {n}"));
    }
    line(format!(
        "expiry signals: {}; signed out: {}",
        report.session.expiry_signals, report.session.signed_out
    ));

    let recordings = &report.recordings;
    line("\n## Recordings".into());
    line(format!(
        "started: {}; start delay: {}",
        recordings.started,
        stats(&recordings.start_delay)
    ));
    line(format!(
        "reconnects: {}; gaps: {} ({} s); missed: {}; unfinalized parts: {}",
        recordings.reconnects,
        recordings.gaps,
        recordings.gap_seconds,
        recordings.missed,
        recordings.unfinalized
    ));
    let counts = |counts: &BTreeMap<String, u64>| {
        counts
            .iter()
            .map(|(key, n)| format!("{key}={n}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    line(format!("ended: {}", counts(&recordings.ended)));
    line(format!("probe verdicts: {}", counts(&recordings.verdicts)));
    line("\n## Promotion".into());
    for (key, n) in &report.promotion.steps {
        line(format!("{key}: {n}"));
    }
    line(format!("check: {}", stats(&report.promotion.check_ms)));
    let setlists = &report.setlists;
    line("\n## Setlists".into());
    line(format!("checks: {}", counts(&setlists.checks)));
    line(format!(
        "first collections: {}; with extra pages: {} ({} pages); found there: {}",
        setlists.first, setlists.extra, setlists.extra_pages, setlists.extra_found
    ));
    line(format!(
        "requests: {}; bytes: {}",
        setlists.requests, setlists.bytes
    ));
    out
}
