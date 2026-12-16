//! Imports in real processes on disposable folders. Runs the bundled `ffmpeg` and `ffprobe` in
//! `FERMATA_TOOLS`, which `node tools/dev/run.mjs` sets.
//!
//! - `run <empty folder>` writes yt-dlp-style downloads from two channels, plain files, and
//!   duplicates, then plans, imports, and plans again. Reports plan time, bytes, elapsed time,
//!   and the source hashes before and after. A second import of the same sources into another
//!   Archive traces every ffmpeg run, so the tracing costs nothing in the timed one.
//! - `hash <empty folder> [MiB]` times SHA-256, a stream copy, and a whole import of one large
//!   file.

use std::collections::BTreeMap;
use std::env::{self, args, current_exe};
use std::error::Error;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fermata_core::archive::{Archive, Channel, Item, SourceId};
use fermata_core::import::{
    Batch, Cancel, EntryId, ImportError, ImportPlan, Importer, MediaTool, Request, Status, Target,
    Verdict,
};
use fermata_core::index::Workspace;
use sha2::{Digest, Sha256};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const CHANNEL_A: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";
const CHANNEL_B: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";
/// The download of this video joins an item that the Archive knows only by its metadata.
const CATALOGED: &str = "aaaaaaaaa03";
const ROUNDS: usize = 3;

fn main() -> Result {
    let exe = current_exe()?;
    if let Some(tool @ ("ffmpeg" | "ffprobe")) = exe.file_stem().and_then(|stem| stem.to_str()) {
        return wrap(tool);
    }
    let args: Vec<String> = args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["run", root] => run(Path::new(root)),
        ["import", root] => import(Path::new(root), None),
        ["import", root, "--tools", tools] => import(Path::new(root), Some(Path::new(tools))),
        ["hash", root] => hash(Path::new(root), 1024),
        ["hash", root, mib] => hash(Path::new(root), mib.parse()?),
        _ => Err("usage: import-check run <empty folder> | hash <empty folder> [MiB]".into()),
    }
}

fn empty(root: &Path) -> Result {
    fs::create_dir_all(root)?;
    if fs::read_dir(root)?.next().is_some() {
        return Err(format!("{} is not empty", root.display()).into());
    }
    Ok(())
}

/// The folder of the bundled programs.
fn bundled() -> Result<PathBuf> {
    Ok(env::var_os("FERMATA_TOOLS")
        .ok_or("run through `node tools/dev/run.mjs`, which sets FERMATA_TOOLS")?
        .into())
}

/// The traced import's wrappers find the real programs here, because their environment is
/// cleared.
const REAL: &str = "real-tools.txt";

/// Runs as `ffmpeg` or `ffprobe` in the traced import. Starts the bundled program of that name
/// with a report file of its own in the working folder, and writes the arguments beside it.
fn wrap(tool: &str) -> Result {
    let exe = current_exe()?;
    let folder = fs::read_to_string(exe.with_file_name(REAL))?;
    let real = Path::new(&folder).join(format!("{tool}{}", env::consts::EXE_SUFFIX));
    let name = format!("{tool}-{}", std::process::id());
    let arguments: Vec<String> = env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    fs::write(format!("{name}.args"), arguments.join("\n"))?;
    // FFREPORT splits on `:`, so a relative name avoids escaping a drive letter.
    let status = Command::new(real)
        .args(env::args_os().skip(1))
        .env("FFREPORT", format!("file={name}.log:level=32"))
        .status()?;
    std::process::exit(status.code().unwrap_or(1));
}

fn child(command: &mut Command) -> Result {
    if !command.status()?.success() {
        return Err("the import process failed".into());
    }
    Ok(())
}

