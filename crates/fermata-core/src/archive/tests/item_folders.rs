//! Which item folders a scan takes from their rows, and which rows it leaves.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use super::same_catalog::empty_workspace;
use super::*;
use crate::archive::item_folders::{Found, list, read_listed};
use crate::lock;

const HOUR: Duration = Duration::from_secs(3600);

/// An Archive whose files were last changed an hour ago, and a Workspace with the rows of its item
/// folders.
struct Scans {
    /// Before `f`, because Windows cannot delete its file in the folder of `f` while it is open.
    rows: Mutex<Workspace>,
    f: Fixture,
}

impl Scans {
    fn new(items: usize) -> (Self, Vec<ItemId>) {
        let mut f = Fixture::new();
        let ids: Vec<_> = (0..items)
            .map(|n| f.add_item(&format!("Title {n}"), None))
            .collect();
        let scans = Self::on(f);
        for id in &ids {
            age(&scans.f.item_dir(*id), HOUR);
        }
        (scans, ids)
    }

    fn on(f: Fixture) -> Self {
        let rows = empty_workspace(f.dir.path().join("rows.db"), f.archive.id());
        Self { f, rows }
    }

    fn scan_at(&self, started: SystemTime) -> Catalog {
        let (root, id) = (self.f.archive.root(), self.f.archive.id());
        let kept = Kept::at(id, Some(&self.rows), started);
        let (catalog, changes) = scan::scan_kept(root, &BTreeMap::new(), Some(kept)).unwrap();
        lock(&self.rows).save_scan(id, &changes.unwrap()).unwrap();
        catalog
    }

    /// Asserts that the scan finds what one without rows finds.
    fn scan(&self) -> Catalog {
        let found = self.scan_at(SystemTime::now());
        assert_eq!(found, self.full());
        found
    }

    fn full(&self) -> Catalog {
        scan::scan(self.f.archive.root(), &BTreeMap::new()).unwrap()
    }

    fn has_row(&self, id: ItemId) -> bool {
        let folder = &self.f.archive.catalog().items[&id].folder;
        lock(&self.rows).scanned_paths().contains(folder)
    }

    fn record(&self, id: ItemId) -> PathBuf {
        self.f.item_dir(id).join(Item::FILE)
    }

    fn add_caption(&mut self, id: ItemId) -> PathBuf {
        let kind = AttachmentKind::Subtitles(Some("ja".into()));
        let caption = Attachment {
            file: "subtitles.ja.srt".into(),
            kind,
            chat: None,
        };
        let staged = self.f.archive.stage_attachment(caption).unwrap();
        fs::write(staged.path(), "captions").unwrap();
        let workspace = &mut self.f.workspace;
        indexed((self.f.archive).update_item(id, None, &[staged], workspace, |_| {}));
        self.f.item_dir(id).join("subtitles.ja.srt")
    }
}

pub(super) fn set_modified(path: &Path, at: SystemTime) {
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(at).unwrap();
}

/// Sets the modification time of each file in `folder` to `past` ago.
fn age(folder: &Path, past: Duration) {
    let at = SystemTime::now() - past;
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            set_modified(&entry.path(), at);
        }
    }
}

/// Replaces `from` with `to` in a file, and leaves its size and modification time.
pub(super) fn edit_unseen(path: &Path, from: &str, to: &str) {
    let before = fs::metadata(path).unwrap();
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains(from));
    fs::write(path, text.replacen(from, to, 1)).unwrap();
    set_modified(path, before.modified().unwrap());
    assert_eq!(fs::metadata(path).unwrap().len(), before.len());
}

/// Tells whether a scan reads the item's folder, since it finds this edit only then.
fn hide_title(path: &Path) {
    edit_unseen(path, "\"Title ", "\"Other ");
}

/// Sets the creation time of a folder, as a copy that keeps folder times does.
#[cfg(windows)]
pub(super) fn set_created(folder: &Path, at: SystemTime) {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let folder = File::options()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(folder)
        .unwrap();
    let times = fs::FileTimes::new().set_created(at);
    folder.set_times(times).unwrap();
}

