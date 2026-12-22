use super::*;
use crate::discovery::{Class, Listing, Sighting};
use crate::queue::{self, Origin, Purpose, State};
use crate::rules::{self, Action, Condition, Rule, RuleId};
use crate::youtube::catalog::Broadcast;
use crate::youtube::download::Quality;

fn at(minute: i64) -> Timestamp {
    Timestamp::from_second(1_900_000_000 + minute * 60).unwrap()
}

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    channel: ChannelId,
    source: SourceId,
    /// Last, so the files inside close before it goes.
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let source = SourceId::youtube(ID);
        let channel =
            register_youtube_channel(&mut archive, &mut workspace, source.clone(), "Fake", at(0))
                .unwrap();
        workspace.set_automation(true).unwrap();
        workspace.mark_source_scanned(&source, at(1)).unwrap();
        Self {
            archive,
            workspace,
            channel,
            source,
            _dir: dir,
        }
    }

    fn item(&mut self, title: &str) -> ItemId {
        let item = Item::new(title, Some(SourceId::youtube(title)));
        let _saved = (self.archive)
            .create_item(self.channel, &item, None, &[], &mut self.workspace)
            .unwrap();
        item.id()
    }

    /// Lists `item` now, as published at `published`.
    fn discover(&mut self, item: ItemId, published: Timestamp) -> Class {
        let listing: Listing = (self.workspace)
            .listing(self.channel, &self.source)
            .unwrap()
            .unwrap();
        let sighting = Sighting {
            published: Some(Published::Exact { at: published }),
            broadcast: Some(Some(Broadcast::Live)),
            seen: published,
        };
        (self.workspace)
            .record_discovery(&listing, item, &sighting)
            .unwrap()
            .class
    }

    fn rule(&mut self) -> RuleId {
        let mut rules = [Rule {
            id: RuleId(0),
            condition: Condition::default(),
            action: Action::Save(Quality::Best),
        }];
        (self.workspace)
            .set_rules(self.channel, &mut rules)
            .unwrap();
        rules[0].id
    }

    fn queue(&mut self, item: ItemId, purpose: Purpose, origin: Origin) {
        queue::enqueue(
            &mut self.workspace,
            item,
            purpose,
            Quality::Best,
            origin,
            at(2),
        )
        .unwrap();
    }

    fn state(&self, item: ItemId, purpose: Purpose) -> Option<State> {
        (self.workspace.job(item, purpose).unwrap()).map(|job| job.state)
    }

    fn remove(&mut self) -> Removed {
        remove_channel(&self.archive, &mut self.workspace, self.channel).unwrap()
    }

    fn register(&mut self, name: &str, now: Timestamp) -> ChannelId {
        register_youtube_channel(
            &mut self.archive,
            &mut self.workspace,
            self.source.clone(),
            name,
            now,
        )
        .unwrap()
    }
}

#[test]
fn removing_a_channel_ends_its_collecting_and_leaves_saves_by_hand() {
    let mut f = Fixture::new();
    let [ruled, waits, batched, asked, recorded, pending] =
        ["ruled", "waits", "batched", "asked", "recorded", "pending"].map(|title| f.item(title));
    // The save of a rule that the person deleted before.
    let orphan = f.item("orphan");
    f.queue(orphan, Purpose::Media, Origin::Rule(RuleId(99)));
    let rule = f.rule();
    f.queue(ruled, Purpose::Media, Origin::Rule(rule));
    f.queue(ruled, Purpose::Chat, Origin::Rule(rule));
    f.queue(waits, Purpose::Record, Origin::Rule(rule));
    f.queue(asked, Purpose::Media, Origin::User);
    f.queue(recorded, Purpose::Record, Origin::User);
    for item in [waits, recorded, pending] {
        assert_eq!(f.discover(item, at(5)), Class::New);
    }
    let new = |f: &Fixture| {
        home_list(&f.archive, &f.workspace, HomeList::New)
            .unwrap()
            .len()
    };
    assert_eq!(new(&f), 3);
    let words = Condition {
        words: vec!["batched".into()],
        ..Condition::default()
    };
    let started = rules::start_batch(
        &f.archive,
        &mut f.workspace,
        f.channel,
        words.clone(),
        Quality::Best,
        None,
        at(3),
    );
    assert!(started.unwrap().is_some());

    let removed = f.remove();

    let cancelled: std::collections::BTreeSet<_> =
        removed.cancelled.iter().map(|job| job.item).collect();
    assert_eq!(cancelled, [ruled, batched, orphan].into());
    assert!(
        removed
            .cancelled
            .iter()
            .all(|job| job.state == State::Cancelled)
    );
    assert_eq!(removed.recordings, [waits]);
    assert_eq!(f.state(asked, Purpose::Media), Some(State::Waiting));
    assert!(!f.workspace.is_subscribed(f.channel).unwrap());
    assert!(f.workspace.rules(f.channel).unwrap().is_empty());
    assert!(f.workspace.batches(f.channel).unwrap().is_empty());
    assert!(f.workspace.pending_discoveries().unwrap().is_empty());
    assert!(airings(&f.workspace).unwrap().is_empty());
    assert_eq!(new(&f), 0);
    assert_eq!(f.archive.catalog().items.len(), 7);
    assert_eq!(f.state(ruled, Purpose::Chat), Some(State::Waiting));
    assert_eq!(f.state(orphan, Purpose::Media), Some(State::Cancelled));

    // Registered again, a batch takes what was cancelled.
    queue::cancel(&mut f.workspace, waits, Purpose::Record).unwrap();
    f.register("Fake", at(60));
    let found = rules::preview(&f.archive, &f.workspace, f.channel, &Condition::default());
    let queueable: std::collections::BTreeSet<_> = found.unwrap().queueable.into_iter().collect();
    assert_eq!(queueable, [ruled, waits, batched, orphan, pending].into());
}

#[test]
fn a_removed_channel_registers_again_as_itself_and_starts_over() {
    let mut f = Fixture::new();
    let before = f.item("before");
    f.remove();
    let gap = f.item("gap");
    assert_eq!(f.register("Renamed", at(60)), f.channel);
    assert_eq!(f.archive.catalog().channels.len(), 1);
    let detail = channel_detail(&f.archive, &f.workspace, f.channel).unwrap();
    assert!(detail.subscribed);
    assert_eq!(detail.name, "Renamed");
    assert_eq!(detail.items.len(), 2);
    // Neither what it had nor what came meanwhile is new, even while on the air.
    assert!(!f.workspace.is_source_scanned(&f.source).unwrap());
    for item in [before, gap] {
        assert_eq!(f.discover(item, at(30)), Class::Baseline);
    }
    let after = f.item("after");
    assert_eq!(f.discover(after, at(61)), Class::New);
}