/// Writes the sources, imports them twice in child processes, and checks that the sources did
/// not change.
fn run(root: &Path) -> Result {
    empty(root)?;
    let root = std::path::absolute(root)?;
    let sources = root.join("sources");
    let start = Instant::now();
    write_sources(&sources)?;
    println!("sources written in {:.1?}", start.elapsed());
    let before = hashes(&sources)?;

    let exe = current_exe()?;
    child(Command::new(&exe).arg("import").arg(&root))?;
    let trace = root.join("trace");
    let tools = root.join("tools");
    fs::create_dir(&trace)?;
    fs::create_dir(&tools)?;
    for tool in ["ffmpeg", "ffprobe"] {
        fs::copy(
            &exe,
            tools.join(format!("{tool}{}", env::consts::EXE_SUFFIX)),
        )?;
    }
    fs::write(tools.join(REAL), bundled()?.as_os_str().as_encoded_bytes())?;
    child(
        Command::new(&exe)
            .arg("import")
            .arg(&root)
            .arg("--tools")
            .arg(&tools)
            .current_dir(&trace)
            .stdout(Stdio::null()),
    )?;

    let after = hashes(&sources)?;
    let bytes: u64 = before.values().map(|(size, _)| size).sum();
    println!("\n## Sources\n");
    println!(
        "{} files, {bytes} B. Hashes before and after: {}.",
        before.len(),
        if before == after {
            "identical"
        } else {
            "DIFFERENT"
        }
    );
    for (path, (size, hash)) in &before {
        println!("{hash} {size:>9} {path}");
    }
    report_trace(&trace)?;
    if before != after {
        return Err("a source file changed".into());
    }
    Ok(())
}

/// Imports the sources into a new Archive. With `tools`, into another one with the ffmpeg and
/// ffprobe in that folder.
fn import(root: &Path, tools: Option<&Path>) -> Result {
    let sources = root.join("sources");
    let name = if tools.is_some() { "traced" } else { "archive" };
    let mut archive = Archive::create(root.join(name))?;
    let mut workspace = Workspace::open(root.join(format!("{name}.sqlite")))?;
    let channel = Channel::new("Channel A", vec![SourceId::youtube(CHANNEL_A)]);
    let _ = archive.create_channel(&channel, &mut workspace)?;
    let cataloged = Item::new("A clip 3", Some(SourceId::youtube(CATALOGED)));
    let _ = archive.create_item(channel.id(), &cataloged, None, &[], &mut workspace)?;
    let archive = Mutex::new(archive);
    let workspace = Mutex::new(workspace);
    let tool = match tools {
        Some(folder) => MediaTool::in_folder(folder)?,
        None => MediaTool::in_folder(&bundled()?)?,
    };
    let importer = Importer::new(tool);

    let start = Instant::now();
    let mut first = None;
    let mut found = 0;
    let plan = importer.plan(&archive, std::slice::from_ref(&sources), |_| {
        found += 1;
        first.get_or_insert(start.elapsed());
    })?;
    let planned = start.elapsed();
    println!("\n## Plan\n");
    println!(
        "{found} reports in {planned:.1?}, the first after {:.1?}.\n",
        first.unwrap_or_default()
    );
    print_plan(&plan, &sources);

    // Files without a YouTube source go to a local channel that the person picks.
    let unassigned: Vec<EntryId> = plan
        .groups
        .iter()
        .filter(|group| group.target == Target::Unassigned)
        .flat_map(|group| group.entries.iter().map(|entry| entry.id))
        .collect();
    let target = Target::New {
        name: "Plain files".into(),
        source: None,
    };
    let plan = plan.move_entries(&unassigned, target);
    let sizes: BTreeMap<EntryId, (u64, PathBuf)> = plan
        .entries()
        .map(|entry| (entry.id, (entry.size, entry.media.clone())))
        .collect();

    let batch = Batch::new(plan)?;
    let start = Instant::now();
    let mut ends = BTreeMap::new();
    let mut duplicate = None;
    importer.run_batch(&archive, &workspace, &batch, |id, status| {
        let end = match status {
            Status::Done(_) => "done".to_owned(),
            Status::Cancelled => "cancelled".to_owned(),
            Status::Failed(ImportError::AlreadyImported(_)) => {
                duplicate = Some(id);
                "duplicate by content".to_owned()
            }
            Status::Failed(error) => format!("failed: {error}"),
            _ => return,
        };
        ends.insert(id, end);
    });
    let elapsed = start.elapsed();
    let imported: u64 = ends
        .iter()
        .filter(|(_, end)| *end == "done")
        .map(|(id, _)| sizes[id].0)
        .sum();
    println!("\n## Batch\n");
    println!(
        "{} jobs in {elapsed:.1?}. {} done, {imported} B of source media, {:.1} MB/s.\n",
        ends.len(),
        ends.values().filter(|end| *end == "done").count(),
        imported as f64 / 1e6 / elapsed.as_secs_f64()
    );
    for (id, end) in &ends {
        println!("- {}: {end}", relative(&sizes[id].1, &sources));
    }

    // The renamed holiday copy passes planning and is refused by hash at publication.
    if duplicate.is_none_or(|id| {
        !matches!(
            sizes[&id].1.file_name().and_then(|name| name.to_str()),
            Some("holiday 1.mp4" | "holiday 1 (copy).mp4")
        )
    }) || ends.len() != 19
        || ends.values().filter(|end| *end == "done").count() != 18
    {
        return Err("expected 18 imports and one duplicate by content".into());
    }
    let mut archive = archive.into_inner()?;
    archive.rescan()?;
    let catalog = archive.catalog();
    if !catalog.problems.is_empty() {
        return Err(format!("scan problems: {:?}", catalog.problems).into());
    }
    let written = folder_size(archive.root())?;
    println!(
        "\nArchive: {} channels, {} items, {written} B on disk, {} problems.",
        catalog.channels.len(),
        catalog.items.len(),
        catalog.problems.len()
    );
    let archive = Mutex::new(archive);

    let start = Instant::now();
    let rerun = importer.plan(&archive, std::slice::from_ref(&sources), |_| {})?;
    let replanned = start.elapsed();
    let declined = &sizes[&duplicate.ok_or("missing duplicate")?].1;
    for entry in rerun.entries() {
        let expected = if &entry.media == declined {
            matches!(entry.verdict, Verdict::Ready)
        } else if entry.media.ends_with("unfinished.mp4.part") {
            matches!(
                entry.verdict,
                Verdict::Unsupported {
                    reason: fermata_core::import::Unsupported::Incomplete
                }
            )
        } else {
            matches!(entry.verdict, Verdict::AlreadyImported { .. })
        };
        if !expected {
            return Err(format!(
                "unexpected verdict for {}: {:?}",
                entry.media.display(),
                entry.verdict
            )
            .into());
        }
    }
    let mut verdicts = BTreeMap::<&str, usize>::new();
    for entry in rerun.entries() {
        *verdicts.entry(verdict(&entry.verdict)).or_default() += 1;
    }
    if verdicts != BTreeMap::from([("already imported", 19), ("ready", 1), ("unsupported", 1)]) {
        return Err(format!("unexpected rerun: {verdicts:?}").into());
    }
    println!("\n## Rerun\n");
    println!("Planned again in {replanned:.1?}: {verdicts:?}.");
    Ok(())
}

