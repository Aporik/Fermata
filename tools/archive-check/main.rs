//! Archive probes that need real processes or real timing. Uses disposable folders only.
//!
//! - `kill [rounds]` kills a writer mid-save and checks that the Archive recovers, that clearing
//!   `staging/` loses no completed save, and that the first broadcast start saved stays and dates
//!   the item.
//! - `scan [item counts...]` times scans and compares bytes read with record and media sizes.
//! - `trash` kills a writer at each step of a discard, a restore, and the deletion 7 days after a
//!   discard, and checks that the version stays listed, restorable, and in one place.
//! - `user` kills a writer at each step of a `user.json` edit, with and without keeping the
//!   replaced record, and of a collection's creation, edit, and deletion, and checks that one
//!   complete record stays and that a retry finishes.
//! - `records` checks posts, playlists, music, transcripts and summaries at every publication step.
//! - `place` kills a writer at each step of a redownload placed on its item's clock, and checks
//!   that the item keeps its old record or holds the whole placement, and that a retry finishes.
//! - `first` kills a writer at each step of an item's first save, and checks that the item is whole
//!   in its named folder, and that a retry finishes there.

mod music;
mod records;
mod transcript;
use std::env::{args, current_exe};
use std::error::Error;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::Path;
use std::process::{Command, Stdio, id};
use std::time::{Duration, Instant};

use fermata_core::MediaKind;
use fermata_core::archive::{
    self, Archive, Channel, Collection, CollectionId, Download, Item, ItemId, Live, Origin,
    Placement, ProblemKind, Published, Reason, Saved, SourceId, Span, Step, TRASH_KEPT, VersionId,
};
use fermata_core::index::Workspace;
use jiff::{SignedDuration, Timestamp};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const PAYLOAD_BYTES: u64 = 64 * 1024 * 1024;
/// NTFS allows 1023 links to one file.
const ITEMS_PER_PAYLOAD: usize = 1000;
const SCANS: usize = 7;

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["write", root, database] => write_until_killed(Path::new(root), Path::new(database)),
        ["trash"] => trash(),
        ["trash-write", root, database, operation, step] => {
            trash_until_killed(Path::new(root), Path::new(database), operation, step)
        }
        ["user"] => user(),
        ["user-write", root, database, operation, step] => {
            user_until_killed(Path::new(root), Path::new(database), operation, step)
        }
        ["records"] => { records::check()?; music::check()?; transcript::check() },
        ["records-write", root, database, op, step] => {
            record_writer(root, database, records::STEPS, step, |a, w, path| records::save(a, w, path, op))
        }
        ["music-write", root, database, op, step] => {
            record_writer(root, database, music::STEPS, step, |a, w, path| music::save(a, w, path, op))
        }
        ["transcript-write", root, database, op, step] => {
            record_writer(root, database, transcript::STEPS, step, |a, w, _| transcript::save(a, w, op))
        }
        ["place"] => place(),
        ["place-write", root, database, _, step] => {
            place_until_killed(Path::new(root), Path::new(database), step)
        }
        ["first"] => first(),
        ["first-write", root, database, _, step] => {
            first_until_killed(Path::new(root), Path::new(database), step)
        }
        ["kill"] => kill(20),
        ["kill", rounds] => kill(rounds.parse()?),
        ["scan"] => scan(&[100, 1_000, 10_000]),
        ["scan", ref counts @ ..] => {
            let counts: std::result::Result<Vec<_>, _> = counts.iter().map(|n| n.parse()).collect();
            scan(&counts?)
        }
        _ => Err(
            "usage: archive-check kill [rounds] | scan [item counts...] | trash | user | place | first | records"
                .into(),
        ),
    }
}

fn record_writer(
    root: &str,
    database: &str,
    steps: &[Step],
    step: &str,
    save: impl FnOnce(&mut Archive, &mut Workspace, &Path) -> Result,
) -> Result {
    let mut archive = Archive::open(root)?;
    let mut workspace = Workspace::open(database)?;
    let step = steps
        .iter()
        .find(|s| format!("{s:?}") == step)
        .ok_or("unknown step")?;
    archive.interrupt_at(Some(*step));
    stop_and_wait(save(&mut archive, &mut workspace, Path::new(database)))
}

fn indexed(saved: Saved) -> Result {
    match saved {
        Saved::Indexed => Ok(()),
        Saved::IndexStale(error) => Err(error.into()),
    }
}

