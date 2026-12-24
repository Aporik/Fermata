//! Reads the item folders of a scan.
//!
//! A scan with [`Kept`] rows lists every folder first and opens files only where the listing
//! changed since a row was made. Rows hold the bytes of the records, so each build parses them
//! with its own code and the same bytes give the same catalog.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs::{self, DirEntry};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use sha2::{Digest, Sha256};

use super::music::{Setlist, SetlistSources};
use super::record::{ArchiveId, FolderRecord, Item, ItemId};
use super::scan::{Problem, ProblemKind, file_names, parse_record, read_file, read_folders};
use super::summary::Summary;
use super::transcript;
use super::user::UserWork;
use crate::index::{ScanChanges, ScannedFolder, Workspace};
use crate::lock;

/// Names how rows are made. Change it with [`Listing`] or [`pack`].
const FORMAT: u32 = 1;

/// A file changed less than this before a scan can change again without another modification
/// time, so its folder gets no row.
const SETTLED: Duration = Duration::from_secs(3);

/// Rows that are in memory at once.
const BATCH: usize = 1024;

/// The rows that earlier scans left in the Workspace of `archive`, for one scan.
#[derive(Clone, Copy)]
pub(super) struct Kept<'a> {
    archive: ArchiveId,
    /// `None` when there is no Workspace yet. The scan then reads every folder and keeps rows for
    /// the one that comes.
    workspace: Option<&'a Mutex<Workspace>>,
    /// Before the scan lists its first folder.
    started: SystemTime,
}

impl<'a> Kept<'a> {
    pub fn new(archive: ArchiveId, workspace: Option<&'a Mutex<Workspace>>) -> Self {
        Self::at(archive, workspace, SystemTime::now())
    }

    pub fn at(
        archive: ArchiveId,
        workspace: Option<&'a Mutex<Workspace>>,
        started: SystemTime,
    ) -> Self {
        Self {
            archive,
            workspace,
            started,
        }
    }

    pub fn is_settled(&self, changed: SystemTime) -> bool {
        changed
            .checked_add(SETTLED)
            .is_some_and(|settled| settled <= self.started)
    }
}

/// An item folder as its parent lists it.
pub(super) struct Found {
    /// Relative to the Archive root, separated by `/`.
    pub path: String,
    /// When the folder was created, which tells it from another one that takes its path. `None`
    /// for a link, whose own time says nothing of its target, and where the system keeps none.
    created: Option<SystemTime>,
}

impl Found {
    pub fn new(path: String, entry: &DirEntry) -> Self {
        let created = (entry.metadata().ok())
            .filter(|found| !found.file_type().is_symlink())
            .and_then(|found| found.created().ok());
        Self { path, created }
    }

    /// Whether the folder lists now what `listing` showed. Its files were read after that
    /// listing, and a row must not hold the bytes of files that were there only in between.
    fn still_lists(&self, root: &Path, listing: &Listing) -> bool {
        listing.digest.is_some()
            && Listing::read(&root.join(&self.path), self.created).digest == listing.digest
    }
}

/// An item folder, or why its record is unusable.
pub(super) type ReadItem = Result<ItemFolder, ProblemKind>;

/// What a scan reads from an item folder whose record is usable.
pub(super) struct ItemFolder {
    pub record: Item,
    /// The folder's file names.
    pub files: io::Result<BTreeSet<String>>,
    pub sidecars: Sidecars,
}

#[derive(Default)]
pub(super) struct Sidecars {
    pub user: Option<UserWork>,
    pub sources: Option<SetlistSources>,
    pub setlist: Option<Setlist>,
    pub transcript: Option<String>,
    pub problems: Vec<Problem>,
}

/// What listing an item folder shows, without opening a file in it.
pub(super) struct Listing {
    names: io::Result<BTreeSet<String>>,
    /// Of the name, kind, size, and modification time of each entry, and of the folder's creation
    /// time. `None` when the folder's files can change without another digest, or another folder
    /// of the scan has the same one, so that no row stands for the folder.
    digest: Option<Vec<u8>>,
    /// The latest modification time of its files.
    changed: Option<SystemTime>,
}