/// `cmd` takes a forward slash for an option.
#[cfg(windows)]
fn link(from: &Path, to: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([from, to].map(|path| path.components().collect::<PathBuf>()))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(to, from).unwrap();
}

#[test]
fn a_folder_is_read_again_only_when_its_listing_changes() {
    let (scans, ids) = Scans::new(2);
    scans.scan();
    assert_eq!(lock(&scans.rows).scanned_paths().len(), 2);
    let path = scans.record(ids[0]);
    hide_title(&path);
    let title = |catalog: &Catalog| catalog.items[&ids[0]].record.title.clone();
    // The one change that a scan does not see.
    assert_eq!(title(&scans.scan_at(SystemTime::now())), "Title 0");
    assert_eq!(title(&scans.full()), "Other 0");

    set_modified(&path, SystemTime::now() - HOUR / 2);
    assert_eq!(title(&scans.scan()), "Other 0");
    assert!(scans.has_row(ids[0]));
    assert_eq!(scans.scan().problems, []);
}

/// Nothing else can open the records while the test holds them.
#[cfg(windows)]
#[test]
fn a_scan_opens_no_file_of_an_unchanged_folder() {
    use std::os::windows::fs::OpenOptionsExt;
    let (mut scans, ids) = Scans::new(3);
    let caption = scans.add_caption(ids[0]);
    let transcript = scans.f.item_dir(ids[0]).join(TranscriptEdits::FILE);
    let mut edits = TranscriptEdits::new(ids[0]);
    edits.source = Some(TranscriptSource::Generated);
    let (at, workspace) = (Timestamp::UNIX_EPOCH, &mut scans.f.workspace);
    indexed((scans.f.archive).save_transcript_edits(&mut edits, at, workspace));
    indexed(
        (scans.f.archive).edit_user_work(ids[1], at, workspace, |work| {
            work.notes = "notes".into();
        }),
    );
    let user = scans.f.item_dir(ids[1]).join(UserWork::FILE);
    for id in &ids {
        age(&scans.f.item_dir(*id), HOUR);
    }
    let expected = scans.scan();
    assert!(expected.transcripts.contains_key(&ids[0]));
    assert!(expected.user_work.contains_key(&ids[1]));

    let mut held: Vec<_> = ids.iter().map(|id| scans.record(*id)).collect();
    held.extend([caption, transcript, user]);
    let held: Vec<_> = (held.iter())
        .map(|path| File::options().read(true).share_mode(0).open(path).unwrap())
        .collect();
    assert_eq!(scans.scan_at(SystemTime::now()), expected);
    drop(held);
}

#[cfg(windows)]
#[test]
fn folders_with_one_listing_never_stand_for_each_other() {
    let (scans, ids) = Scans::new(2);
    let [first, second] = [0, 1].map(|n| scans.f.item_dir(ids[n]));
    let at = SystemTime::now() - HOUR;
    for folder in [&first, &second] {
        set_modified(&folder.join(Item::FILE), at);
    }
    set_created(&first, at);
    set_created(&second, at - HOUR);
    scans.scan();
    assert!(scans.has_row(ids[0]) && scans.has_row(ids[1]));

    // Now the listings are the same, and only the records tell the folders apart.
    set_created(&second, at);
    scans.scan();
    assert_eq!(lock(&scans.rows).scanned_paths(), [""; 0]);
    fs::remove_dir_all(&first).unwrap();
    fs::rename(&second, &first).unwrap();
    let found = scans.scan();
    assert!(found.items.keys().eq([&ids[1]]));
}

/// Only when it was created tells the folder that takes the path from the one that had it.
#[test]
fn a_folder_that_replaces_another_is_read() {
    let (scans, ids) = Scans::new(1);
    scans.scan();
    let folder = scans.f.item_dir(ids[0]);
    let other = scans.f.dir.path().join("other");
    copy_tree(&folder, &other);
    let modified = fs::metadata(folder.join(Item::FILE)).unwrap().modified();
    set_modified(&other.join(Item::FILE), modified.unwrap());
    hide_title(&other.join(Item::FILE));
    fs::remove_dir_all(&folder).unwrap();
    fs::rename(&other, &folder).unwrap();
    assert_eq!(scans.scan().items[&ids[0]].record.title, "Other 0");
}