/// Updates one item and creates others until the parent kills this process.
fn write_until_killed(root: &Path, database: &Path) -> Result {
    let mut archive = Archive::open(root)?;
    let mut workspace = Workspace::open(database)?;
    let channel = *archive
        .catalog()
        .channels
        .keys()
        .next()
        .ok_or("no channel")?;
    let updated = archive
        .catalog()
        .items
        .values()
        .find(|item| item.record.title.starts_with("update"))
        .ok_or("no item")?
        .record
        .id();
    println!("ready");
    for number in 0.. {
        let media = archive.stage_media(MediaKind::Audio, Origin::Download)?;
        fs::write(media.path(), b"payload")?;
        let title = format!("update {number}");
        indexed(
            archive.update_item(updated, Some(&media), &[], &mut workspace, |item| {
                item.title = title;
                // Each later start differs, and none replaces the first.
                let _: Timestamp = item.keep_started(started() + SignedDuration::from_secs(number));
            })?,
        )?;
        let item = Item::new("created", None);
        indexed(archive.create_item(channel, &item, None, &[], &mut workspace)?)?;
    }
    Ok(())
}

/// The first broadcast start that [`write_until_killed`] saves.
fn started() -> Timestamp {
    Timestamp::from_second(1_800_000_000).expect("in range")
}

fn kill(rounds: u64) -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("archive");
    let database = dir.path().join("workspace.db");
    let mut archive = Archive::create(&root)?;
    let mut workspace = Workspace::open(&database)?;
    let channel = Channel::new("Creator", vec![]);
    let item = Item::new("update", None);
    indexed(archive.create_channel(&channel, &mut workspace)?)?;
    indexed(archive.create_item(channel.id(), &item, None, &[], &mut workspace)?)?;
    workspace.set_setting("theme", "dark")?;
    drop((archive, workspace));

    let (mut items, mut versions, mut interrupted) = (1, 0, 0);
    let mut leftovers = 0;
    for round in 0..rounds {
        let mut writer = Command::new(current_exe()?)
            .arg("write")
            .args([&root, &database])
            .stdout(Stdio::piped())
            .spawn()?;
        let mut ready = String::new();
        BufReader::new(writer.stdout.take().ok_or("no output")?).read_line(&mut ready)?;
        let second = Archive::open(&root).err();
        #[expect(clippy::disallowed_methods, reason = "varies when the writer dies")]
        std::thread::sleep(Duration::from_millis(40 + round * 7 % 50));
        writer.kill()?;
        writer.wait()?;
        if !matches!(second, Some(archive::Error::InUse(_))) {
            return Err(format!("a second instance was not rejected: {second:?}").into());
        }

        let mut archive = Archive::open(&root)?;
        let cleared = archive.leftovers()?.clear();
        if !cleared.failures.is_empty() || fs::read_dir(root.join("staging"))?.next().is_some() {
            return Err(format!("staging leftovers stayed: {cleared:?}").into());
        }
        leftovers += cleared.entries;
        archive.rescan()?;
        let catalog = archive.catalog();
        let saved = &catalog.items[&item.id()];
        if catalog.items.len() < items || saved.record.versions().len() < versions {
            return Err("a completed save disappeared".into());
        }
        items = catalog.items.len();
        versions = saved.record.versions().len();
        interrupted = catalog.problems.len();
        for problem in &catalog.problems {
            let expected = matches!(
                problem.kind,
                ProblemKind::MissingRecord | ProblemKind::UnlistedMedia(_)
            );
            if !expected {
                return Err(format!("unexpected damage: {problem:?}").into());
            }
        }
        let mut workspace = Workspace::open(&database)?;
        archive.reindex(&mut workspace)?;
        if workspace.items()? != archive.catalog().items
            || workspace.setting("theme")?.as_deref() != Some("dark")
        {
            return Err("the index or settings did not recover".into());
        }
        // Each update that adds a version keeps a start in the same record.
        let record = &archive.catalog().items[&item.id()].record;
        let expected = (!record.versions().is_empty()).then(started);
        let dated = workspace.dates()?.of(record);
        if record.started() != expected
            || expected.is_some_and(|at| dated != Some(Published::Exact { at }))
        {
            let found = record.started();
            return Err(
                format!("the first start was lost or replaced: {found:?}, {dated:?}").into(),
            );
        }
    }
    println!(
        "{rounds} kills: {items} items and {versions} media versions intact, \
         {interrupted} incomplete saves reported, {leftovers} staging leftovers cleared, \
         first broadcast start kept and dated, second instance rejected every time"
    );
    Ok(())
}

const OPERATIONS: [(&str, [Step; 5]); 3] = [
    (
        "discard",
        [
            Step::RevisionWritten,
            Step::RevisionPublished,
            Step::RecordWritten,
            Step::RecordPublished,
            Step::Moved,
        ],
    ),
    (
        "restore",
        [
            Step::Moved,
            Step::RevisionWritten,
            Step::RevisionPublished,
            Step::RecordWritten,
            Step::RecordPublished,
        ],
    ),
    (
        "delete",
        [
            Step::Deleted,
            Step::RevisionWritten,
            Step::RevisionPublished,
            Step::RecordWritten,
            Step::RecordPublished,
        ],
    ),
];