impl Listing {
    fn names(folder: &Path) -> Self {
        Self {
            names: file_names(folder),
            digest: None,
            changed: None,
        }
    }

    fn read(folder: &Path, created: Option<SystemTime>) -> Self {
        let mut entries = BTreeMap::new();
        let mut names = BTreeSet::new();
        let listed = fs::read_dir(folder).and_then(|found| {
            for entry in found {
                let entry = entry?;
                names.insert(entry.file_name().to_string_lossy().into_owned());
                entries.insert(entry.file_name(), Entry::of(&entry));
            }
            Ok(())
        });
        let digest =
            (created.filter(|_| listed.is_ok())).and_then(|created| digest(created, &entries));
        let files = entries.into_values().flatten();
        Self {
            names: listed.map(|()| names),
            digest,
            changed: files.filter_map(|entry| entry.file).map(|(_, at)| at).max(),
        }
    }
}

struct Entry {
    /// The size and modification time of a file, or `None` for a folder.
    file: Option<(u64, SystemTime)>,
}

impl Entry {
    /// `None` when that cannot be read, and for a link, whose target changes on its own.
    fn of(entry: &DirEntry) -> Option<Self> {
        let found = entry.metadata().ok()?;
        if found.file_type().is_symlink() {
            return None;
        }
        let file = if found.is_file() {
            Some((found.len(), found.modified().ok()?))
        } else {
            None
        };
        Some(Self { file })
    }
}

fn digest(created: SystemTime, entries: &BTreeMap<OsString, Option<Entry>>) -> Option<Vec<u8>> {
    let mut hash = Sha256::new();
    hash.update(time_bytes(created));
    for (name, entry) in entries {
        let name = name.as_encoded_bytes();
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name);
        match entry.as_ref()?.file {
            Some((size, changed)) => {
                hash.update([1]);
                hash.update(size.to_be_bytes());
                hash.update(time_bytes(changed));
            }
            None => hash.update([0]),
        }
    }
    Some(hash.finalize().to_vec())
}

fn time_bytes(at: SystemTime) -> [u8; 17] {
    let (after, since) = match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => (1, since),
        Err(error) => (0, error.duration()),
    };
    let mut bytes = [after; 17];
    bytes[1..].copy_from_slice(&since.as_nanos().to_be_bytes());
    bytes
}

/// What the files of a folder hold.
type ReadRecords = Result<(Item, Sidecars), ProblemKind>;

/// Reads each folder's record and file names, in the order of `folders`, and with `kept` says
/// what becomes of its rows. `known` holds stamps of transcripts that were readable before, which
/// are not parsed again while they are the same.
pub(super) fn read_items(
    root: &Path,
    folders: &[Found],
    readers: usize,
    known: &BTreeMap<ItemId, String>,
    kept: Option<Kept>,
) -> (Vec<ReadItem>, Option<ScanChanges>) {
    let listings = list(root, folders, readers, kept.is_some());
    read_listed(root, folders, listings, readers, known, kept)
}

pub(super) fn list(root: &Path, folders: &[Found], readers: usize, kept: bool) -> Vec<Listing> {
    let mut listings = read_folders(folders, readers, |folder| {
        let path = root.join(&folder.path);
        if kept {
            Listing::read(&path, folder.created)
        } else {
            Listing::names(&path)
        }
    });
    let mut alike: HashMap<Vec<u8>, usize> = HashMap::new();
    for digest in listings.iter().filter_map(|listing| listing.digest.clone()) {
        *alike.entry(digest).or_default() += 1;
    }
    for listing in &mut listings {
        listing.digest.take_if(|digest| alike[digest] > 1);
    }
    listings
}

