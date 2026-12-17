//! Reads the alpha log of one Archive with its Workspace and Archive, writing nothing, and prints
//! what P16 of `docs/second-release.md` asks: request counts, detection delays, rule outcomes,
//! saves, and the session.
//!
//! `mise run alpha:report -- --days <N> [--json] [--workspaces <folder>] [--archive <root>]`
//!
//! The Workspaces default to the packaged app's `%LOCALAPPDATA%\app.fermata.desktop\workspaces`,
//! and the Archive to the one it chose last. A development build names both with the flags. Logs
//! live in `logs/<archive-id>/` beside the Workspaces. `--json` prints JSON instead of text.

mod report;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use fermata_core::archive::{Archive, ArchiveId, ItemId};
use fermata_core::diagnostics::{Event, Line};
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use report::{Info, Inputs};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str =
    "usage: alpha-report --days <N> [--json] [--workspaces <folder>] [--archive <root>]";

struct Options {
    days: i64,
    json: bool,
    workspaces: PathBuf,
    archive: Option<PathBuf>,
}

fn main() -> Result {
    let options = options(env::args().skip(1))?;
    let (root, id) = archive(&options)?;
    let inputs = read(
        &options.workspaces,
        &root,
        id,
        options.days,
        Timestamp::now(),
    )?;
    let report = report::report(&inputs);
    if options.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", report::text(&report));
    }
    Ok(())
}

fn options(args: impl Iterator<Item = String>) -> Result<Options> {
    let mut days = None;
    let mut json = false;
    let mut workspaces: Option<PathBuf> = None;
    let mut archive = None;
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(USAGE);
        match arg.as_str() {
            "--" => {}
            "--days" => days = Some(value()?.parse()?),
            "--json" => json = true,
            "--workspaces" => workspaces = Some(value()?.into()),
            "--archive" => archive = Some(value()?.into()),
            _ => return Err(USAGE.into()),
        }
    }
    let workspaces = match workspaces {
        Some(folder) => folder,
        None => PathBuf::from(env::var_os("LOCALAPPDATA").ok_or(USAGE)?)
            .join("app.fermata.desktop")
            .join("workspaces"),
    };
    Ok(Options {
        days: days.filter(|days| *days > 0).ok_or(USAGE)?,
        json,
        workspaces,
        archive,
    })
}

/// The Archive's root and ID: the one named, else the one the release build chose last.
fn archive(options: &Options) -> Result<(PathBuf, ArchiveId)> {
    if let Some(root) = &options.archive {
        return Ok((root.clone(), Archive::id_at(root)?));
    }
    let chosen = options.workspaces.join("chosen-archive.json");
    let chosen: Value = serde_json::from_slice(
        &fs::read(&chosen).map_err(|error| format!("{}: {error}", chosen.display()))?,
    )?;
    let root = chosen["root"]
        .as_str()
        .ok_or("chosen-archive.json has no root")?;
    let id = chosen["archive"]
        .as_str()
        .ok_or("chosen-archive.json has no archive")?;
    Ok((root.into(), id.parse()?))
}

/// Reads the last `days` days before `now` of the log, and what the Workspace and the Archive
/// hold about the items it names.
fn read(
    workspaces: &Path,
    root: &Path,
    id: ArchiveId,
    days: i64,
    now: Timestamp,
) -> Result<Inputs> {
    let from = now - SignedDuration::from_hours(24 * days);
    let logs = workspaces
        .parent()
        .unwrap_or(workspaces)
        .join("logs")
        .join(id.to_string());
    let first_day = from.to_string()[..10].to_owned();
    let mut files: Vec<_> = fs::read_dir(&logs)
        .map_err(|error| format!("{}: {error}", logs.display()))?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let day = name.strip_prefix("events-")?.strip_suffix(".jsonl")?;
            (day >= first_day.as_str()).then(|| entry.path())
        })
        .collect();
    files.sort();
    let mut inputs = Inputs::default();
    for file in files {
        for text in fs::read_to_string(&file)?.lines() {
            match serde_json::from_str::<Line>(text) {
                Ok(line) if line.at >= from && line.at <= now => inputs.lines.push(line),
                Ok(_) => {}
                Err(_) => inputs.unreadable += 1,
            }
        }
    }
    inputs.lines.sort_by_key(|line| line.at);

    let workspace = workspaces.join(format!("{id}.sqlite"));
    let db = open_read_only(&workspace)?;
    let mut discoveries = db.prepare("SELECT item, class, first_seen FROM discoveries")?;
    let rows = discoveries.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (item, class, first_seen) = row?;
        inputs
            .discoveries
            .insert(item.parse()?, (class, first_seen.parse()?));
    }
    let named: HashMap<ItemId, ()> = inputs
        .lines
        .iter()
        .filter_map(|line| match &line.event {
            Event::Item(item) => Some((item.item, ())),
            Event::Job(job) => Some((job.item, ())),
            Event::Recording(recording) => Some((recording.item, ())),
            _ => None,
        })
        .collect();
    let mut folders = db.prepare("SELECT id, folder FROM items")?;
    let rows = folders.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (item, folder) = row?;
        let item: ItemId = item.parse()?;
        if named.contains_key(&item)
            && let Some(info) = info(&root.join(folder))
        {
            inputs.info.insert(item, info);
        }
    }
    Ok(inputs)
}

/// Opens the Workspace without writing to it, even while the app has it open.
fn open_read_only(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(path, flags)
        .map_err(|error| format!("{}: {error}", path.display()).into())
}

/// What the newest info.json of the item in `folder` says.
fn info(folder: &Path) -> Option<Info> {
    let item: Value = serde_json::from_slice(&fs::read(folder.join("item.json")).ok()?).ok()?;
    let file = item["attachments"]
        .as_array()?
        .iter()
        .rev()
        .filter(|attachment| attachment["kind"] == "info")
        .find_map(|attachment| attachment["file"].as_str())?;
    let info: Value = serde_json::from_slice(&fs::read(folder.join(file)).ok()?).ok()?;
    let live_status = info["live_status"].as_str().unwrap_or_default();
    Some(Info {
        started: info["release_timestamp"]
            .as_i64()
            .and_then(|at| Timestamp::from_second(at).ok()),
        duration_s: info["duration"].as_f64().map(|seconds| seconds as i64),
        was_live: info["was_live"].as_bool().unwrap_or(false)
            || matches!(live_status, "was_live" | "post_live" | "is_live"),
    })
}