/// A live item with a recording and its VOD, which is the representative.
struct Broadcast {
    item: ItemId,
    recording: VersionId,
    vod: VersionId,
}

impl Broadcast {
    fn create(archive: &mut Archive, workspace: &mut Workspace) -> Result<Self> {
        let channel = Channel::new("Creator", vec![]);
        indexed(archive.create_channel(&channel, workspace)?)?;
        let mut item = Item::new("Broadcast", Some(SourceId::youtube("live")));
        item.live = Some(Live::Provisional);
        let recording = archive.stage_media(MediaKind::Video, Origin::Recording)?;
        fs::write(recording.path(), b"recording")?;
        indexed(archive.create_item(channel.id(), &item, Some(&recording), &[], workspace)?)?;
        let vod = archive.stage_media(MediaKind::Video, Origin::Vod)?;
        fs::write(vod.path(), b"vod")?;
        indexed(archive.update_item(item.id(), Some(&vod), &[], workspace, |_| {})?)?;
        Ok(Self {
            item: item.id(),
            recording: recording.version().id,
            vod: vod.version().id,
        })
    }

    fn find(archive: &Archive) -> Result<Self> {
        let entry = archive.catalog().items.values().next().ok_or("no item")?;
        let record = &entry.record;
        let vod = record.versions().iter().find(|v| v.origin == Origin::Vod);
        let recording = (record.versions().iter())
            .chain(record.trash().iter().map(|t| &t.version))
            .find(|v| v.origin == Origin::Recording);
        Ok(Self {
            item: record.id(),
            recording: recording.ok_or("no recording")?.id,
            vod: vod.ok_or("no VOD")?.id,
        })
    }

    fn run(&self, operation: &str, archive: &mut Archive, workspace: &mut Workspace) -> Result {
        let saved = match operation {
            "discard" => {
                let vod = self.vod;
                archive.discard(
                    self.item,
                    &[self.recording],
                    Reason::Covered,
                    workspace,
                    |item| {
                        assert!(item.set_representative(vod));
                    },
                )?
            }
            "restore" => archive.restore(self.item, self.recording, workspace)?,
            // Every discard here was saved before now.
            "delete" => archive.delete_expired_trash(Timestamp::now() + TRASH_KEPT, workspace)?,
            other => return Err(format!("unknown operation {other}").into()),
        };
        indexed(saved)
    }

    /// Whether the recording is listed under `versions` and whether its file exists. Fails unless
    /// the record and the files agree on one copy that the person can reach, or on none after a
    /// deletion.
    fn state(&self, archive: &Archive, deleting: bool) -> Result<(bool, bool)> {
        let catalog = archive.catalog();
        if !catalog.problems.is_empty() {
            return Err(format!("unexpected damage: {:?}", catalog.problems).into());
        }
        let entry = &catalog.items[&self.item];
        let listed = entry
            .record
            .versions()
            .iter()
            .any(|v| v.id == self.recording);
        let trashed = entry
            .record
            .trash()
            .iter()
            .any(|t| t.version.id == self.recording);
        let mut versions =
            (entry.record.versions().iter()).chain(entry.record.trash().iter().map(|t| &t.version));
        let recording = versions.find(|v| v.id == self.recording);
        let exists = |folder: &str, name: &str| archive.root().join(folder).join(name).exists();
        let in_folder = recording.is_some_and(|v| exists(&entry.folder, v.file_name()));
        let in_trash = recording.is_some_and(|v| exists("trash", &v.id_name()));
        let shown = catalog.trash.iter().any(|e| {
            e.origin.as_ref().map(|o| (o.item, o.trashed.version.id))
                == Some((self.item, self.recording))
        });
        let file = u8::from(in_folder) + u8::from(in_trash);
        let consistent = match (listed, trashed) {
            (true, false) => in_folder && !in_trash && !shown,
            (false, true) => file == 1 && shown || deleting && file == 0 && !shown,
            (false, false) => deleting && file == 0 && !shown,
            (true, true) => false,
        };
        if !consistent || entry.record.representative().is_none() {
            return Err(format!(
                "listed {listed}, trashed {trashed}, in folder {in_folder}, in trash \
                 {in_trash}, shown {shown}"
            )
            .into());
        }
        Ok((listed, file == 1))
    }
}

