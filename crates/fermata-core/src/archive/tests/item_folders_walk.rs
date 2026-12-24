//! Random changes by the app and outside it, after each of which a scan that takes rows finds what
//! one that reads every file finds.

use std::time::{Duration, SystemTime};

use super::item_folders::{edit_unseen, set_modified};
use super::same_catalog::empty_workspace;
use super::*;
use crate::archive::music::{Observation, Setlist, Snapshot, SourceKind};
use crate::lock;

const STEPS: usize = 300;

/// The same numbers in every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) % sides as u64) as usize
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> Option<&'a T> {
        (!from.is_empty()).then(|| &from[self.roll(from.len())])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Change {
    // By the app.
    Create,
    Retitle,
    SaveMedia,
    SaveUserWork,
    SaveSources,
    SaveSetlist,
    SaveTranscript,
    // Outside it.
    Grow,
    KeepSize,
    RemoveSidecar,
    AddFile,
    Rename,
    Swap,
    MoveToOtherChannel,
    Copy,
    Twin,
    Damage,
    Repair,
    Delete,
    RenameChannel,
}

const CHANGES: [Change; 20] = {
    use Change::*;
    [
        Create,
        Retitle,
        SaveMedia,
        SaveUserWork,
        SaveSources,
        SaveSetlist,
        SaveTranscript,
        Grow,
        KeepSize,
        RemoveSidecar,
        AddFile,
        Rename,
        Swap,
        MoveToOtherChannel,
        Copy,
        Twin,
        Damage,
        Repair,
        Delete,
        RenameChannel,
    ]
};

struct Walk {
    f: Fixture,
    dice: Dice,
    rows: Mutex<Workspace>,
    /// Damaged files with the bytes they had.
    damaged: Vec<(PathBuf, Vec<u8>)>,
    /// Counts up for names and times that nothing had before.
    count: u64,
}

impl Walk {
    fn next(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    /// A modification time that no file had, days before the scans.
    fn past(&mut self) -> SystemTime {
        SystemTime::UNIX_EPOCH
            + Duration::from_secs(1_700_000_000)
            + Duration::from_millis(self.next())
    }

    fn shelves(&self) -> Vec<PathBuf> {
        let channels = self.f.archive.root().join("channels");
        (folders_in(&channels).iter())
            .flat_map(|channel| folders_in(channel))
            .filter(|shelf| !shelf.ends_with("history"))
            .collect()
    }

    fn folders(&self) -> Vec<PathBuf> {
        (self.shelves().iter())
            .flat_map(|shelf| folders_in(shelf))
            .collect()
    }

    fn folder(&mut self) -> Option<PathBuf> {
        let folders = self.folders();
        self.dice.pick(&folders).cloned()
    }

    fn item(&mut self) -> Option<ItemId> {
        let items: Vec<_> = self.f.archive.catalog().items.keys().copied().collect();
        self.dice.pick(&items).copied()
    }

    /// Moves the times of the files that the last change wrote into the past, as if days went by.
    fn settle(&mut self) {
        let recent = SystemTime::now() - Duration::from_secs(24 * 3600);
        for folder in self.folders() {
            for entry in fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                let found = entry.metadata().unwrap();
                if found.is_file() && found.modified().unwrap() > recent {
                    let past = self.past();
                    set_modified(&entry.path(), past);
                }
            }
        }
    }