#[test]
fn a_linked_folder_is_always_read() {
    let (scans, ids) = Scans::new(2);
    scans.scan();
    let folder = scans.f.item_dir(ids[0]);
    let target = scans.f.dir.path().join("elsewhere");
    fs::rename(&folder, &target).unwrap();
    link(&folder, &target);
    // One inside a folder hides what its target holds too.
    let inside = scans.f.item_dir(ids[1]).join("linked");
    link(&inside, scans.f.dir.path());
    for _ in 0..2 {
        scans.scan();
        assert_eq!(lock(&scans.rows).scanned_paths(), [""; 0]);
    }
    hide_title(&target.join(Item::FILE));
    assert_eq!(scans.scan().items[&ids[0]].record.title, "Other 0");
    // Windows removes a link to a folder as a folder.
    for link in [folder, inside] {
        fs::remove_dir(&link)
            .or_else(|_| fs::remove_file(&link))
            .unwrap();
    }
}

#[test]
fn a_file_that_just_changed_leaves_no_row() {
    let (scans, ids) = Scans::new(1);
    let path = scans.record(ids[0]);
    let started = SystemTime::now();
    let three = Duration::from_secs(3);
    for (changed, kept) in [
        (started - three + Duration::from_millis(1), false),
        (started + HOUR, false),
        (started - three, true),
        // The row of the older listing goes, although the new one has none.
        (started - Duration::from_secs(1), false),
    ] {
        set_modified(&path, changed);
        assert_eq!(scans.scan_at(started), scans.full());
        assert_eq!(scans.has_row(ids[0]), kept);
    }
}

#[test]
fn a_folder_with_a_problem_leaves_no_row() {
    use crate::archive::music::{Setlist, SetlistSources};
    use crate::archive::summary::Summary;
    let records = [
        Item::FILE,
        UserWork::FILE,
        SetlistSources::FILE,
        Setlist::FILE,
        Summary::FILE,
        GeneratedTranscript::FILE,
        TranscriptEdits::FILE,
    ];
    let (scans, ids) = Scans::new(records.len());
    scans.scan();
    for (id, file) in ids.iter().zip(records) {
        let folder = scans.f.item_dir(*id);
        fs::write(folder.join(file), "{").unwrap();
        age(&folder, HOUR);
    }
    for _ in 0..2 {
        assert_eq!(scans.scan().problems.len(), records.len());
        assert_eq!(lock(&scans.rows).scanned_paths(), [""; 0]);
    }
}

/// As when a drive drops for a moment after the listing, which leaves no problem behind.
#[test]
fn a_listed_file_that_is_gone_at_the_read_leaves_no_row() {
    let (mut scans, ids) = Scans::new(1);
    let caption = scans.add_caption(ids[0]);
    let edits = scans.f.item_dir(ids[0]).join(TranscriptEdits::FILE);
    let mut draft = TranscriptEdits::new(ids[0]);
    draft.source = Some(TranscriptSource::Generated);
    let (at, workspace) = (Timestamp::UNIX_EPOCH, &mut scans.f.workspace);
    indexed((scans.f.archive).save_transcript_edits(&mut draft, at, workspace));
    age(&scans.f.item_dir(ids[0]), HOUR);

    let root = scans.f.archive.root();
    let path = scans.f.archive.catalog().items[&ids[0]].folder.clone();
    let shelf = root.join(&path).parent().unwrap().to_owned();
    let entry = fs::read_dir(shelf).unwrap().next().unwrap().unwrap();
    let folders = [Found::new(path, &entry)];
    let read = |gone: Option<&Path>| {
        let listings = list(root, &folders, 1, true);
        let away = root.join("away");
        if let Some(gone) = gone {
            fs::rename(gone, &away).unwrap();
        }
        let kept = Kept::new(scans.f.archive.id(), Some(&scans.rows));
        let known = BTreeMap::new();
        let (mut items, changes) = read_listed(root, &folders, listings, 1, &known, Some(kept));
        if let Some(gone) = gone {
            fs::rename(&away, gone).unwrap();
        }
        let sidecars = items.pop().unwrap().unwrap().sidecars;
        assert_eq!(sidecars.problems, []);
        (sidecars.transcript, changes.unwrap().read.len())
    };
    let whole = read(None);
    assert_eq!(whole.1, 1);
    for gone in [&caption, &edits] {
        let (stamp, rows) = read(Some(gone));
        assert_ne!(stamp, whole.0);
        assert_eq!(rows, 0, "{gone:?}");
    }
}