/// Runs one trash operation, stopping at `step`, and waits for the parent to kill this process.
fn trash_until_killed(root: &Path, database: &Path, operation: &str, step: &str) -> Result {
    let mut archive = Archive::open(root)?;
    let mut workspace = Workspace::open(database)?;
    let broadcast = Broadcast::find(&archive)?;
    let step = OPERATIONS
        .iter()
        .flat_map(|(_, steps)| steps)
        .find(|s| format!("{s:?}") == step)
        .ok_or("unknown step")?;
    archive.interrupt_at(Some(*step));
    stop_and_wait(broadcast.run(operation, &mut archive, &mut workspace))
}

/// Reports an operation that stopped at its interrupt, and waits for the parent's kill.
fn stop_and_wait(result: Result) -> Result {
    match result {
        Err(error)
            if matches!(
                error.downcast_ref(),
                Some(archive::Error::Io { source, .. }) if source.kind() == ErrorKind::Interrupted
            ) =>
        {
            println!("stopped");
        }
        result => return result.and(Err("the operation did not stop".into())),
    }
    #[expect(clippy::disallowed_methods, reason = "waits for the parent's kill")]
    std::thread::sleep(Duration::from_secs(60));
    Err("not killed".into())
}

/// Runs `subcommand` on the Archive until it stops `operation` at `step`, then kills it.
fn kill_at(subcommand: &str, root: &Path, database: &Path, operation: &str, step: Step) -> Result {
    let mut writer = Command::new(current_exe()?)
        .arg(subcommand)
        .args([root, database])
        .args([operation, &format!("{step:?}")])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stopped = String::new();
    BufReader::new(writer.stdout.take().ok_or("no output")?).read_line(&mut stopped)?;
    writer.kill()?;
    writer.wait()?;
    if stopped.trim() == "stopped" {
        Ok(())
    } else {
        Err(format!("{operation} did not reach {step:?}").into())
    }
}

fn trash() -> Result {
    let mut kills = 0;
    for (operation, steps) in OPERATIONS {
        for step in steps {
            let dir = tempfile::tempdir()?;
            let root = dir.path().join("archive");
            let database = dir.path().join("workspace.db");
            let mut archive = Archive::create(&root)?;
            let mut workspace = Workspace::open(&database)?;
            let broadcast = Broadcast::create(&mut archive, &mut workspace)?;
            if operation != "discard" {
                broadcast.run("discard", &mut archive, &mut workspace)?;
            }
            drop((archive, workspace));

            kill_at("trash-write", &root, &database, operation, step)?;
            kills += 1;

            let mut archive = Archive::open(&root)?;
            let mut workspace = Workspace::open(&database)?;
            archive.reindex(&mut workspace)?;
            let context = |error| format!("{operation} killed at {step:?}: {error}");
            let deleting = operation == "delete";
            broadcast.state(&archive, deleting).map_err(context)?;
            broadcast.run(operation, &mut archive, &mut workspace)?;
            let (listed, present) = broadcast.state(&archive, deleting).map_err(context)?;
            let expected = match operation {
                "discard" => (false, true),
                "restore" => (true, true),
                _ => (false, false),
            };
            if (listed, present) != expected {
                return Err(context("a retry did not finish".into()).into());
            }
            if operation == "discard" {
                broadcast.run("restore", &mut archive, &mut workspace)?;
                if broadcast.state(&archive, false).map_err(context)? != (true, true) {
                    return Err(context("the discarded version was not restored".into()).into());
                }
            }
            if workspace.items()? != archive.catalog().items {
                return Err(context("the index did not follow".into()).into());
            }
        }
    }
    println!(
        "{kills} kills at every step of a discard, a restore, and a 7-day deletion: each version \
         stayed listed in one place, restorable until deleted, and every retry finished"
    );
    Ok(())
}

const USER_OPERATIONS: [(&str, &[Step]); 5] = [
    (
        "edit",
        &[
            Step::RevisionWritten,
            Step::RevisionPublished,
            Step::RecordWritten,
            Step::RecordPublished,
        ],
    ),
    ("joined", &[Step::RecordWritten, Step::RecordPublished]),
    ("create", &[Step::RecordWritten, Step::RecordPublished]),
    ("rename", &[Step::RecordWritten, Step::RecordPublished]),
    ("delete", &[Step::Deleted]),
];

/// An item with notes saved at [`Work::start`], and a collection written to `collection.json`
/// beside the Archive, which is saved too unless the check creates it.
struct Work {
    item: ItemId,
    collection: Collection,
}

impl Work {
    fn start() -> Timestamp {
        "2026-01-01T00:00:00Z".parse().expect("a valid time")
    }

    fn file(root: &Path) -> std::path::PathBuf {
        root.with_file_name("collection.json")
    }