    /// Returns whether there was something to change.
    fn change(&mut self, change: Change) -> Option<()> {
        let at = Timestamp::UNIX_EPOCH;
        match change {
            Change::Create => {
                let n = self.next();
                let title = format!("Title {}", "x".repeat(self.dice.roll(3)));
                let source = SourceId::youtube(format!("video{n}"));
                // The ID names the folder, which decides what the dice pick.
                let mut item =
                    serde_json::to_value(Item::new(title, n.is_multiple_of(2).then_some(source)))
                        .unwrap();
                item["id"] = format!("00000000-0000-4000-8000-{n:012}").into();
                let item = parse(item.to_string().as_bytes()).unwrap();
                let f = &mut self.f;
                let _ = (f.archive).create_item(f.channel, &item, None, &[], &mut f.workspace);
            }
            Change::Retitle => {
                let (id, n) = (self.item()?, self.next());
                let workspace = &mut self.f.workspace;
                let _ = (self.f.archive).update_item(id, None, &[], workspace, |item| {
                    item.title = format!("Title {n}");
                });
            }
            Change::SaveMedia => {
                let (id, media) = (self.item()?, self.f.staged("media"));
                let n = self.next();
                let caption = Attachment {
                    file: format!("subtitles.{n}.srt"),
                    kind: AttachmentKind::Subtitles(None),
                    chat: None,
                };
                let caption = self.f.archive.stage_attachment(caption).unwrap();
                fs::write(caption.path(), "captions").unwrap();
                let workspace = &mut self.f.workspace;
                let _ =
                    (self.f.archive).update_item(id, Some(&media), &[caption], workspace, |_| {});
            }
            Change::SaveUserWork => {
                let (id, n) = (self.item()?, self.next());
                let workspace = &mut self.f.workspace;
                let _ = (self.f.archive).edit_user_work(id, at, workspace, |work| {
                    work.notes = format!("notes {n}");
                });
            }
            Change::SaveSources => {
                let (item, n) = (self.item()?, self.next());
                let seen = Observation::Seen {
                    snapshot: Snapshot {
                        kind: SourceKind::Comment,
                        id: format!("c{n}"),
                        text: "0:00 Moon".into(),
                        stamps: vec![],
                        author_handle: None,
                        author_channel_id: None,
                        observed: at,
                    },
                    pinned: false,
                    uploader: false,
                };
                let workspace = &mut self.f.workspace;
                let _ = (self.f.archive).save_setlist_sources(item, [seen], workspace);
            }
            Change::SaveSetlist => {
                let id = self.item()?;
                let kept = self.f.archive.catalog().music.setlists.get(&id).cloned();
                let draft = kept.unwrap_or_else(|| Setlist::new(id));
                let _ = (self.f.archive).save_setlist(draft, at, &mut self.f.workspace);
            }
            Change::SaveTranscript => {
                let id = self.item()?;
                let mut draft = (self.f.archive.read_transcript(id).ok()?.edits)
                    .unwrap_or_else(|| TranscriptEdits::new(id));
                draft.source = match draft.source {
                    Some(_) => None,
                    None => Some(TranscriptSource::Generated),
                };
                let workspace = &mut self.f.workspace;
                let _ = (self.f.archive).save_transcript_edits(&mut draft, at, workspace);
            }
            Change::Grow => {
                let path = self.folder()?.join(Item::FILE);
                let text = fs::read_to_string(&path).ok()?;
                fs::write(path, text.replacen("\"Title ", "\"Title longer ", 1)).unwrap();
            }
            Change::KeepSize => {
                let path = self.folder()?.join(Item::FILE);
                let text = fs::read_to_string(&path).ok()?;
                let (from, to) = flip(&text)?;
                fs::write(path, text.replacen(from, to, 1)).unwrap();
            }
            Change::RemoveSidecar => {
                let folder = self.folder()?;
                let files = files_in(&folder);
                let sidecars: Vec<_> = (files.iter())
                    .filter(|file| !file.ends_with(Item::FILE))
                    .collect();
                fs::remove_file(self.dice.pick(&sidecars)?).unwrap();
            }
            Change::AddFile => {
                let (folder, n) = (self.folder()?, self.next());
                fs::write(folder.join(format!("stray {n}.mkv")), "x").unwrap();
            }
            Change::Rename => {
                let (folder, n) = (self.folder()?, self.next());
                fs::rename(&folder, folder.with_file_name(format!("renamed {n}"))).unwrap();
            }
            Change::Swap => {
                let (one, other) = (self.folder()?, self.folder()?);
                let between = self.f.dir.path().join("between");
                fs::rename(&one, &between).unwrap();
                if other.exists() {
                    fs::rename(&other, &one).unwrap();
                }
                fs::rename(&between, &other).unwrap();
            }
            Change::MoveToOtherChannel => {
                let (folder, n) = (self.folder()?, self.next());
                let shelves = self.shelves();
                let shelf = self.dice.pick(&shelves)?;
                fs::rename(&folder, shelf.join(format!("moved {n}"))).unwrap();
            }
            Change::Copy | Change::Twin => {
                let (folder, n) = (self.folder()?, self.next());
                let copy = folder.with_file_name(format!("copy {n}"));
                copy_tree(&folder, &copy);
                if change == Change::Twin {
                    twin(&folder, &copy)?;
                    // The records alone tell the twins apart.
                    let path = copy.join(Item::FILE);
                    let text = fs::read_to_string(&path).ok()?;
                    let (from, to) = flip(&text)?;
                    edit_unseen(&path, from, to);
                }
            }
            Change::Damage => {
                let folder = self.folder()?;
                let files: Vec<_> = (files_in(&folder).into_iter())
                    .filter(|file| file.extension().is_some_and(|end| end == "json"))
                    .collect();
                let path = self.dice.pick(&files)?.clone();
                self.damaged.push((path.clone(), fs::read(&path).unwrap()));
                fs::write(path, "{").unwrap();
            }
            Change::Repair => {
                let (path, bytes) = self.damaged.pop()?;
                fs::write(path, bytes).ok()?;
            }
            Change::Delete => {
                // Copies would fill the Archive otherwise.
                for _ in 0..=self.folders().len() / 12 {
                    fs::remove_dir_all(self.folder()?).unwrap();
                }
            }
            Change::RenameChannel => {
                let channels = folders_in(&self.f.archive.root().join("channels"));
                let (channel, n) = (self.dice.pick(&channels)?.clone(), self.next());
                fs::rename(&channel, channel.with_file_name(format!("channel {n}"))).unwrap();
            }
        }
        Some(())
    }