/// As when a tool swaps a record for another after the listing and swaps it back after the read.
#[test]
fn a_record_that_was_another_one_at_the_read_leaves_no_row() {
    let (scans, ids) = Scans::new(1);
    let (root, id) = (scans.f.archive.root(), scans.f.archive.id());
    let path = scans.f.archive.catalog().items[&ids[0]].folder.clone();
    let shelf = root.join(&path).parent().unwrap().to_owned();
    let entry = fs::read_dir(shelf).unwrap().next().unwrap().unwrap();
    let folders = [Found::new(path, &entry)];
    let record = scans.record(ids[0]);
    let listed = fs::read_to_string(&record).unwrap();
    let changed = fs::metadata(&record).unwrap().modified().unwrap();

    let listings = list(root, &folders, 1, true);
    fs::write(&record, listed.replacen("\"Title ", "\"Another title ", 1)).unwrap();
    let kept = Kept::new(id, Some(&scans.rows));
    let (_, changes) = read_listed(root, &folders, listings, 1, &BTreeMap::new(), Some(kept));
    fs::write(&record, listed).unwrap();
    set_modified(&record, changed);

    let changes = changes.unwrap();
    assert_eq!(changes.read.len(), 0);
    // The folder lists as it did before the swap, so a row from that read would stand for it.
    lock(&scans.rows).save_scan(id, &changes).unwrap();
    scans.scan();
}

#[test]
fn the_row_of_a_folder_that_went_or_changed_goes() {
    let (scans, ids) = Scans::new(4);
    let folders = ids.iter().map(|id| scans.f.item_dir(*id));
    let [gone, moved, renamed, changed] = <[_; 4]>::try_from(folders.collect::<Vec<_>>()).unwrap();
    fs::write(renamed.join("one.txt"), "").unwrap();
    age(&renamed, HOUR);
    scans.scan();
    assert_eq!(lock(&scans.rows).scanned_paths().len(), 4);
    fs::remove_dir_all(gone).unwrap();
    fs::rename(&moved, moved.with_file_name("moved")).unwrap();
    fs::write(changed.join("note.txt"), "new").unwrap();
    fs::rename(renamed.join("one.txt"), renamed.join("two.txt")).unwrap();
    hide_title(&renamed.join(Item::FILE));
    scans.scan();
    fs::remove_dir_all(renamed).unwrap();
    scans.scan();
    let kept = lock(&scans.rows).scanned_paths();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].ends_with("/moved"));
}

impl Scans {
    /// Opens the Archive as the app does, with `rows` as its Workspace.
    fn open(self) -> (TempDir, Archive, Workspace) {
        let Self { f, rows } = self;
        let database = f.dir.path().join("rows.db");
        let root = f.archive.root().to_owned();
        drop((f.archive, rows));
        let open = |_| Some(Workspace::open(&database).unwrap());
        let archive = Archive::open_indexed(&root, open).unwrap();
        (f.dir, archive, Workspace::open(&database).unwrap())
    }
}

#[test]
fn a_reindex_and_a_scan_without_the_workspace_leave_the_rows() {
    let (scans, ids) = Scans::new(2);
    scans.scan();
    let kept = lock(&scans.rows).scanned_paths();
    fs::remove_dir_all(scans.f.item_dir(ids[0])).unwrap();
    let (_dir, mut archive, mut workspace) = scans.open();
    // What the opening found of the rows went with its catalog.
    archive.rescan().unwrap();
    for _ in 0..2 {
        archive.reindex(&mut workspace).unwrap();
        archive.save_scan(&mut workspace).unwrap();
    }
    assert_eq!(workspace.scanned_paths(), kept);
}