    fn create(root: &Path, database: &Path, operation: &str) -> Result<Self> {
        let mut archive = Archive::create(root)?;
        let mut workspace = Workspace::open(database)?;
        let channel = Channel::new("Creator", vec![]);
        indexed(archive.create_channel(&channel, &mut workspace)?)?;
        let item = Item::new("Video", None);
        indexed(archive.create_item(channel.id(), &item, None, &[], &mut workspace)?)?;
        indexed(
            archive.edit_user_work(item.id(), Self::start(), &mut workspace, |work| {
                work.notes = "old".into();
            })?,
        )?;
        let collection = Collection::new("Old", vec![item.id()], started());
        fs::write(Self::file(root), serde_json::to_vec(&collection)?)?;
        if operation != "create" {
            indexed(archive.create_collection(&collection, &mut workspace)?)?;
        }
        Ok(Self {
            item: item.id(),
            collection,
        })
    }

    fn find(root: &Path) -> Result<Self> {
        let archive = Archive::open(root)?;
        let item = *archive.catalog().items.keys().next().ok_or("no item")?;
        let collection = serde_json::from_slice(&fs::read(Self::file(root))?)?;
        Ok(Self { item, collection })
    }

    fn id(&self) -> CollectionId {
        self.collection.id()
    }

    fn run(&self, operation: &str, archive: &mut Archive, workspace: &mut Workspace) -> Result {
        let notes = |work: &mut archive::UserWork| work.notes = "new".into();
        let saved = match operation {
            "edit" => {
                let at = Self::start() + jiff::SignedDuration::from_hours(1);
                archive.edit_user_work(self.item, at, workspace, notes)?
            }
            "joined" => {
                let at = Self::start() + jiff::SignedDuration::from_mins(1);
                archive.edit_user_work(self.item, at, workspace, notes)?
            }
            "create" => archive.create_collection(&self.collection, workspace)?,
            "rename" => archive.edit_collection(self.id(), workspace, |collection| {
                collection.name = "New".into();
            })?,
            "delete" => archive.delete_collection(self.id(), workspace)?,
            other => return Err(format!("unknown operation {other}").into()),
        };
        indexed(saved)
    }