pub(super) fn read_listed(
    root: &Path,
    folders: &[Found],
    listings: Vec<Listing>,
    readers: usize,
    known: &BTreeMap<ItemId, String>,
    kept: Option<Kept>,
) -> (Vec<ReadItem>, Option<ScanChanges>) {
    let mut read: Vec<Option<ReadRecords>> = folders.iter().map(|_| None).collect();
    let mut changes = kept.map(|kept| read_rows(kept, folders, &listings, readers, &mut read));
    let changed: Vec<_> = (0..folders.len())
        .filter(|&at| read[at].is_none())
        .collect();
    let fresh = read_folders(&changed, readers, |&at| {
        let (found, listing) = (&folders[at], &listings[at]);
        let folder = &found.path;
        let mut files = Files::Disk(root.join(folder), Vec::new());
        let (read, whole) = read_folder(root, folder, listing, &mut files, known);
        let settled = |kept: &Kept| (listing.changed).is_none_or(|at| kept.is_settled(at));
        let row = (kept.filter(settled))
            .filter(|_| whole && found.still_lists(root, listing))
            .and_then(|_| new_row(folder, listing, &files, &read));
        (read, row)
    });
    for (at, (found, row)) in changed.into_iter().zip(fresh) {
        read[at] = Some(found);
        if let Some(changes) = &mut changes {
            changes.read.extend(row);
        }
    }
    let read = (read.into_iter().zip(listings))
        .map(|(read, listing)| {
            let (record, sidecars) = read.expect("every folder was read")?;
            Ok(ItemFolder {
                record,
                files: listing.names,
                sidecars,
            })
        })
        .collect();
    (read, changes)
}

/// Fills `read` for the folders whose rows still hold, and says which rows do not.
fn read_rows(
    kept: Kept,
    folders: &[Found],
    listings: &[Listing],
    readers: usize,
    read: &mut [Option<ReadRecords>],
) -> ScanChanges {
    let mut changes = ScanChanges {
        scheme: format!("{FORMAT}.{}", transcript::DERIVATION),
        unsure: true,
        gone: Vec::new(),
        read: Vec::new(),
    };
    let Some(workspace) = kept.workspace else {
        return changes;
    };
    let paths: HashMap<_, _> = (folders.iter().enumerate())
        .map(|(at, folder)| (folder.path.as_str(), at))
        .collect();
    let mut batch: Vec<(usize, ScannedFolder)> = Vec::with_capacity(BATCH);
    let mut parse = |batch: &mut Vec<(usize, ScannedFolder)>| {
        let found = read_folders(batch, readers, |(at, row)| read_row(&listings[*at], row));
        for ((at, _), found) in batch.drain(..).zip(found) {
            read[at] = found.map(Ok);
        }
    };
    let rows = lock(workspace).scanned_folders(kept.archive, &changes.scheme, |row| {
        let holds = |at: &&usize| listings[**at].digest.as_ref() == Some(&row.listing);
        let Some(&at) = paths.get(row.folder.as_str()).filter(holds) else {
            // Also of a folder that looks like another one now, which could later take its path.
            changes.gone.push(row.folder);
            return;
        };
        batch.push((at, row));
        if batch.len() == BATCH {
            parse(&mut batch);
        }
    });
    parse(&mut batch);
    changes.unsure = !matches!(rows, Ok(true));
    changes
}

/// `None` when this build finds anything wrong with the row, so that every finding comes from the
/// folder itself.
fn read_row(listing: &Listing, row: &ScannedFolder) -> Option<(Item, Sidecars)> {
    let packed = unpack(&row.files)?;
    let names = listing.names.as_ref().ok()?;
    let mut files = Files::Row(split(&packed)?);
    let (record, mut sidecars) = read_records(&row.folder, names, &mut files).ok()?;
    sidecars.transcript.clone_from(&row.transcript);
    (sidecars.problems.is_empty()).then_some((record, sidecars))
}

/// The files of a folder on disk, and whether everything that its listing showed was there to
/// read, without a problem.
fn read_folder(
    root: &Path,
    folder: &str,
    listing: &Listing,
    files: &mut Files,
    known: &BTreeMap<ItemId, String>,
) -> (ReadRecords, bool) {
    let none = BTreeSet::new();
    let names = listing.names.as_ref().unwrap_or(&none);
    let (record, mut sidecars) = match read_records(folder, names, files) {
        Ok(read) => read,
        Err(kind) => return (Err(kind), false),
    };
    let mut whole = listing.names.is_ok();
    if whole {
        let known = known.get(&record.id());
        match transcript::read_stamp(&root.join(folder), &record, names, known) {
            Ok((stamp, all)) => {
                sidecars.transcript = stamp;
                whole = all;
            }
            Err(problems) => {
                let named = |(file, kind)| Problem::new(kind, &format!("{folder}/{file}"));
                sidecars.problems.extend(problems.into_iter().map(named));
            }
        }
    }
    whole &= sidecars.problems.is_empty();
    (Ok((record, sidecars)), whole)
}

