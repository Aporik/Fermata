//! Compares every scan that a test makes through [`Archive`] with one that reads every file and
//! with scans that take what they can from rows, and does so once more when the Archive closes.

use std::time::{Duration, SystemTime};

use super::*;
use crate::lock;

/// The rows of each Archive, in a Workspace in memory.
static KEPT: Mutex<BTreeMap<(PathBuf, ArchiveId), Mutex<Workspace>>> = Mutex::new(BTreeMap::new());

/// Tests change files more often than a scan trusts. Two writes with one modification time are
/// closer together than this.
const TICK: Duration = Duration::from_millis(30);

pub(in crate::archive) fn check(
    root: &Path,
    id: ArchiveId,
    known: &BTreeMap<ItemId, String>,
    catalog: &Catalog,
    took_rows: bool,
) {
    if took_rows {
        assert_eq!(*catalog, scan::scan(root, known).unwrap());
    }
    let mut all = lock(&KEPT);
    let workspace =
        (all.entry((root.to_owned(), id))).or_insert_with(|| empty_workspace(":memory:", id));
    // The second scan takes what the first one left.
    for _ in 0..2 {
        let started = SystemTime::now() + Duration::from_secs(3) - TICK;
        let kept = Kept::at(id, Some(workspace), started);
        let (found, changes) = scan::scan_kept(root, known, Some(kept)).unwrap();
        assert_eq!(found, *catalog);
        lock(workspace).save_scan(id, &changes.unwrap()).unwrap();
    }
}

impl Drop for Archive {
    fn drop(&mut self) {
        // The test may have damaged or removed the Archive.
        if self.lock.is_some() && !std::thread::panicking() && self.verify_root().is_ok() {
            let known = BTreeMap::new();
            if let Ok(catalog) = scan::scan(&self.root, &known) {
                check(&self.root, self.id, &known, &catalog, false);
            }
        }
    }
}

pub(super) fn empty_workspace(path: impl AsRef<Path>, id: ArchiveId) -> Mutex<Workspace> {
    let mut workspace = Workspace::open(path).unwrap();
    workspace.rebuild(id, &Catalog::default()).unwrap();
    Mutex::new(workspace)
}
