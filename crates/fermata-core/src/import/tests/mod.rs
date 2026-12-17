mod batch;
mod plan;
mod sidecars;
mod single;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use jiff::civil::date;
use tempfile::TempDir;

use super::*;
use crate::MediaKind;
use crate::archive::{Channel, Published};

const VIDEO: &str = "dQw4w9WgXcQ";
const OTHER_VIDEO: &str = "9bZkp7q19f0";
const CHANNEL_A: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";
const CHANNEL_B: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";

struct Fixture {
    importer: Importer,
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
    channel: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let tool = MediaTool::in_folder(&crate::test_tools()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Retired creator", vec![]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        fs::create_dir(dir.path().join("sources")).unwrap();
        Self {
            importer: Importer::new(tool),
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            channel: channel.id(),
            dir,
        }
    }

    fn sources(&self) -> PathBuf {
        self.dir.path().join("sources")
    }

    fn request(&self, source: &Path, youtube_id: Option<&str>) -> Request {
        Request {
            channel: self.channel,
            source: source.to_owned(),
            sidecars: Vec::new(),
            title: None,
            youtube_id: youtube_id.map(str::to_owned),
        }
    }

    /// Returns every reported state. The last one is also the returned one.
    fn import_with(
        &self,
        request: &Request,
        cancel: &Cancel,
        mut during: impl FnMut(&Status),
    ) -> Vec<String> {
        let mut states = Vec::new();
        let last = self
            .importer
            .run(&self.archive, &self.workspace, request, cancel, |status| {
                states.push(format!("{status:?}"));
                during(status);
            });
        assert_eq!(states.last(), Some(&format!("{last:?}")));
        states
    }

    fn import(&self, source: &Path, youtube_id: Option<&str>) -> Status {
        let request = self.request(source, youtube_id);
        self.importer.run(
            &self.archive,
            &self.workspace,
            &request,
            &Cancel::default(),
            |_| {},
        )
    }

    fn plan(&self, picked: &[&Path]) -> ImportPlan {
        let picked: Vec<_> = picked.iter().map(|path| path.to_path_buf()).collect();
        let mut found = Vec::new();
        let plan = self
            .importer
            .plan(&self.archive, &picked, |event| found.push(event.clone()))
            .unwrap();
        let reported: Vec<_> = found
            .iter()
            .filter_map(|event| match event {
                Found::Entry { entry, .. } => Some(entry.id),
                Found::Orphan { .. } => None,
            })
            .collect();
        let mut planned: Vec<_> = plan.entries().map(|entry| entry.id).collect();
        planned.sort();
        assert_eq!(
            reported, planned,
            "every entry is reported once, in id order"
        );
        plan
    }

    /// Runs a batch and returns the states of each entry.
    fn run(&self, batch: &Batch) -> BTreeMap<EntryId, Vec<String>> {
        self.run_with(batch, |_, _| {})
    }

    fn run_with(
        &self,
        batch: &Batch,
        mut during: impl FnMut(EntryId, &Status),
    ) -> BTreeMap<EntryId, Vec<String>> {
        let mut states: BTreeMap<_, Vec<_>> = BTreeMap::new();
        self.importer
            .run_batch(&self.archive, &self.workspace, batch, |id, status| {
                states.entry(id).or_default().push(format!("{status:?}"));
                during(id, status);
            });
        states
    }

    /// Writes a file with ffmpeg's generated test sources.
    fn media(&self, path: &Path, args: &str) -> PathBuf {
        let status = Command::new(&self.importer.tool.ffmpeg)
            .args(["-v", "error", "-y"])
            .args(args.split(' '))
            .arg(path)
            .status()
            .unwrap();
        assert!(
            status.success(),
            "ffmpeg could not write {}",
            path.display()
        );
        path.to_owned()
    }

    /// One second of video with sound. `tone` makes the bytes differ between clips.
    fn clip(&self, path: &Path, tone: u32) -> PathBuf {
        self.media(
            path,
            &format!(
                "-f lavfi -i testsrc=duration=1:size=64x48:rate=10 \
                 -f lavfi -i sine=duration=1:frequency={tone} -c:v mpeg4 -c:a aac -shortest"
            ),
        )
    }

    fn video(&self) -> PathBuf {
        self.clip(&self.sources().join("clip.mp4"), 440)
    }

    /// A JPEG to attach as cover art and to place beside media.
    fn cover(&self, name: &str, color: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        self.media(
            &path,
            &format!("-f lavfi -i color=c={color}:size=16x16:duration=1 -frames:v 1"),
        )
    }

    /// One second of sound with `cover` attached, which ffprobe lists as a video stream.
    fn song(&self, path: &Path, cover: &Path) -> PathBuf {
        self.media(
            path,
            &format!(
                "-f lavfi -i sine=duration=1 -i {} -map 0 -map 1 -c:a aac -c:v copy \
                 -disposition:v attached_pic",
                cover.display()
            ),
        )
    }