fn print_plan(plan: &ImportPlan, sources: &Path) {
    for group in &plan.groups {
        let target = match &group.target {
            Target::Existing { channel } => format!("existing channel {channel}"),
            Target::New { name, source } => match source {
                Some(source) => format!("new channel \"{name}\" ({})", source.id),
                None => format!("new channel \"{name}\""),
            },
            Target::Unassigned => "unassigned".to_owned(),
        };
        println!("{target}:");
        for entry in &group.entries {
            println!(
                "- {} | {} | {} sidecars | {}",
                relative(&entry.media, sources),
                entry.title,
                entry.sidecars.len(),
                verdict(&entry.verdict)
            );
        }
    }
    for orphan in &plan.orphans {
        println!("orphan: {}", relative(&orphan.path, sources));
    }
}

fn verdict(verdict: &Verdict) -> &'static str {
    match verdict {
        Verdict::Ready => "ready",
        Verdict::Attach { .. } => "attach",
        Verdict::Duplicate { .. } => "duplicate",
        Verdict::DuplicateInBatch { .. } => "duplicate in batch",
        Verdict::AlreadyImported { .. } => "already imported",
        Verdict::Unsupported { .. } => "unsupported",
    }
}

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
        .replace('\\', "/")
}

/// Counts ffmpeg runs and their stream mappings. Any mapping without `(copy)` re-encoded.
fn report_trace(trace: &Path) -> Result {
    let mut runs = BTreeMap::<String, usize>::new();
    let mut mappings = 0;
    let mut encoded = Vec::new();
    let mut commands = Vec::new();
    for file in fs::read_dir(trace)? {
        let path = file?.path();
        if path.extension().is_none_or(|extension| extension != "log") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        let tool = name.split('-').next().unwrap_or_default().to_owned();
        *runs.entry(tool.clone()).or_default() += 1;
        if tool != "ffmpeg" {
            continue;
        }
        let arguments = fs::read_to_string(path.with_extension("args"))?;
        commands.push(arguments.replace('\n', " "));
        let log = fs::read_to_string(&path)?;
        let lines = log
            .lines()
            .skip_while(|line| *line != "Stream mapping:")
            .skip(1);
        for line in lines.take_while(|line| line.starts_with("  Stream #")) {
            mappings += 1;
            if !line.ends_with("(copy)") {
                encoded.push(line.to_owned());
            }
        }
    }
    println!("\n## ffmpeg trace of the second import\n");
    println!(
        "{runs:?}. {mappings} stream mappings, {} not `(copy)`.",
        encoded.len()
    );
    for line in &encoded {
        println!("not copied: {line}");
    }
    commands.sort();
    for command in commands {
        println!("ffmpeg {command}");
    }
    if mappings == 0 {
        return Err("no stream mappings found".into());
    }
    if !encoded.is_empty() {
        return Err("an import re-encoded a stream".into());
    }
    Ok(())
}

