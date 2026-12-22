//! Scans a public YouTube channel into a disposable Archive over the network.
//!
//! - `live [channel-id] [folder]` kills a scan after its second page, scans again, and repeats the
//!   scan. It fails if an item changes identity or the repeat writes a file. Without a folder it
//!   uses a temporary one. With one, it keeps the Archive and writes `items.tsv` there.
//! - `scan <channel-id> <folder>` scans once and prints each page. `live` kills this process.

use std::collections::BTreeMap;
use std::env::{args, current_exe};
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fermata_core::archive::order::{Dates, sort_newest_first};
use fermata_core::archive::{Archive, Channel, ChannelId, ItemId, Published, SourceId};
use fermata_core::index::Workspace;
use fermata_core::youtube::catalog::{Http, Page, Request, Scan, Transport, TransportError};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
type Counts = BTreeMap<&'static str, usize>;

/// KiCad's official channel, which has a few pages of videos and streams.
const CHANNEL: &str = "UCzG-t-fUV2fi9xwFsILxCRA";
const PAGES_BEFORE_KILL: usize = 2;

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["scan", channel, folder] => {
            let mut opened = Opened::new(channel, Path::new(folder))?;
            let (counts, _) = opened.scan(|page| println!("page {page:?}"))?;
            println!("requests {counts:?}");
            Ok(())
        }
        ["live"] => live(CHANNEL, None),
        ["live", channel] => live(channel, None),
        ["live", channel, folder] => live(channel, Some(PathBuf::from(folder))),
        _ => Err(
            "usage: catalog-check live [channel-id] [folder] | scan <channel-id> <folder>".into(),
        ),
    }
}

struct Counted<T> {
    inner: T,
    counts: Counts,
}

impl<T: Transport> Transport for Counted<T> {
    fn send(&mut self, request: &Request) -> std::result::Result<String, TransportError> {
        *self.counts.entry(request.category()).or_default() += 1;
        self.inner.send(request)
    }
}

struct Opened {
    archive: Archive,
    workspace: Workspace,
    owner: ChannelId,
    source: SourceId,
}

impl Opened {
    /// Opens or creates `<folder>/archive` with one channel for the source.
    fn new(channel: &str, folder: &Path) -> Result<Self> {
        let root = folder.join("archive");
        let mut archive = if root.exists() {
            Archive::open(&root)?
        } else {
            Archive::create(&root)?
        };
        let mut workspace = Workspace::open(folder.join("workspace.db"))?;
        archive.reindex(&mut workspace)?;
        let source = SourceId::youtube(channel);
        let owner = match archive.catalog().channel_by_source(&source) {
            Some(owner) => owner,
            None => {
                let record = Channel::new(channel, vec![source.clone()]);
                let _ = archive.create_channel(&record, &mut workspace)?;
                record.id()
            }
        };
        Ok(Self {
            archive,
            workspace,
            owner,
            source,
        })
    }

    fn scan(&mut self, mut each: impl FnMut(&Page)) -> Result<(Counts, Page)> {
        let mut transport = Counted {
            inner: Http::default(),
            counts: Counts::new(),
        };
        let mut scan = Scan::new(self.owner, &self.source);
        let mut total = Page::default();
        while let Some(page) = scan.step(&mut transport, &mut self.archive, &mut self.workspace)? {
            each(&page);
            total.observed += page.observed;
            total.created += page.created;
            total.updated += page.updated;
            total.skipped += page.skipped;
            if page.skipped_error.is_some() {
                total.skipped_error.clone_from(&page.skipped_error);
            }
        }
        Ok((transport.counts, total))
    }

    fn identities(&self) -> BTreeMap<String, ItemId> {
        let items = self.archive.catalog().items.values();
        items
            .filter_map(|item| Some((item.record.source()?.id.clone(), item.record.id())))
            .collect()
    }
}