    fn item(&self, id: ItemId) -> (Item, PathBuf) {
        let archive = self.archive.lock().unwrap();
        let entry = &archive.catalog().items[&id];
        let version = &entry.record.versions()[0];
        let file = archive.root().join(&entry.folder).join(version.file_name());
        (entry.record.clone(), file)
    }

    fn item_dir(&self, id: ItemId) -> PathBuf {
        let archive = self.archive.lock().unwrap();
        archive.root().join(&archive.catalog().items[&id].folder)
    }

    /// Item IDs by title.
    fn items(&self) -> BTreeMap<String, ItemId> {
        let archive = self.archive.lock().unwrap();
        archive
            .catalog()
            .items
            .values()
            .map(|entry| (entry.record.title.clone(), entry.record.id()))
            .collect()
    }

    fn owner(&self, id: ItemId) -> Channel {
        let archive = self.archive.lock().unwrap();
        let owner = archive.catalog().items[&id].owner;
        archive.catalog().channels[&owner].record.clone()
    }

    fn item_count(&self) -> usize {
        self.archive.lock().unwrap().catalog().items.len()
    }

    fn staged_files(&self) -> usize {
        let staging = self.archive.lock().unwrap().root().join("staging");
        fs::read_dir(staging).map_or(0, Iterator::count)
    }

    /// Hashes of the packets in each audio, video, and subtitle stream, without the container.
    fn packets(&self, path: &Path) -> Vec<String> {
        let output = Command::new(&self.importer.tool.ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:V?", "-map", "0:a?", "-map", "0:s?", "-c", "copy"])
            .args(["-f", "streamhash", "-hash", "sha256", "-"])
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    }

    /// Adds an item known only by its metadata, as a catalog scan would.
    fn catalog_item(&self, title: &str, video: &str) -> ItemId {
        let item = Item::new(title, Some(SourceId::youtube(video)));
        let mut archive = self.archive.lock().unwrap();
        let mut workspace = self.workspace.lock().unwrap();
        let _ = archive
            .create_item(self.channel, &item, None, &[], &mut workspace)
            .unwrap();
        item.id()
    }
}

/// Writes `<title> [<video>].info.json` as yt-dlp does, with the fields that imports read.
fn info_json(folder: &Path, stem: &str, video: &str, channel: (&str, &str)) -> PathBuf {
    let path = folder.join(format!("{stem}.info.json"));
    let info = serde_json::json!({
        "id": video,
        "title": format!("{stem} from info"),
        "description": "Line one\nLine two",
        "timestamp": 1_700_000_000,
        "upload_date": "20231114",
        "duration": 213,
        "thumbnail": format!("https://i.ytimg.com/vi/{video}/maxresdefault.jpg"),
        "channel_id": channel.0,
        "channel": channel.1,
        "uploader": channel.1,
        "extractor": "youtube",
        "extractor_key": "Youtube",
        "webpage_url": format!("https://www.youtube.com/watch?v={video}"),
        "formats": [{"format_id": "18"}],
    });
    fs::write(&path, serde_json::to_vec_pretty(&info).unwrap()).unwrap();
    path
}

fn done(status: Status) -> ItemId {
    match status {
        Status::Done(id) => id,
        other => panic!("expected a finished import, got {other:?}"),
    }
}

fn failed(status: Status) -> ImportError {
    match status {
        Status::Failed(error) => error,
        other => panic!("expected a failed import, got {other:?}"),
    }
}

fn entry<'a>(plan: &'a ImportPlan, name: &str) -> &'a PlanEntry {
    plan.entries()
        .find(|entry| entry.media.file_name() == Some(OsStr::new(name)))
        .unwrap_or_else(|| panic!("{name} is not in the plan"))
}

fn target_of(plan: &ImportPlan, name: &str) -> Target {
    plan.groups
        .iter()
        .find(|group| group.entries.iter().any(|e| e.media.ends_with(name)))
        .map(|group| group.target.clone())
        .unwrap()
}

fn attachments(item: &Item) -> Vec<(String, AttachmentKind)> {
    item.attachments()
        .iter()
        .map(|attachment| (attachment.file.clone(), attachment.kind.clone()))
        .collect()
}

#[test]
fn fixture_releases_the_workspace_and_archive_before_cleanup() {
    let fixture = Fixture::new();
    let path = fixture.dir.path().to_owned();
    done(fixture.import(&fixture.video(), None));
    drop(fixture);
    assert!(!path.exists());
}

#[test]
fn a_probe_reads_the_size_of_each_video_stream() {
    let fixture = Fixture::new();
    let probe = fixture.importer.tool.probe(&fixture.video()).unwrap();
    let sizes: Vec<_> = (probe.streams.iter())
        .map(|stream| (stream.kind, stream.width, stream.height))
        .collect();
    assert_eq!(
        sizes,
        [
            (StreamKind::Video, Some(64), Some(48)),
            (StreamKind::Audio, None, None),
        ]
    );
}