fn hashes(folder: &Path) -> Result<BTreeMap<String, (u64, String)>> {
    let mut all = BTreeMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(next)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let size = fs::metadata(&path)?.len();
                all.insert(relative(&path, folder), (size, sha256(&path)?));
            }
        }
    }
    Ok(all)
}

fn sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn folder_size(folder: &Path) -> Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        total += if entry.file_type()?.is_dir() {
            folder_size(&entry.path())?
        } else {
            entry.metadata()?.len()
        };
    }
    Ok(total)
}

/// Runs `ffmpeg <before> -i <inputs>... <after> <output>`. Only paths may hold spaces.
fn ffmpeg(before: &str, inputs: &[&Path], after: &str, output: &Path) -> Result {
    let mut command = Command::new(bundled()?.join(format!("ffmpeg{}", env::consts::EXE_SUFFIX)));
    command.args(["-hide_banner", "-loglevel", "error", "-y"]);
    command.args(before.split_whitespace());
    for input in inputs {
        command.arg("-i").arg(input);
    }
    let status = command
        .args(after.split_whitespace())
        .arg(output)
        .stdin(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(format!("ffmpeg could not write {}", output.display()).into());
    }
    Ok(())
}

fn lavfi(seconds: u32, size: &str, tone: u32) -> String {
    format!(
        "-f lavfi -i testsrc2=duration={seconds}:size={size}:rate=30 \
         -f lavfi -i sine=duration={seconds}:frequency={tone}"
    )
}

fn video(path: &Path, seconds: u32, tone: u32) -> Result {
    let after = "-c:v libopenh264 -c:a aac -shortest";
    ffmpeg(&lavfi(seconds, "640x360", tone), &[], after, path)
}

/// A Matroska video whose subtitle stream holds the cues of `subtitles`.
fn video_with_subtitles(path: &Path, subtitles: &Path, tone: u32) -> Result {
    let after = "-map 0 -map 1 -map 2 -c:v libopenh264 -c:a aac -c:s srt -shortest";
    ffmpeg(&lavfi(4, "640x360", tone), &[subtitles], after, path)
}

fn image(path: &Path, color: &str) -> Result {
    let before = format!("-f lavfi -i color=c={color}:size=320x180:duration=1");
    ffmpeg(&before, &[], "-frames:v 1", path)
}

/// Sound with `cover` attached, which ffprobe lists as a video stream.
fn song(path: &Path, cover: &Path, tone: u32) -> Result {
    let before = format!("-f lavfi -i sine=duration=3:frequency={tone}");
    let after = "-map 0 -map 1 -c:a aac -c:v copy -disposition:v attached_pic";
    ffmpeg(&before, &[cover], after, path)
}

fn info_json(path: &Path, video: &str, title: &str, channel: (&str, &str), day: u32) -> Result {
    let info = serde_json::json!({
        "id": video,
        "title": title,
        "description": format!("{title}\nRecorded for the import check."),
        "upload_date": format!("202311{day:02}"),
        "timestamp": 1_699_747_200 + u64::from(day) * 86_400,
        "duration": 3,
        "thumbnail": format!("https://i.ytimg.com/vi/{video}/maxresdefault.jpg"),
        "channel_id": channel.0,
        "channel": channel.1,
        "uploader": channel.1,
        "extractor": "youtube",
        "extractor_key": "Youtube",
        "webpage_url": format!("https://www.youtube.com/watch?v={video}"),
    });
    fs::write(path, serde_json::to_vec_pretty(&info)?)?;
    Ok(())
}

