//! What the seeded Workspace knows beyond its index: subscriptions, discoveries, rules, jobs,
//! resume positions and the analysis that song pages read.

use std::sync::Mutex;

use fermata_core::archive::{Archive, ItemId, Tab};
use fermata_core::channels::Airing;
use fermata_core::index::{AudioInput, AudioResult, Workspace};
use fermata_core::music::detection::{Analysis, Range};
use fermata_core::queue::{self, Account, Context, Next, Origin, Outcome, Purpose, setlists};
use fermata_core::rules::{self, Action, Condition, Kind, Rule, RuleId};
use fermata_core::youtube::Backoff;
use fermata_core::youtube::catalog::{Feed, ScanMode};
use fermata_core::youtube::download::{FailureReason, Quality};
use jiff::SignedDuration;

use crate::scale::{Phases, Seeded, SeededItem, describe};
use crate::text::{COMMON_WORD, spread};
use crate::{Result, now, refresh_songs, youtube};

pub fn seed(
    archive: &mut Archive,
    mut workspace: Workspace,
    channels: &[Seeded],
    phases: &mut Phases,
) -> Result {
    workspace.set_automation(true)?;
    for channel in channels.iter().filter(|channel| channel.subscribed) {
        follow(archive, &mut workspace, channel)?;
    }
    phases.done("discoveries");
    let all: Vec<&SeededItem> = channels.iter().flat_map(|channel| &channel.items).collect();
    let mut workspace = jobs(archive, workspace, channels, &all)?;
    phases.done("jobs");
    for item in &all {
        if item.saved && item.one_in(10, 50) {
            let seconds = 30 + spread(item.serial, 51) % 5000;
            workspace.set_position(item.id, seconds as f64)?;
        }
        if item.saved && item.is_sung() {
            let version = archive.catalog().items[&item.id].record.versions()[0].id;
            let spans = (0..24)
                .map(|song| f64::from(195 + song * 180))
                .map(|start| Range {
                    start,
                    end: start + 170.0,
                })
                .collect();
            let audio = Analysis {
                duration: 5400.0,
                spans,
            };
            let result = AudioResult {
                model_version: 1,
                audio,
            };
            workspace.save_audio(&AudioInput::Local(version), &result)?;
        }
    }
    setlists::sync(archive, &mut workspace, now())?;
    refresh_songs(&mut workspace)?;
    phases.done("positions, analysis, setlist checks and song lines");
    describe(archive, &workspace)
}

/// Subscribes 30 days ago, so the first scan finds a new item for each day since and a baseline
/// before. The Live tab then lists what airs or is ahead.
fn follow(archive: &mut Archive, workspace: &mut Workspace, channel: &Seeded) -> Result {
    workspace.subscribe(channel.id, now() - SignedDuration::from_hours(30 * 24))?;
    let rule = |kinds, words, action| Rule {
        id: RuleId(0),
        condition: Condition {
            kinds,
            words,
            ..Condition::default()
        },
        action,
    };
    let singing = vec![COMMON_WORD.to_owned()];
    let mut rules = [
        rule(vec![Kind::Shorts], Vec::new(), Action::Skip),
        rule(vec![Kind::Live], singing, Action::Save(Quality::Best)),
    ];
    workspace.set_rules(channel.id, &mut rules)?;
    let source = (channel.id, &channel.source);
    let dated = (channel.items.iter())
        .filter_map(|item| Some((item.video.as_str(), item.title.as_str(), item.at?)));
    let feed = youtube::feed(dated);
    let mode = ScanMode::Feed(Feed::Uploads);
    youtube::list(archive, workspace, source, mode, feed, now())?;
    workspace.mark_source_scanned(&channel.source, now())?;
    let listed: Vec<_> = (channel.items.iter())
        .filter_map(|item| {
            let (badge, date) = match item.airing? {
                Airing::Live => ("LIVE", ""),
                Airing::Upcoming => ("Upcoming", "Scheduled for 12/5/26, 6:30 PM"),
            };
            Some(youtube::video(&item.video, &item.title, badge, date))
        })
        .collect();
    if !listed.is_empty() {
        let page = youtube::tab("/streams", listed);
        youtube::list(archive, workspace, source, ScanMode::Live, page, now())?;
    }
    Ok(())
}

/// No account, whose session a blocked save waits to change.
struct SignedOut;

impl Account for SignedOut {
    fn signed_in(&self) -> bool {
        false
    }

    fn session(&self) -> u64 {
        0
    }

    fn sign_in(&self) -> Option<u64> {
        None
    }
}

/// Finished, failed, cancelled and blocked saves first, each run as the queue runs one,
/// then the waiting ones: what the rules save, a batch of the largest channel, and saves by hand.
fn jobs(
    archive: &Archive,
    mut workspace: Workspace,
    channels: &[Seeded],
    all: &[&SeededItem],
) -> Result<Workspace> {
    let add = |workspace: &mut Workspace, item: ItemId| {
        let (purpose, quality) = (Purpose::Media, Quality::Best);
        queue::enqueue(workspace, item, purpose, quality, Origin::User, now())
    };
    let failed = |reason| Outcome::Failed {
        reason,
        detail: "made up by channel-check".into(),
    };
    let shared = Mutex::new(workspace);
    let backoffs = [
        Mutex::new(Backoff::default()),
        Mutex::new(Backoff::default()),
    ];
    for item in all.iter().filter(|item| item.at.is_some()) {
        let outcome = match spread(item.serial, 60) % 200 {
            _ if item.saved && item.one_in(4, 61) => Outcome::Done,
            _ if item.saved => continue,
            0..4 => failed(FailureReason::NotYoutube),
            4..8 => Outcome::Cancelled,
            8 => failed(FailureReason::SignInRequired),
            _ => continue,
        };
        add(&mut shared.lock().expect("no panic"), item.id)?;
        let ran = queue::run_next(
            &shared,
            &backoffs[0],
            &backoffs[1],
            &SignedOut,
            &[],
            now,
            |job| (job.item == item.id).then_some((outcome, Context::Anonymous)),
        )?;
        if !matches!(ran, Next::Ran(_)) {
            return Err(format!("the queue ran another save: {ran:?}").into());
        }
    }
    workspace = shared.into_inner().expect("no panic");
    rules::apply(archive, &mut workspace, now())?;
    let batch = Condition {
        kinds: vec![Kind::Videos],
        ..Condition::default()
    };
    let (largest, best) = (channels[0].id, Quality::Best);
    rules::start_batch(
        archive,
        &mut workspace,
        largest,
        batch,
        best,
        Some(2000),
        now(),
    )?;
    for item in (all.iter()).filter(|item| !item.saved && item.is_ended(Tab::Videos)) {
        if item.one_in(50, 62) {
            add(&mut workspace, item.id)?;
        }
    }
    Ok(workspace)
}