    /// What a scan that takes rows finds, and how many it leaves.
    fn scan(&self) -> (Catalog, usize) {
        let (root, id) = (self.f.archive.root(), self.f.archive.id());
        let kept = Kept::new(id, Some(&self.rows));
        let (catalog, changes) = scan::scan_kept(root, &BTreeMap::new(), Some(kept)).unwrap();
        let mut rows = lock(&self.rows);
        rows.save_scan(id, &changes.unwrap()).unwrap();
        (catalog, rows.scanned_paths().len())
    }

    fn full(&self) -> Catalog {
        scan::scan(self.f.archive.root(), &BTreeMap::new()).unwrap()
    }

    /// Edits a record so that nothing shows it, which only a scan that reads every file finds.
    fn edit_unseen(&mut self) -> Option<()> {
        let before = self.scan().0;
        let mut kept = lock(&self.rows).scanned_paths();
        // The catalog has no title of a damaged or duplicated item.
        kept.retain(|folder| before.items.values().any(|item| item.folder == *folder));
        let folder = self.f.archive.root().join(self.dice.pick(&kept)?);
        let path = folder.join(Item::FILE);
        let text = fs::read_to_string(&path).unwrap();
        let (from, to) = flip(&text)?;
        edit_unseen(&path, from, to);
        assert_eq!(self.scan().0, before);
        assert_ne!(self.full(), before);
        let past = self.past();
        set_modified(&path, past);
        Some(())
    }
}

/// Another title of the same length.
fn flip(text: &str) -> Option<(&'static str, &'static str)> {
    let titles = [("\"Title ", "\"Tilte "), ("\"Tilte ", "\"Title ")];
    titles.into_iter().find(|(from, _)| text.contains(from))
}

fn entries(folder: &Path) -> Vec<fs::DirEntry> {
    let mut entries: Vec<_> = fs::read_dir(folder).unwrap().map(|e| e.unwrap()).collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    entries
}

fn folders_in(folder: &Path) -> Vec<PathBuf> {
    (entries(folder).iter())
        .filter(|entry| entry.file_type().unwrap().is_dir())
        .map(fs::DirEntry::path)
        .collect()
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    (entries(folder).iter())
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(fs::DirEntry::path)
        .collect()
}

/// Gives `copy` the times of `folder` and its files.
#[cfg(windows)]
fn twin(folder: &Path, copy: &Path) -> Option<()> {
    for file in files_in(folder) {
        let at = fs::metadata(&file).unwrap().modified().unwrap();
        set_modified(&copy.join(file.file_name().unwrap()), at);
    }
    let created = fs::metadata(folder).unwrap().created().unwrap();
    super::item_folders::set_created(copy, created);
    Some(())
}

/// Nothing sets when a folder was created.
#[cfg(not(windows))]
fn twin(_: &Path, _: &Path) -> Option<()> {
    None
}

#[test]
fn random_changes_never_make_a_scan_with_rows_differ_from_a_full_one() {
    let mut f = Fixture::new();
    let other = Channel::new("Other", vec![]);
    indexed(f.archive.create_channel(&other, &mut f.workspace));
    let rows = empty_workspace(":memory:", f.archive.id());
    let mut walk = Walk {
        f,
        dice: Dice(1),
        rows,
        damaged: Vec::new(),
        count: 0,
    };
    for _ in 0..8 {
        walk.change(Change::Create);
    }
    walk.settle();
    walk.f.archive.rescan().unwrap();
    let mut made: BTreeMap<Change, usize> = BTreeMap::new();
    let (mut unseen, mut kept) = (0, 0);
    for step in 0..STEPS {
        let change = *walk.dice.pick(&CHANGES).unwrap();
        if walk.change(change).is_some() {
            *made.entry(change).or_default() += 1;
        }
        // Some scans come before the change has settled.
        if walk.dice.roll(4) > 0 {
            walk.settle();
        }
        let (found, rows) = walk.scan();
        assert_eq!(found, walk.full(), "step {step}: {change:?}");
        // A scan that finds nothing changed takes every row.
        assert_eq!(walk.scan().0, found, "step {step}: {change:?}");
        kept += rows;
        if walk.dice.roll(10) == 0 && walk.edit_unseen().is_some() {
            unseen += 1;
            assert_eq!(walk.scan().0, walk.full(), "step {step}");
        }
        walk.f.archive.rescan().unwrap();
        while walk.folders().len() < 6 {
            walk.change(Change::Create);
            walk.f.archive.rescan().unwrap();
        }
    }
    let missing: Vec<_> = CHANGES.iter().filter(|c| !made.contains_key(c)).collect();
    let expected: &[&Change] = if cfg!(windows) { &[] } else { &[&Change::Twin] };
    assert_eq!(missing, expected);
    assert!(unseen > 10 && kept > STEPS * 3, "{unseen} {kept}");
}