const SUBTITLES: &str =
    "1\n00:00:00,500 --> 00:00:02,000\nHello\n\n2\n00:00:02,500 --> 00:00:03,500\nAgain\n";
const WEBVTT: &str =
    "WEBVTT\n\n00:00:00.500 --> 00:00:02.000\nHello\n\n00:00:02.500 --> 00:00:03.500\nAgain\n";

/// 21 media files: 7 downloads with info.json from channel A, 6 from channel B with the channel
/// in the folder name, 5 plain files, and 3 copies or partial downloads. Plus one orphan.
fn write_sources(sources: &Path) -> Result {
    let a = sources.join("Channel A");
    let b = sources.join(format!("Channel B [{CHANNEL_B}]"));
    let plain = sources.join("Plain");
    let copies = sources.join("Copies");
    for folder in [&a, &b, &plain, &copies] {
        fs::create_dir_all(folder)?;
    }
    let srt = sources.join("subtitles.srt");
    fs::write(&srt, SUBTITLES)?;

    for n in 1..=7u32 {
        let id = format!("aaaaaaaaa{n:02}");
        let title = format!("A clip {n}");
        let stem = format!("{title} [{id}]");
        if n == 5 {
            // The embedded track and the sidecar hold the same cues, so only one is kept.
            video_with_subtitles(&a.join(format!("{stem}.mkv")), &srt, 300 + n * 40)?;
            fs::copy(&srt, a.join(format!("{stem}.en.srt")))?;
        } else {
            video(&a.join(format!("{stem}.mp4")), 3, 300 + n * 40)?;
        }
        info_json(
            &a.join(format!("{stem}.info.json")),
            &id,
            &title,
            (CHANNEL_A, "Channel A"),
            n,
        )?;
        image(
            &a.join(format!("{stem}.jpg")),
            ["red", "green", "blue"][n as usize % 3],
        )?;
        if n % 2 == 1 && n != 5 {
            fs::write(a.join(format!("{stem}.en.vtt")), WEBVTT)?;
        }
        if n % 2 == 0 {
            // The same text as info.json's description, so it is stored once.
            let description = format!("{title}\nRecorded for the import check.\n");
            fs::write(a.join(format!("{stem}.description")), description)?;
        }
        if n == 7 {
            let chat = "{\"replayChatItemAction\":{\"actions\":[]}}\n";
            fs::write(a.join(format!("{stem}.live_chat.json")), chat)?;
        }
    }

    for n in 1..=6u32 {
        let stem = format!("B 노래 {n} [bbbbbbbbb{n:02}]");
        let cover = b.join(format!("{stem}.png"));
        image(&cover, ["orange", "purple", "gray"][n as usize % 3])?;
        if n == 6 {
            // Cover art identical to the thumbnail beside it.
            let jpg = b.join(format!("{stem}.jpg"));
            image(&jpg, "yellow")?;
            song(&b.join(format!("{stem}.m4a")), &jpg, 660)?;
        } else {
            video(&b.join(format!("{stem}.mkv")), 3, 500 + n * 30)?;
        }
    }

    video(&plain.join("holiday 1.mp4"), 5, 220)?;
    video(&plain.join("holiday 2.mp4"), 5, 240)?;
    video_with_subtitles(&plain.join("concert.mkv"), &srt, 260)?;
    let cover = sources.join("cover.jpg");
    image(&cover, "teal")?;
    song(&plain.join("song.m4a"), &cover, 280)?;
    let memo = plain.join("voice memo.flac");
    ffmpeg(
        "-f lavfi -i sine=duration=3:frequency=300",
        &[],
        "-c:a flac",
        &memo,
    )?;
    fs::remove_file(&cover)?;
    fs::remove_file(&srt)?;

    let first = "A clip 1 [aaaaaaaaa01]";
    fs::copy(
        a.join(format!("{first}.mp4")),
        copies.join(format!("{first}.mp4")),
    )?;
    fs::copy(
        plain.join("holiday 1.mp4"),
        copies.join("holiday 1 (copy).mp4"),
    )?;
    fs::copy(
        plain.join("holiday 2.mp4"),
        copies.join("unfinished.mp4.part"),
    )?;
    info_json(
        &copies.join("lonely [zzzzzzzzzzz].info.json"),
        "zzzzzzzzzzz",
        "lonely",
        (CHANNEL_A, "Channel A"),
        30,
    )?;
    Ok(())
}

