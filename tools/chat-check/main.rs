//! Saves the full chat replay of a public broadcast into a disposable Archive, then fetches its
//! Top chat with the bundled yt-dlp, which R1 saved, and compares them. Run it through
//! `node tools/dev/run.mjs`, which sets `FERMATA_TOOLS`.
//!
//! `run <empty folder> <video-id>` prints each state change, the time taken, and the message
//! counts of both views, and fails when Top chat has a message that the full replay lacks.
//! Keep the folder out of commits: it holds other people's messages.

use std::collections::HashSet;
use std::env::consts::EXE_SUFFIX;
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
use fermata_core::youtube::account::SignedOut;
use fermata_core::youtube::chat;
use fermata_core::youtube::download::{ChatStep, Downloader, Job, Status};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["run", root, video] => run(Path::new(root), video),
        _ => Err("usage: chat-check run <empty folder> <video-id>".into()),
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
    let channel = Channel::new("Broadcaster", Vec::new());
    let _ = archive.create_channel(&channel, &mut workspace)?;
    let item = Item::new("Broadcast", Some(SourceId::youtube(video)));
    let _ = archive.create_item(channel.id(), &item, None, &[], &mut workspace)?;
    let archive = Mutex::new(archive);
    let workspace = Mutex::new(workspace);
    let downloader = Downloader::in_folder(
        &tools,
        &root.join("workspace.temp"),
        &root.join("workspace.chat"),
    );

    println!("## Full replay\n");
    let start = Instant::now();
    let mut pages = 0;
    let status = downloader.run(
        &archive,
        &workspace,
        &SignedOut,
        item.id(),
        Job::Chat,
        &Cancel::default(),
        |status| match status {
            Status::Chat(ChatStep::Page { summary, .. }) => {
                pages += 1;
                if pages % 20 == 1 {
                    println!(
                        "{:>6.1?} page {pages}, {} bytes, at {} s",
                        start.elapsed(),
                        summary.bytes,
                        summary.reached_ms / 1000
                    );
                }
            }
            status => println!("{:>6.1?} {status:?}", start.elapsed()),
        },
    );
    if !matches!(status, Status::Done { .. }) {
        return Err(format!("chat failed: {status:?}").into());
    }
    let elapsed = start.elapsed();
    let archive = archive.into_inner()?;
    let entry = &archive.catalog().items[&item.id()];
    let file = entry
        .record
        .attachments()
        .iter()
        .find(|attachment| attachment.chat.is_some())
        .ok_or("no fetched live_chat attachment")?;
    let full = read(&archive.root().join(&entry.folder).join(&file.file))?;
    println!(
        "{} pages in {elapsed:.1?}, {:.2} s a page",
        pages,
        elapsed.as_secs_f64() / f64::from(pages.max(1))
    );

    println!("\n## Top chat from yt-dlp\n");
    let top_dir = root.join("top");
    let output = Command::new(tools.join(format!("yt-dlp{EXE_SUFFIX}")))
        .args(["--ignore-config", "--no-plugin-dirs", "--no-update"])
        .args(["--no-cookies", "--no-cookies-from-browser"])
        .args(["--no-js-runtimes", "--js-runtimes"])
        .arg(format!(
            "deno:{}",
            tools.join(format!("deno{EXE_SUFFIX}")).display()
        ))
        .args([
            "--skip-download",
            "--write-subs",
            "--sub-langs",
            "live_chat",
        ])
        .arg("--paths")
        .arg(&top_dir)
        .args(["--output", "top.%(ext)s", "--"])
        .arg(format!("https://www.youtube.com/watch?v={video}"))
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let top = read(&top_dir.join("top.live_chat.json"))?;

    println!("\n## Comparison\n");
    println!("| | Actions | Messages |\n| --- | --- | --- |");
    println!("| Full replay | {} | {} |", full.actions, full.messages);
    println!("| Top chat | {} | {} |", top.actions, top.messages);
    println!("| Deletions in full | {} | |", full.deletions);
    let missing = top.ids.difference(&full.ids).count();
    let only_full = full.ids.difference(&top.ids).count();
    println!("\nOnly in the full replay: {only_full}. Only in Top chat: {missing}.");
    if missing > 0 {
        return Err("Top chat has messages that the full replay lacks".into());
    }
    Ok(())
}

#[derive(Default)]
struct Counts {
    actions: u64,
    messages: u64,
    deletions: u64,
    ids: HashSet<String>,
}

fn read(path: &Path) -> Result<Counts> {
    let mut counts = Counts::default();
    for line in fs::read_to_string(path)?.lines() {
        let action: Value = serde_json::from_str(line)?;
        counts.actions += 1;
        counts.messages += chat::messages(&action);
        for inner in action
            .pointer("/replayChatItemAction/actions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            counts.deletions += u64::from(inner.get("markChatItemAsDeletedAction").is_some());
            // YouTube makes a new replay notice for every request, with a new ID.
            let id = inner
                .pointer("/addChatItemAction/item")
                .and_then(Value::as_object)
                .and_then(|item| item.iter().next())
                .filter(|(renderer, _)| *renderer != "liveChatViewerEngagementMessageRenderer")
                .and_then(|(_, renderer)| renderer.get("id"))
                .and_then(Value::as_str);
            if let Some(id) = id {
                counts.ids.insert(id.to_owned());
            }
        }
    }
    Ok(counts)
}