/// The first opening of an Archive on another computer.
#[test]
fn an_opening_before_the_workspace_exists_leaves_rows_for_the_next() {
    let (scans, ids) = Scans::new(2);
    let root = scans.f.archive.root().to_owned();
    drop(scans.f.archive);
    let mut archive = Archive::open_indexed(&root, |_| None).unwrap();
    let database = scans.f.dir.path().join("new.db");
    let mut workspace = Workspace::open(&database).unwrap();
    archive.reindex(&mut workspace).unwrap();
    assert_eq!(workspace.scanned_paths(), [""; 0]);
    archive.save_scan(&mut workspace).unwrap();
    assert_eq!(workspace.scanned_paths().len(), 2);
    drop((archive, workspace));
    let open = |_| Some(Workspace::open(&database).unwrap());
    let archive = Archive::open_indexed(&root, open).unwrap();
    assert!(archive.catalog().items.keys().eq(&BTreeSet::from_iter(ids)));
}

#[test]
fn an_archive_that_returns_takes_the_rows_of_its_workspace() {
    let (scans, _) = Scans::new(2);
    scans.scan();
    let (_dir, mut archive, mut workspace) = scans.open();
    archive.reindex(&mut workspace).unwrap();
    let marker = archive.root().join(Marker::FILE);
    let away = marker.with_file_name("away.json");
    let shared = Mutex::new(workspace);
    let look = |archive: &mut Archive| archive.check_connection(&shared).unwrap();
    fs::rename(&marker, &away).unwrap();
    assert_eq!(look(&mut archive), Connection::Gone);
    fs::rename(&away, &marker).unwrap();
    assert_eq!(look(&mut archive), Connection::Returned);
    // It read no folder and leaves both rows.
    assert!(archive.scanned.as_ref().unwrap().is_empty());
    let mut workspace = shared.into_inner().unwrap();
    archive.reindex(&mut workspace).unwrap();
    archive.save_scan(&mut workspace).unwrap();
    assert_eq!(workspace.scanned_paths().len(), 2);
}

#[test]
fn a_workspace_that_cannot_keep_the_scan_still_indexes_the_archive() {
    let (scans, ids) = Scans::new(40);
    let (_dir, mut archive, mut workspace) = scans.open();
    archive.reindex(&mut workspace).unwrap();
    workspace.stop_growing();
    assert!(archive.save_scan(&mut workspace).is_err());
    assert_eq!(workspace.scanned_paths(), [""; 0]);
    assert_eq!(workspace.items().unwrap().len(), ids.len());
    // Nothing tries again before the next scan.
    archive.save_scan(&mut workspace).unwrap();
}

#[test]
fn rows_of_another_scheme_are_dropped() {
    let (scans, ids) = Scans::new(2);
    scans.scan();
    hide_title(&scans.record(ids[0]));
    let gone = scans.f.item_dir(ids[1]);
    fs::remove_dir_all(gone).unwrap();
    lock(&scans.rows).pretend_scanned_scheme("0");
    assert_eq!(scans.scan().items[&ids[0]].record.title, "Other 0");
    assert_eq!(lock(&scans.rows).scanned_paths().len(), 1);
}

/// The second scan of an opening replaces what the first one left, with the folder it moved.
#[test]
fn an_opening_that_scans_twice_leaves_the_rows_of_the_second_scan() {
    let mut f = Fixture::new();
    let id = f.add_item("Cake", Some("video"));
    let (_, pin) = f.archive.pin_folder(id).unwrap();
    let media = f.staged("media");
    indexed((f.archive).update_item(id, Some(&media), &[], &mut f.workspace, |_| {}));
    drop(pin);
    age(&f.item_dir(id), HOUR);
    // The move replaces a folder that the first scan reports as one without a record.
    let place = f.channel_dir().join("videos/undated Cake [video]");
    fs::create_dir_all(&place).unwrap();
    let (_dir, mut archive, mut workspace) = Scans::on(f).open();
    assert_eq!(archive.item_folder(id).unwrap(), place);
    assert_eq!(archive.catalog().problems, []);
    archive.reindex(&mut workspace).unwrap();
    archive.save_scan(&mut workspace).unwrap();
    let folder = archive.catalog().items[&id].folder.clone();
    assert_eq!(workspace.scanned_paths(), [folder]);
}