/// Times SHA-256 alone, a stream copy alone, and a whole import, which runs both at once.
fn hash(root: &Path, mib: u64) -> Result {
    empty(root)?;
    let big = root.join("big.mkv");
    // Raw frames make a large file quickly. Stream copy and hashing both scale with bytes.
    let frame = 1280 * 720 * 3 / 2;
    let seconds = u32::try_from((mib << 20) / frame / 30 + 1)?;
    let after = "-c:v rawvideo -pix_fmt yuv420p -c:a flac -shortest";
    ffmpeg(&lavfi(seconds, "1280x720", 440), &[], after, &big)?;
    let size = fs::metadata(&big)?.len();
    println!("{size} B, {seconds} s of 720p raw video. The file is in the page cache.");

    let median = |mut times: Vec<Duration>| {
        times.sort();
        times[times.len() / 2]
    };
    let rate = |time: Duration| size as f64 / 1e6 / time.as_secs_f64();
    let mut hashed = Vec::new();
    let mut copied = Vec::new();
    let mut synced = Vec::new();
    let mut imported = Vec::new();
    let mut phases = [Vec::new(), Vec::new(), Vec::new()];
    let tool = MediaTool::in_folder(&bundled()?)?;
    for round in 0..ROUNDS {
        let start = Instant::now();
        let _ = sha256(&big)?;
        hashed.push(start.elapsed());

        let copy = root.join("copy.mkv");
        let start = Instant::now();
        ffmpeg("", &[&big], "-map 0 -c copy -f matroska", &copy)?;
        copied.push(start.elapsed());
        // Publishing syncs the copy before it renames it.
        let start = Instant::now();
        fs::OpenOptions::new().write(true).open(&copy)?.sync_all()?;
        synced.push(start.elapsed());
        fs::remove_file(&copy)?;

        let folder = root.join(format!("archive-{round}"));
        let mut archive = Archive::create(&folder)?;
        let mut workspace = Workspace::open(root.join(format!("workspace-{round}.sqlite")))?;
        let channel = Channel::new("Large", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace)?;
        let (archive, workspace) = (Mutex::new(archive), Mutex::new(workspace));
        let request = Request {
            channel: channel.id(),
            source: big.clone(),
            sidecars: Vec::new(),
            title: None,
            youtube_id: None,
        };
        let importer = Importer::new(tool.clone());
        let start = Instant::now();
        let (mut copying, mut publishing) = (None, None);
        let status = importer.run(
            &archive,
            &workspace,
            &request,
            &Cancel::default(),
            |status| match status {
                Status::Copying { .. } => copying = copying.or(Some(start.elapsed())),
                Status::Publishing => publishing = Some(start.elapsed()),
                _ => {}
            },
        );
        let end = start.elapsed();
        imported.push(end);
        let (copying, publishing) = (copying.unwrap_or_default(), publishing.unwrap_or(end));
        for (phase, time) in
            phases
                .iter_mut()
                .zip([copying, publishing - copying, end - publishing])
        {
            phase.push(time);
        }
        if !matches!(status, Status::Done(_)) {
            return Err(format!("the import ended with {status:?}").into());
        }
        drop((archive, workspace));
        fs::remove_dir_all(&folder)?;
    }
    let (hashed, copied, synced) = (median(hashed), median(copied), median(synced));
    let imported = median(imported);
    let [probing, copying, publishing] = phases.map(median);
    println!("median of {ROUNDS} | time | MB/s");
    println!("SHA-256 alone | {hashed:.2?} | {:.0}", rate(hashed));
    println!("stream copy alone | {copied:.2?} | {:.0}", rate(copied));
    println!("sync of the copy | {synced:.2?} | {:.0}", rate(synced));
    println!("import | {imported:.2?} | {:.0}", rate(imported));
    println!("- probe | {probing:.2?} |");
    println!(
        "- copy and hash at once | {copying:.2?} | {:.0}",
        rate(copying)
    );
    println!("- publish, with sync | {publishing:.2?} |");
    Ok(())
}