fn live(channel: &str, folder: Option<PathBuf>) -> Result {
    let temporary = tempfile::tempdir()?;
    let folder = folder.unwrap_or_else(|| temporary.path().to_owned());
    fs::create_dir_all(&folder)?;

    let mut child = Command::new(current_exe()?)
        .args(["scan", channel])
        .arg(&folder)
        .stdout(Stdio::piped())
        .spawn()?;
    let mut pages = 0;
    for line in BufReader::new(child.stdout.take().ok_or("no output")?).lines() {
        if line?.starts_with("page ") {
            pages += 1;
            if pages == PAGES_BEFORE_KILL {
                break;
            }
        }
    }
    if pages < PAGES_BEFORE_KILL {
        let status = child.wait()?;
        return Err(format!("scan exited after {pages} pages ({status})").into());
    }
    child.kill()?;
    child.wait()?;

    let mut opened = Opened::new(channel, &folder)?;
    let partial = opened.identities();
    let problems = opened.archive.catalog().problems.len();
    println!(
        "killed after {pages} pages: {} items, {problems} incomplete saves reported",
        partial.len()
    );

    let (first, total) = opened.scan(|_| {})?;
    let identities = opened.identities();
    if partial
        .iter()
        .any(|(video, id)| identities.get(video) != Some(id))
    {
        return Err("an item saved before the kill changed identity".into());
    }
    println!(
        "rescan: {} items, {} created, {} updated, {} skipped, feed {}, requests {first:?}",
        identities.len(),
        total.created,
        total.updated,
        total.skipped,
        feed(&total),
    );

    let before = files(opened.archive.root())?;
    let rescan_feed = total.skipped_error.is_none();
    let (repeat, total) = opened.scan(|_| {})?;
    let after = files(opened.archive.root())?;
    let written = after
        .iter()
        .filter(|(path, mtime)| before.get(*path) != Some(*mtime))
        .count();
    println!(
        "repeat: {written} files written, {} updated, feed {}, requests {repeat:?}",
        total.updated,
        feed(&total),
    );
    // A feed that answers only one of the two scans can refine dates, which is a real change.
    if written > 0 && rescan_feed == total.skipped_error.is_none() {
        return Err("the repeat scan wrote files without an upstream change".into());
    }
    if opened.identities() != identities {
        return Err("the repeat scan changed identities".into());
    }
    let history = after
        .keys()
        .filter(|path| path.parent().is_some_and(|dir| dir.ends_with("history")))
        .count();
    println!("history: {history} revisions in {} files", after.len());

    let timeline = items(&opened)?;
    println!("Newest first ({} items):", identities.len());
    for row in timeline.lines().take(6) {
        println!("{row}");
    }
    drop(opened);
    let restored = Opened::new(channel, &folder)?;
    if items(&restored)? != timeline {
        return Err("offline chronology changed after reopening".into());
    }
    if temporary.path() != folder {
        fs::write(folder.join("items.tsv"), timeline)?;
        println!("kept {}", folder.display());
    }
    Ok(())
}

fn feed(page: &Page) -> &str {
    page.skipped_error.as_deref().unwrap_or("ok")
}

/// One line per item, newest first.
fn items(opened: &Opened) -> Result<String> {
    let catalog = opened.archive.catalog();
    let mut rows: Vec<_> = catalog.items.values().collect();
    sort_newest_first(
        &catalog.channels[&opened.owner].record,
        &mut rows,
        |entry| &entry.record,
        // The Archive's own chronology, which the check compares with the records' dates.
        &Dates::default(),
    );
    let exact: Vec<_> = rows
        .iter()
        .filter_map(|item| match item.record.published {
            Some(Published::Exact { at }) => Some(at),
            _ => None,
        })
        .collect();
    if exact.windows(2).any(|pair| pair[0] < pair[1]) {
        return Err("exact publication times are out of order".into());
    }
    println!("verified {} exact timestamps", exact.len());
    let mut tsv = String::from("video\ttitle\tpublished\tduration\thistory\n");
    for item in rows {
        let record = &item.record;
        let history = opened.archive.root().join(&item.folder).join("history");
        let revisions = fs::read_dir(history).map_or(0, Iterator::count);
        let published = record
            .published
            .as_ref()
            .and_then(|published| serde_json::to_string(published).ok())
            .unwrap_or_default();
        let _ = writeln!(
            tsv,
            "{}\t{}\t{published}\t{}\t{revisions}",
            record.source().map_or("", |source| source.id.as_str()),
            record.title.replace(['\t', '\r', '\n'], " "),
            record.duration.map(|d| d.to_string()).unwrap_or_default(),
        );
    }
    Ok(tsv)
}

fn files(root: &Path) -> Result<BTreeMap<PathBuf, std::time::SystemTime>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if !path.ends_with("fermata.lock") {
                files.insert(path.clone(), fs::metadata(&path)?.modified()?);
            }
        }
    }
    Ok(files)
}
