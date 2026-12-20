//! Saves public YouTube videos into a disposable Archive with only the bundled programs in
//! `FERMATA_TOOLS`, which `node tools/dev/run.mjs` sets.
//!
//! `run <empty folder> [video-id]` saves the video at 360p, then as audio only, then cancels a
//! third save at its first progress report. It prints each state change, the record, and what
//! ffprobe finds in each version. The default video is a 30-second clip on KiCad's channel.

use std::env::{self, args};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Instant;

use fermata_core::archive::{Archive, Channel, Item, SourceId};
use fermata_core::import::Cancel;
use fermata_core::index::Workspace;
use fermata_core::youtube::download::{Downloader, Job, Quality, Status, bundled_yt_dlp};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const CHANNEL: &str = "UCzG-t-fUV2fi9xwFsILxCRA";
const VIDEO: &str = "6uqEPaKcEeM";

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["run", root] => run(Path::new(root), VIDEO),
        ["run", root, video] => run(Path::new(root), video),
        _ => Err("usage: download-check run <empty folder> [video-id]".into()),
    }
}

fn run(root: &Path, video: &str) -> Result {
    fs::create_dir_all(root)?;
    if fs::read_dir(root)?.next().is_some() {
        return Err(format!("{} is not empty", root.display()).into());
    }
    let tools = PathBuf::from(
        env::var_os("FERMATA_TOOLS")
            .ok_or("run through `node tools/dev/run.mjs`, which sets FERMATA_TOOLS")?,
    );
    let mut archive = Archive::create(root.join("archive"))?;
    let mut workspace = Workspace::open(root.join("workspace.sqlite"))?;
    let channel = Channel::new("KiCad", vec![SourceId::youtube(CHANNEL)]);
    let _ = archive.create_channel(&channel, &mut workspace)?;
    let item = Item::new("Listed", Some(SourceId::youtube(video)));
    let _ = archive.create_item(channel.id(), &item, None, &[], &mut workspace)?;
    let archive = Mutex::new(archive);
    let workspace = Mutex::new(workspace);
    let downloader = Downloader::in_folder(
        &tools,
        &root.join("workspace.temp"),
        &root.join("workspace.chat"),
    );
    let yt_dlp = bundled_yt_dlp(&tools).ok_or("the bundled yt-dlp is missing")?;

    for (quality, cancel_early) in [
        (Quality::Height(360), false),
        (Quality::Audio, false),
        (Quality::Best, true),
    ] {
        println!(
            "\n## {quality:?}{}\n",
            if cancel_early { ", cancelled" } else { "" }
        );
        let start = Instant::now();
        let cancel = Cancel::default();
        let mut last = String::new();
        let status = downloader.run(
            &archive,
            &workspace,
            &fermata_core::youtube::account::SignedOut,
            item.id(),
            Job::Media {
                yt_dlp: yt_dlp.clone(),
                quality,
            },
            &cancel,
            |status| {
                let name = format!("{status:?}");
                let kind = name.split([' ', '(']).next().unwrap_or_default().to_owned();
                if kind != last || !matches!(status, Status::Downloading { .. }) {
                    println!("{:>6.1?} {name}", start.elapsed());
                    last = kind;
                }
                if cancel_early && matches!(status, Status::Downloading { .. }) {
                    cancel.cancel();
                }
            },
        );
        println!("{:>6.1?} ended", start.elapsed());
        match (status, cancel_early) {
            (Status::Done { .. }, false) | (Status::Cancelled, true) => {}
            (status, _) => return Err(format!("unexpected end: {status:?}").into()),
        }
    }

    let archive = archive.into_inner()?;
    let root = archive.root().to_owned();
    drop(archive);
    let archive = Archive::open(&root)?;
    let entry = &archive.catalog().items[&item.id()];
    let dir = root.join(&entry.folder);
    println!(
        "\n## Record\n\n{}",
        fs::read_to_string(dir.join("item.json"))?
    );
    let ffprobe = tools.join(format!("ffprobe{}", env::consts::EXE_SUFFIX));
    for version in entry.record.versions() {
        let output = Command::new(&ffprobe)
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,codec_name,width,height",
            ])
            .args(["-of", "compact"])
            .arg(dir.join(version.file_name()))
            .output()?;
        println!(
            "{}\n{}",
            version.file_name(),
            String::from_utf8_lossy(&output.stdout)
        );
    }
    let staging: Vec<_> = fs::read_dir(root.join("staging"))?.collect();
    println!("staging entries left: {}", staging.len());
    if entry.record.versions().len() != 2
        || !staging.is_empty()
        || !archive.catalog().problems.is_empty()
    {
        return Err("expected two versions, an empty staging folder, and no problems".into());
    }
    Ok(())
}
