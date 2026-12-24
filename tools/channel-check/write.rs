//! Times small saves that the app makes often. The records stay valid. The new videos, with what
//! the rules make of them, and one item's resume position outlast a run.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Instant;

use fermata_core::rules;
use fermata_core::youtube::catalog::ScanMode;

use crate::time::{by_size, open_seeded, report, source_of};
use crate::{Result, now, youtube};

/// How many videos YouTube lists on one page of a tab.
const PAGE: usize = 30;

pub fn run(root: &str, workspaces: &str, rounds: usize) -> Result {
    let rounds = rounds.max(1);
    let (mut archive, mut workspace) = open_seeded(root, workspaces)?;
    let largest = by_size(&archive)
        .first()
        .ok_or("the Archive has no channel")?
        .0;
    let source = source_of(&archive, largest)?;
    let database = Path::new(workspaces).join(format!("{}.sqlite", archive.id()));
    let mut commits = [0; 2];
    let mut times = [(); 5].map(|()| Vec::with_capacity(rounds));
    for _ in 0..rounds {
        // No earlier run listed these.
        let first = archive.catalog().items.len();
        let videos = (first..first + PAGE)
            .map(|number| {
                let title = format!("새로 올린 영상 {number}");
                youtube::video(&format!("fresh{number:06}"), &title, "12:34", "3 days ago")
            })
            .collect();
        let page = youtube::tab("/videos", videos);
        // The second pass finds the page as the first one saved it.
        for (known, expected) in [(0, PAGE), (1, 0)] {
            let scan = (largest, &source);
            let fetched = youtube::fetch(&archive, scan, ScanMode::Recent, page.clone(), now())?;
            let before = commits_of(&database)?;
            let started = Instant::now();
            let (saved, _) = fetched.commit(&mut archive, &mut workspace)?;
            times[known].push(started.elapsed());
            commits[known] = commits_of(&database)? - before;
            if (saved.created, saved.updated) != (expected, 0) {
                return Err(format!("the page saved other videos: {saved:?}").into());
            }
            // The monitor's next step decides the new videos, so a later page finds them settled.
            rules::apply(&archive, &mut workspace, now())?;
        }
    }
    let item = (archive.catalog().user_work.values())
        .find(|work| !work.is_empty() && !work.hidden)
        .map(|work| work.item())
        .or_else(|| archive.catalog().items.keys().next().copied())
        .ok_or("the Archive has no item")?;
    let position = workspace.position(item)?.unwrap_or(0.0);
    for round in 0..rounds {
        let started = Instant::now();
        workspace.set_position(item, 60.0 + round as f64)?;
        times[2].push(started.elapsed());
    }
    workspace.set_position(item, position)?;
    for _ in 0..rounds {
        for (time, on) in [(3, true), (4, false)] {
            let started = Instant::now();
            let _saved = archive.edit_user_work(item, now(), &mut workspace, |work| {
                work.set_tag("벤치 새 태그", on);
            })?;
            times[time].push(started.elapsed());
        }
    }
    let [new, known, position, on, off] = &mut times;
    let [made, repeated] = commits.map(|count| format!("{count} commits"));
    report("catalog page, 30 new videos", new, &made);
    report("catalog page, the same videos", known, &repeated);
    report("save a position", position, "");
    report("add a tag", on, "");
    report("remove a tag", off, "");
    Ok(())
}

/// How many commits changed the database file so far, which its header counts at byte 24 while it
/// uses a rollback journal.
fn commits_of(database: &Path) -> Result<u32> {
    let mut count = [0; 4];
    let mut file = File::open(database)?;
    file.seek(SeekFrom::Start(24))?;
    file.read_exact(&mut count)?;
    Ok(u32::from_be_bytes(count))
}
