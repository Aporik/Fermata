//! Archive probes that need real processes or real timing. Uses disposable folders only.
//!
//! - `kill [rounds]` kills a writer mid-save and checks that the Archive recovers and that
//!   opening it keeps every staging leftover.
//! - `scan [item counts...]` times scans and compares bytes read with record and media sizes.

use std::env::{args, current_exe};
use std::error::Error;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio, id};
use std::time::{Duration, Instant};

use fermata_core::MediaKind;
use fermata_core::archive::{self, Archive, Channel, Item, ProblemKind, Saved};
use fermata_core::index::Workspace;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const PAYLOAD_BYTES: u64 = 64 * 1024 * 1024;
/// NTFS allows 1023 links to one file.
const ITEMS_PER_PAYLOAD: usize = 1000;
const SCANS: usize = 7;

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["write", root, database] => write_until_killed(Path::new(root), Path::new(database)),
        ["kill"] => kill(20),
        ["kill", rounds] => kill(rounds.parse()?),
        ["scan"] => scan(&[100, 1_000, 10_000]),
        ["scan", ref counts @ ..] => {
            let counts: std::result::Result<Vec<_>, _> = counts.iter().map(|n| n.parse()).collect();
            scan(&counts?)
        }
        _ => Err("usage: archive-check kill [rounds] | scan [item counts...]".into()),
    }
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
        let media = archive.stage_media(MediaKind::Audio)?;
        fs::write(media.path(), b"payload")?;
        let title = format!("update {number}");
        indexed(
            archive.update_item(updated, Some(&media), &[], &mut workspace, |item| {
                item.title = title;
            })?,
        )?;
        let item = Item::new("created", None);
        indexed(archive.create_item(channel, &item, None, &[], &mut workspace)?)?;
    }
    Ok(())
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
    let mut leftovers = Vec::new();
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
        let catalog = archive.catalog();
        let saved = &catalog.items[&item.id()];
        if catalog.items.len() < items || saved.record.versions().len() < versions {
            return Err("a completed save disappeared".into());
        }
        items = catalog.items.len();
        versions = saved.record.versions().len();
        interrupted = catalog.problems.len();
        let found: Vec<_> = archive.leftovers()?.into_iter().map(|l| l.name).collect();
        if !leftovers.iter().all(|name| found.contains(name)) {
            return Err("opening the Archive removed a staging leftover".into());
        }
        leftovers = found;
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
    }
    println!(
        "{rounds} kills: {items} items and {versions} media versions intact, \
         {interrupted} incomplete saves reported, {} staging leftovers kept, \
         second instance rejected every time",
        leftovers.len()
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
            let media = archive.stage_media(MediaKind::Video)?;
            fs::hard_link(&source, media.path())?;
            let item = Item::new(format!("Item {number}"), None);
            indexed(archive.create_item(
                channel.id(),
                &item,
                Some(&media),
                &[],
                &mut workspace,
            )?)?;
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
        if catalog.items.len() != count || !catalog.problems.is_empty() {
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

/// Sizes of the files one scan reads. It checks `archive.json` before and after.
fn record_bytes(archive: &Archive) -> Result<u64> {
    let size = |path: &str| Ok::<_, Box<dyn Error>>(fs::metadata(archive.root().join(path))?.len());
    let mut total = 2 * size("archive.json")?;
    for channel in archive.catalog().channels.values() {
        total += size(&format!("{}/channel.json", channel.folder))?;
    }
    for item in archive.catalog().items.values() {
        total += size(&format!("{}/item.json", item.folder))?;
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