    /// The notes, the notes of each replaced record, and the collection's name. Fails unless the
    /// Archive reads without damage and the index follows it.
    fn state(
        &self,
        archive: &Archive,
        workspace: &Workspace,
    ) -> Result<(String, Vec<String>, Option<String>)> {
        let catalog = archive.catalog();
        if !catalog.problems.is_empty() {
            return Err(format!("unexpected damage: {:?}", catalog.problems).into());
        }
        if workspace.user_work()? != catalog.user_work
            || workspace.collections()? != catalog.collections
        {
            return Err("the index did not follow".into());
        }
        let notes = catalog
            .user_work
            .get(&self.item)
            .ok_or("no user work")?
            .notes
            .clone();
        let history = archive
            .root()
            .join(&catalog.items[&self.item].folder)
            .join("history/user");
        let mut names = match fs::read_dir(&history) {
            Ok(entries) => entries
                .map(|entry| Ok(entry?.path()))
                .collect::<std::io::Result<Vec<_>>>()?,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        names.sort();
        let mut kept = Vec::new();
        for path in names {
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let record: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
            kept.push(record["notes"].as_str().unwrap_or_default().to_owned());
        }
        let name = catalog.collections.get(&self.id()).map(|c| c.name.clone());
        Ok((notes, kept, name))
    }
}

/// Runs one user work operation, stopping at `step`, and waits for the parent to kill this
/// process.
fn user_until_killed(root: &Path, database: &Path, operation: &str, step: &str) -> Result {
    let work = Work::find(root)?;
    let mut archive = Archive::open(root)?;
    let mut workspace = Workspace::open(database)?;
    let step = USER_OPERATIONS
        .iter()
        .flat_map(|(_, steps)| steps.iter())
        .find(|s| format!("{s:?}") == step)
        .ok_or("unknown step")?;
    archive.interrupt_at(Some(*step));
    stop_and_wait(work.run(operation, &mut archive, &mut workspace))
}

fn user() -> Result {
    let mut kills = 0;
    for (operation, steps) in USER_OPERATIONS {
        for step in steps {
            let dir = tempfile::tempdir()?;
            let root = dir.path().join("archive");
            let database = dir.path().join("workspace.db");
            let work = Work::create(&root, &database, operation)?;

            kill_at("user-write", &root, &database, operation, *step)?;
            kills += 1;

            let context = |error| format!("{operation} killed at {step:?}: {error}");
            let mut archive = Archive::open(&root)?;
            let mut workspace = Workspace::open(&database)?;
            archive.reindex(&mut workspace)?;
            let (notes, kept, name) = work.state(&archive, &workspace).map_err(context)?;
            let complete = match operation {
                "edit" => {
                    ["old", "new"].contains(&notes.as_str()) && (kept.is_empty() || kept == ["old"])
                }
                "joined" => ["old", "new"].contains(&notes.as_str()) && kept.is_empty(),
                "create" => name.as_deref().is_none_or(|name| name == "Old"),
                "rename" => name
                    .as_deref()
                    .is_some_and(|name| ["Old", "New"].contains(&name)),
                _ => name.as_deref().is_none_or(|name| name == "Old"),
            };
            if !complete {
                return Err(context(format!("left {notes:?}, {kept:?}, {name:?}").into()).into());
            }

            if !(operation == "delete" && name.is_none()) {
                work.run(operation, &mut archive, &mut workspace)?;
            }
            drop(archive);
            let mut archive = Archive::open(&root)?;
            archive.reindex(&mut workspace)?;
            let finished = work.state(&archive, &workspace).map_err(context)?;
            let expected = match operation {
                "edit" => ("new", vec!["old"], Some("Old")),
                "joined" => ("new", vec![], Some("Old")),
                "create" => ("old", vec![], Some("Old")),
                "rename" => ("old", vec![], Some("New")),
                _ => ("old", vec![], None),
            };
            let expected = (
                expected.0.to_owned(),
                expected.1.into_iter().map(str::to_owned).collect(),
                expected.2.map(str::to_owned),
            );
            if finished != expected {
                return Err(context(format!("a retry left {finished:?}").into()).into());
            }
        }
    }
    println!(
        "{kills} kills at every step of a user.json edit and of a collection's creation, edit, \
         and deletion: one complete record stayed, a replaced record was kept once or joined, \
         and every retry finished"
    );
    Ok(())
}

const PLACE_STEPS: [Step; 5] = [
    Step::Media,
    Step::RevisionWritten,
    Step::RevisionPublished,
    Step::RecordWritten,
    Step::RecordPublished,
];

/// The clock of a 60-second upload, and a redownload that lacks its first 2 seconds.
const UPLOAD: Span = Span {
    at: 0.0,
    broadcast: 0.0,
    length: 60.0,
    estimated: false,
};
const LATE: Span = Span {
    at: 0.0,
    broadcast: 2.0,
    length: 58.0,
    estimated: false,
};

/// Saves a redownload of `item` that a comparison with `against` placed and found equivalent.
fn redownload(
    archive: &mut Archive,
    workspace: &mut Workspace,
    item: ItemId,
    against: VersionId,
) -> Result {
    let media = archive.stage_media(MediaKind::Video, Origin::Download)?;
    fs::write(media.path(), b"redownload")?;
    let download = Download {
        version: media.version().id,
        formats: "18".into(),
        size: 10,
        sha256: "0".repeat(64),
        at: Timestamp::now(),
    };
    let placement = Placement {
        against,
        length: UPLOAD.length,
        map: vec![LATE],
        equivalent: true,
    };
    let saved = archive.add_download(
        item,
        &media,
        &download,
        Some(&placement),
        &[],
        workspace,
        |_| {},
    )?;
    indexed(saved)
}

/// The only item and its representative.
fn upload(archive: &Archive) -> Result<(ItemId, VersionId)> {
    let entry = archive.catalog().items.values().next().ok_or("no item")?;
    let representative = entry.record.representative().ok_or("no representative")?;
    Ok((entry.record.id(), representative.id))
}

/// Places one redownload, stopping at `step`, and waits for the parent to kill this process.
fn place_until_killed(root: &Path, database: &Path, step: &str) -> Result {
    let mut archive = Archive::open(root)?;
    let mut workspace = Workspace::open(database)?;
    let (item, against) = upload(&archive)?;
    let step = (PLACE_STEPS.iter())
        .find(|s| format!("{s:?}") == step)
        .ok_or("unknown step")?;
    archive.interrupt_at(Some(*step));
    stop_and_wait(redownload(&mut archive, &mut workspace, item, against))
}

/// Whether the item holds the whole placement. Fails unless it holds that or its old record
/// alone, with at most the redownload's file unlisted.
fn placed(archive: &Archive, item: ItemId, upload: VersionId) -> Result<bool> {
    let catalog = archive.catalog();
    let entry = &catalog.items[&item];
    let record = &entry.record;
    let bytes = fs::read(archive.root().join(&entry.folder).join("item.json"))?;
    let format = String::from_utf8(bytes)?
        .lines()
        .nth(1)
        .map(str::trim)
        .map(str::to_owned);
    let maps: Vec<_> = (record.versions().iter())
        .map(|version| (version.id == upload, version.map.as_slice()))
        .collect();
    let representative = record.representative().map(|version| version.id);
    // A file moved before its record was published stays unlisted.
    let unlisted =
        (catalog.problems.iter()).all(|p| matches!(p.kind, ProblemKind::UnlistedMedia(_)));
    let whole = maps == [(true, &[UPLOAD][..]), (false, &[LATE][..])]
        && representative == record.versions().get(1).map(|version| version.id)
        && format.as_deref() == Some("\"format\": 2,");
    let old = maps == [(true, &[][..])]
        && representative == Some(upload)
        && format.as_deref() == Some("\"format\": 1,");
    if unlisted && (whole || old) {
        Ok(whole)
    } else {
        Err(format!(
            "left {maps:?}, {representative:?}, {format:?}, {:?}",
            catalog.problems
        )
        .into())
    }
}

fn place() -> Result {
    for step in PLACE_STEPS {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("archive");
        let database = dir.path().join("workspace.db");
        let mut archive = Archive::create(&root)?;
        let mut workspace = Workspace::open(&database)?;
        let channel = Channel::new("Creator", vec![]);
        indexed(archive.create_channel(&channel, &mut workspace)?)?;
        let item = Item::new("Uploaded", Some(SourceId::youtube("upload")));
        let media = archive.stage_media(MediaKind::Video, Origin::Download)?;
        fs::write(media.path(), b"upload")?;
        indexed(archive.create_item(channel.id(), &item, Some(&media), &[], &mut workspace)?)?;
        let upload = media.version().id;
        drop((media, archive, workspace));

        kill_at("place-write", &root, &database, "place", step)?;

        let context = |error| format!("placement killed at {step:?}: {error}");
        let mut archive = Archive::open(&root)?;
        let mut workspace = Workspace::open(&database)?;
        archive.reindex(&mut workspace)?;
        let whole = placed(&archive, item.id(), upload).map_err(context)?;
        if whole != (step == Step::RecordPublished) {
            return Err(context("the save showed before its record was published".into()).into());
        }
        if !whole {
            redownload(&mut archive, &mut workspace, item.id(), upload)?;
            if !placed(&archive, item.id(), upload).map_err(context)? {
                return Err(context("a retry did not finish".into()).into());
            }
        }
        if workspace.items()? != archive.catalog().items {
            return Err(context("the index did not follow".into()).into());
        }
    }
    println!(
        "{} kills at every step of a placed redownload: the item kept its old record or held \
         the new version, its map, the upload's map, and the new format together, and every \
         retry finished",
        PLACE_STEPS.len()
    );
    Ok(())
}

const FIRST_STEPS: [Step; 6] = [
    Step::Placed,
    Step::Media,
    Step::RevisionWritten,
    Step::RevisionPublished,
    Step::RecordWritten,
    Step::RecordPublished,
];

fn save_first(archive: &mut Archive, workspace: &mut Workspace) -> Result {
    let item = *archive.catalog().items.keys().next().ok_or("no item")?;
    let media = archive.stage_media(MediaKind::Video, Origin::Download)?;
    fs::write(media.path(), b"media")?;
    indexed(archive.update_item(item, Some(&media), &[], workspace, |_| {})?)
}

/// Saves the item's first media, stopping at `step`, and waits for the parent to kill this process.
fn first_until_killed(root: &Path, database: &Path, step: &str) -> Result {
    let mut archive = Archive::open(root)?;
    let mut workspace = Workspace::open(database)?;
    let step = (FIRST_STEPS.iter())
        .find(|s| format!("{s:?}") == step)
        .ok_or("unknown step")?;
    archive.interrupt_at(Some(*step));
    stop_and_wait(save_first(&mut archive, &mut workspace))
}

fn first() -> Result {
    const NAMED: &str = "channels/Creator/videos/undated Broadcast [upload]";
    for step in FIRST_STEPS {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("archive");
        let database = dir.path().join("workspace.db");
        let mut archive = Archive::create(&root)?;
        let mut workspace = Workspace::open(&database)?;
        let channel = Channel::new("Creator", vec![]);
        indexed(archive.create_channel(&channel, &mut workspace)?)?;
        let item = Item::new("Broadcast", Some(SourceId::youtube("upload")));
        indexed(archive.create_item(channel.id(), &item, None, &[], &mut workspace)?)?;
        drop((archive, workspace));

        kill_at("first-write", &root, &database, "a first save", step)?;

        let mut archive = Archive::open(&root)?;
        let mut workspace = Workspace::open(&database)?;
        archive.reindex(&mut workspace)?;
        let whole = step == Step::RecordPublished;
        let unlisted = usize::from(!whole && step != Step::Placed);
        for retried in [false, true] {
            if retried && !whole {
                save_first(&mut archive, &mut workspace)?;
                archive.rescan()?;
                archive.reindex(&mut workspace)?;
            }
            let catalog = archive.catalog();
            let entry = &catalog.items[&item.id()];
            let versions = usize::from(whole || retried);
            if entry.folder != NAMED
                || entry.record.versions().len() != versions
                || !entry.missing.is_empty()
                || catalog.problems.len() != unlisted
                || workspace.items()? != catalog.items
            {
                let problems = &catalog.problems;
                return Err(format!("killed at {step:?}: {entry:?}, {problems:?}").into());
            }
        }
    }
    println!(
        "{} kills at every step of a first save: the item was whole in its named folder, a media \
         file without a record was reported and kept, and every retry finished",
        FIRST_STEPS.len()
    );
    Ok(())
}

fn scan(counts: &[usize]) -> Result {
    if cfg!(debug_assertions) {
        eprintln!("debug build, so timings are not representative");
    }
    println!("items | scan median (min to max) | reindex | read | records | media");
    for &count in counts {
        let dir = tempfile::tempdir()?;
        let mut archive = Archive::create(dir.path().join("archive"))?;
        let mut workspace = Workspace::open(dir.path().join("workspace.db"))?;
        let channel = Channel::new("Creator", vec![]);
        indexed(archive.create_channel(&channel, &mut workspace)?)?;
        let payload = |number: usize| dir.path().join(format!("payload-{number}"));
        for number in 0..count {
            let source = payload(number / ITEMS_PER_PAYLOAD);
            if number % ITEMS_PER_PAYLOAD == 0 {
                File::create(&source)?.set_len(PAYLOAD_BYTES)?;
            }
            let media = archive.stage_media(MediaKind::Video, Origin::Download)?;
            fs::hard_link(&source, media.path())?;
            let item = Item::new(format!("Item {number}"), None);
            indexed(archive.create_item(
                channel.id(),
                &item,
                Some(&media),
                &[],
                &mut workspace,
            )?)?;
            if number % 10 == 0 {
                indexed(archive.edit_user_work(
                    item.id(),
                    Timestamp::now(),
                    &mut workspace,
                    |work| {
                        work.notes = format!("Notes on item {number}");
                        work.set_tag("scan", true);
                    },
                )?)?;
            }
            if number % 100 == 0 {
                let collection =
                    Collection::new(format!("Collection {number}"), vec![item.id()], started());
                indexed(archive.create_collection(&collection, &mut workspace)?)?;
            }
        }

        let idle = bytes_read()?;
        let sampling = bytes_read()? - idle;
        let mut times = Vec::new();
        let before = bytes_read()?;
        for _ in 0..SCANS {
            let start = Instant::now();
            archive.rescan()?;
            times.push(start.elapsed());
        }
        let read = (bytes_read()? - before - sampling) / SCANS as u64;
        times.sort_unstable();
        let start = Instant::now();
        archive.reindex(&mut workspace)?;
        let reindex = start.elapsed();

        let catalog = archive.catalog();
        if catalog.items.len() != count
            || catalog.user_work.len() != count.div_ceil(10)
            || catalog.collections.len() != count.div_ceil(100)
            || !catalog.problems.is_empty()
        {
            return Err("the scan did not find every item".into());
        }
        let records = record_bytes(&archive)?;
        println!(
            "{count} | {:.1?} ({:.1?} to {:.1?}) | {reindex:.1?} | {read} B | {records} B | {} B",
            times[SCANS / 2],
            times[0],
            times[SCANS - 1],
            count as u64 * PAYLOAD_BYTES,
        );
        if read != records {
            return Err("the scan read something other than the records".into());
        }
    }
    Ok(())
}

/// Sizes of the files one scan reads, `user.json` and collections included. It checks
/// `archive.json` before and after.
fn record_bytes(archive: &Archive) -> Result<u64> {
    let size = |path: &str| Ok::<_, Box<dyn Error>>(fs::metadata(archive.root().join(path))?.len());
    let mut total = 2 * size("archive.json")?;
    for channel in archive.catalog().channels.values() {
        total += size(&format!("{}/channel.json", channel.folder))?;
    }
    for item in archive.catalog().items.values() {
        total += size(&format!("{}/item.json", item.folder))?;
    }
    for id in archive.catalog().user_work.keys() {
        total += size(&format!("{}/user.json", archive.catalog().items[id].folder))?;
    }
    for id in archive.catalog().collections.keys() {
        total += size(&format!("collections/{id}.json"))?;
    }
    Ok(total)
}

/// Bytes that Windows counted as read by this process, from cache or disk.
fn bytes_read() -> Result<u64> {
    let query = format!(
        "(Get-CimInstance Win32_Process -Filter 'ProcessId={}').ReadTransferCount",
        id()
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &query])
        .output()?;
    Ok(String::from_utf8(output.stdout)?.trim().parse()?)
}