/// The records of a folder with `names`, except its transcripts.
fn read_records(folder: &str, names: &BTreeSet<String>, files: &mut Files) -> ReadRecords {
    let record: Item = parse_record(files.read(Item::FILE)?)?;
    let mut sidecars = Sidecars::default();
    let item = record.id();
    sidecars.user = sidecars.read(folder, item, names, files);
    sidecars.sources = sidecars.read(folder, item, names, files);
    sidecars.setlist = sidecars.read(folder, item, names, files);
    // A summary loads on demand. Reading it here only reports an unreadable one.
    sidecars.read::<Summary>(folder, item, names, files);
    Ok((record, sidecars))
}

impl Sidecars {
    fn read<R: FolderRecord<Id = ItemId>>(
        &mut self,
        folder: &str,
        item: ItemId,
        names: &BTreeSet<String>,
        files: &mut Files,
    ) -> Option<R> {
        if !names.contains(R::FILE) {
            return None;
        }
        let kind = match files.read(R::FILE).and_then(parse_record::<R>) {
            Ok(record) if record.id() == item => return Some(record),
            Ok(record) => ProblemKind::InvalidRecord(format!("it belongs to item {}", record.id())),
            Err(kind) => kind,
        };
        self.problems
            .push(Problem::new(kind, &format!("{folder}/{}", R::FILE)));
        None
    }
}

/// The record files of an item folder.
enum Files<'a> {
    /// In this folder, with the name and bytes of those read so far.
    Disk(PathBuf, Vec<(&'static str, Vec<u8>)>),
    /// As a row holds them.
    Row(Vec<(&'a [u8], &'a [u8])>),
}

impl Files<'_> {
    fn read(&mut self, name: &'static str) -> Result<&[u8], ProblemKind> {
        match self {
            Self::Disk(folder, read) => {
                let bytes = read_file(&folder.join(name))?;
                Ok(&read.push_mut((name, bytes)).1)
            }
            Self::Row(files) => (files.iter())
                .find(|(file, _)| *file == name.as_bytes())
                .map(|(_, bytes)| *bytes)
                .ok_or(ProblemKind::MissingRecord),
        }
    }
}

fn new_row(
    folder: &str,
    listing: &Listing,
    files: &Files,
    read: &ReadRecords,
) -> Option<ScannedFolder> {
    let (Files::Disk(_, files), Ok((_, sidecars))) = (files, read) else {
        return None;
    };
    Some(ScannedFolder {
        folder: folder.to_owned(),
        listing: listing.digest.clone()?,
        files: pack(files).ok()?,
        transcript: sidecars.transcript.clone(),
    })
}

/// Each file's name and bytes, both after their lengths.
fn pack(files: &[(&str, Vec<u8>)]) -> io::Result<Vec<u8>> {
    let mut packed = ZlibEncoder::new(Vec::new(), Compression::fast());
    for part in (files.iter()).flat_map(|(name, bytes)| [name.as_bytes(), bytes]) {
        packed.write_all(&(part.len() as u64).to_be_bytes())?;
        packed.write_all(part)?;
    }
    packed.finish()
}

fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    ZlibDecoder::new(packed).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn split(mut bytes: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let mut part = || {
        let (length, rest) = bytes.split_first_chunk()?;
        let (part, rest) = rest.split_at_checked(u64::from_be_bytes(*length).try_into().ok()?)?;
        bytes = rest;
        Some((part, rest.is_empty()))
    };
    let mut files = Vec::new();
    loop {
        let (name, _) = part()?;
        let (file, last) = part()?;
        files.push((name, file));
        if last {
            return Some(files);
        }
    }
}
