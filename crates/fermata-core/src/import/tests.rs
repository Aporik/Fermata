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
        let tool = MediaTool::from_env().expect("imports need ffmpeg and ffprobe in PATH");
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
        let version = entry.record.versions()[0];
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
fn a_video_is_copied_into_matroska_without_re_encoding() {
    let fixture = Fixture::new();
    let source = fixture.video();
    let original = fs::read(&source).unwrap();
    let mut finished = None;

    let states = fixture.import_with(
        &fixture.request(&source, None),
        &Cancel::default(),
        |status| {
            if let Status::Done(id) = status {
                finished = Some(*id);
            }
        },
    );

    assert_eq!(states[0], "Probing");
    assert!(states[1].starts_with("Copying"));
    assert_eq!(states[states.len() - 2], "Publishing");
    let (item, file) = fixture.item(finished.unwrap());
    assert_eq!(item.title, "clip");
    assert_eq!(item.versions()[0].kind, MediaKind::Video);
    assert_eq!(item.representative(), Some(item.versions()[0]));
    assert_eq!(file.extension(), Some(OsStr::new("mkv")));
    assert_eq!(fixture.packets(&file), fixture.packets(&source));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fixture.staged_files(), 0);
    let imported = &item.imports[0];
    assert_eq!(imported.version, item.versions()[0].id);
    assert_eq!(
        (imported.name.as_str(), imported.size),
        ("clip.mp4", original.len() as u64)
    );
    assert_eq!(
        imported.sha256,
        same::sha256(&source, None).unwrap().unwrap()
    );
}

#[test]
fn cover_art_becomes_a_thumbnail_file_and_identical_sidecars_are_stored_once() {
    let fixture = Fixture::new();
    let red = fixture.cover("red.jpg", "red");
    let blue = fixture.cover("blue.jpg", "blue");
    let song = fixture.song(&fixture.sources().join("song.m4a"), &red);
    fs::copy(&red, fixture.sources().join("song.jpg")).unwrap();
    fs::copy(&blue, fixture.sources().join("song.webp")).unwrap();

    let plan = fixture.plan(&[&fixture.sources()]);
    let song_id = entry(&plan, "song.m4a").id;
    let batch = Batch::new(plan.move_entries(
        &[song_id],
        Target::Existing {
            channel: fixture.channel,
        },
    ))
    .unwrap();
    fixture.run(&batch);

    let id = fixture.items()["song"];
    let (item, file) = fixture.item(id);
    assert_eq!(item.versions()[0].kind, MediaKind::Audio);
    assert_eq!(file.extension(), Some(OsStr::new("mka")));
    assert_eq!(fixture.packets(&file), fixture.packets(&song));
    assert_eq!(
        attachments(&item),
        [
            ("thumbnail.jpg".into(), AttachmentKind::Thumbnail),
            ("thumbnail.webp".into(), AttachmentKind::Thumbnail),
        ]
    );
    let dir = fixture.item_dir(id);
    assert_eq!(
        fs::read(dir.join("thumbnail.jpg")).unwrap(),
        fs::read(&red).unwrap()
    );
    assert_eq!(
        fs::read(dir.join("thumbnail.webp")).unwrap(),
        fs::read(&blue).unwrap()
    );
    let streams = fixture.importer.tool.probe(&file).unwrap().streams;
    assert!(
        streams
            .iter()
            .all(|stream| stream.kind != StreamKind::Picture)
    );
}

#[test]
fn sidecars_belong_to_the_media_file_with_their_stem() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let stem = format!("Song [{VIDEO}]");
    fixture.clip(&folder.join(format!("{stem}.mp4")), 300);
    fixture.clip(&folder.join("Plain.mkv"), 400);
    for suffix in [
        ".info.json",
        ".description",
        ".en.vtt",
        ".zh-Hans.srt",
        ".webp",
        ".live_chat.json",
        ".annotations.xml",
    ] {
        fs::write(folder.join(format!("{stem}{suffix}")), "sidecar").unwrap();
    }
    fs::write(folder.join("Plain.lrc"), "[00:01.00]la").unwrap();
    fs::write(folder.join("Lonely [abcdefghijk].info.json"), "{}").unwrap();
    fs::write(folder.join("folder.jpg"), "cover").unwrap();
    fs::write(folder.join("notes.txt"), "not media").unwrap();
    fs::write(folder.join(format!("{stem}.f137.mp4.part")), "partial").unwrap();

    let plan = fixture.plan(&[&folder]);

    let kinds = |name: &str| -> Vec<AttachmentKind> {
        entry(&plan, name)
            .sidecars
            .iter()
            .map(|sidecar| sidecar.kind.clone())
            .collect()
    };
    let mut song = kinds(&format!("{stem}.mp4"));
    song.sort_by_key(|kind| format!("{kind:?}"));
    assert_eq!(
        song,
        [
            AttachmentKind::Annotations,
            AttachmentKind::Description,
            AttachmentKind::Info,
            AttachmentKind::LiveChat,
            AttachmentKind::Subtitles(Some("en".into())),
            AttachmentKind::Subtitles(Some("zh-Hans".into())),
            AttachmentKind::Thumbnail,
        ]
    );
    assert_eq!(kinds("Plain.mkv"), [AttachmentKind::Subtitles(None)]);
    let mut orphans: Vec<_> = plan
        .orphans
        .iter()
        .map(|sidecar| (plan::file_name(&sidecar.path), sidecar.kind.clone()))
        .collect();
    orphans.sort_by_key(|(name, _)| name.clone());
    assert_eq!(
        orphans,
        [
            (
                "Lonely [abcdefghijk].info.json".into(),
                AttachmentKind::Info
            ),
            ("folder.jpg".into(), AttachmentKind::Thumbnail),
        ]
    );
    let verdict = |name: &str| entry(&plan, name).verdict.clone();
    let unsupported = |reason| Verdict::Unsupported { reason };
    assert_eq!(verdict("notes.txt"), unsupported(Unsupported::NoMedia));
    assert_eq!(
        verdict(&format!("{stem}.f137.mp4.part")),
        unsupported(Unsupported::Incomplete)
    );
    assert_eq!(verdict("Plain.mkv"), Verdict::Ready);

    let picked = fixture.plan(&[&folder.join("Plain.mkv")]);
    assert_eq!(picked.entries().count(), 1);
    assert_eq!(picked.entries().next().unwrap().sidecars.len(), 1);
    assert_eq!(picked.orphans, []);
}

#[test]
fn metadata_comes_from_info_json_then_tags_then_the_file_name() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let tags = "-metadata title=Tagged -metadata date=20200102 \
                -metadata comment=https://www.youtube.com/watch?v=9bZkp7q19f0 \
                -metadata description=Embedded";
    let tagged = |name: &str, tone: u32| {
        fixture.media(
            &folder.join(name),
            &format!(
                "-f lavfi -i testsrc=duration=2:size=64x48:rate=10 \
                 -f lavfi -i sine=duration=2:frequency={tone} -c:v mpeg4 -c:a aac -shortest {tags}"
            ),
        )
    };
    tagged(&format!("Both [{VIDEO}].mkv"), 300);
    info_json(
        &folder,
        &format!("Both [{VIDEO}]"),
        VIDEO,
        (CHANNEL_A, "Channel A"),
    );
    tagged("Tags only [abcdefghijk].mkv", 400);
    fixture.clip(&folder.join("Name only [abcdefghijk].mp4"), 500);

    let plan = fixture.plan(&[&folder]);

    let both = entry(&plan, &format!("Both [{VIDEO}].mkv"));
    assert_eq!(both.title, format!("Both [{VIDEO}] from info"));
    assert_eq!(both.youtube_id.as_deref(), Some(VIDEO));
    let exact = jiff::Timestamp::from_second(1_700_000_000).unwrap();
    assert_eq!(both.published, Some(Published::Exact { at: exact }));
    let tagged = entry(&plan, "Tags only [abcdefghijk].mkv");
    assert_eq!(tagged.title, "Tagged");
    assert_eq!(tagged.youtube_id.as_deref(), Some(OTHER_VIDEO));
    let day = date(2020, 1, 2);
    assert_eq!(tagged.published, Some(Published::Day { on: day }));
    let named = entry(&plan, "Name only [abcdefghijk].mp4");
    assert_eq!(named.title, "Name only");
    assert_eq!(named.youtube_id.as_deref(), Some("abcdefghijk"));
    assert_eq!(named.published, None);

    let batch = Batch::new(plan.clone().move_entries(
        &plan.entries().map(|entry| entry.id).collect::<Vec<_>>(),
        Target::Existing {
            channel: fixture.channel,
        },
    ))
    .unwrap();
    fixture.run(&batch);
    let items = fixture.items();
    let (both, _) = fixture.item(items[&format!("Both [{VIDEO}] from info")]);
    assert_eq!(both.description.as_deref(), Some("Line one\nLine two"));
    assert_eq!(both.duration, Some(213));
    assert_eq!(
        both.thumbnails,
        [format!("https://i.ytimg.com/vi/{VIDEO}/maxresdefault.jpg")]
    );
    let (tagged, _) = fixture.item(items["Tagged"]);
    assert_eq!(tagged.description.as_deref(), Some("Embedded"));
    assert_eq!(tagged.duration, Some(2));
    assert_eq!(tagged.source(), Some(&SourceId::youtube(OTHER_VIDEO)));
}

#[test]
fn sidecars_with_content_the_item_holds_are_not_copied_again() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let english = "WEBVTT\nKind: captions\nLanguage: en\n\n\
                   00:00:00.000 --> 00:00:00.500 align:start position:0%\nHello <c>there</c>\n\n\
                   00:00:00.500 --> 00:00:01.000\nBye\n";
    let track = fixture.dir.path().join("embedded.vtt");
    fs::write(&track, english).unwrap();
    let stem = format!("Talk [{VIDEO}]");
    let source = fixture.media(
        &folder.join(format!("{stem}.mkv")),
        &format!(
            "-f lavfi -i testsrc=duration=1:size=64x48:rate=10 -f lavfi -i sine=duration=1 \
             -i {} -map 0 -map 1 -map 2 -c:v mpeg4 -c:a aac -c:s copy -shortest",
            track.display()
        ),
    );
    let info = info_json(&folder, &stem, VIDEO, (CHANNEL_A, "Channel A"));
    fs::write(
        folder.join(format!("{stem}.en.vtt")),
        english.replace('\n', "\r\n"),
    )
    .unwrap();
    fs::write(
        folder.join(format!("{stem}.ko.vtt")),
        english.replace("Bye", "안녕"),
    )
    .unwrap();
    fs::write(
        folder.join(format!("{stem}.description")),
        "Line one  \r\nLine two\n\n",
    )
    .unwrap();
    fs::write(
        folder.join(format!("{stem}.live_chat.json")),
        "{\"chat\":1}\n",
    )
    .unwrap();

    let plan = fixture.plan(&[&folder]);
    fixture.run(&Batch::new(plan).unwrap());

    let id = fixture.items()[&format!("{stem} from info")];
    let (item, file) = fixture.item(id);
    assert_eq!(
        attachments(&item),
        [
            ("info.json".into(), AttachmentKind::Info),
            (
                "subtitles.ko.vtt".into(),
                AttachmentKind::Subtitles(Some("ko".into()))
            ),
            ("live_chat.json".into(), AttachmentKind::LiveChat),
        ]
    );
    let dir = fixture.item_dir(id);
    assert_eq!(
        fs::read(dir.join("info.json")).unwrap(),
        fs::read(&info).unwrap()
    );
    assert_eq!(fixture.packets(&file), fixture.packets(&source));
    assert_eq!(
        fixture.packets(&file).len(),
        3,
        "video, audio, and subtitles"
    );
}

#[test]
fn mp4_subtitles_stay_in_the_source_and_their_sidecar_is_kept() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let track = fixture.dir.path().join("track.srt");
    fs::write(&track, "1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();
    fixture.media(
        &folder.join("Lecture.mp4"),
        &format!(
            "-f lavfi -i testsrc=duration=1:size=64x48:rate=10 -f lavfi -i sine=duration=1 \
             -i {} -map 0 -map 1 -map 2 -c:v mpeg4 -c:a aac -c:s mov_text -shortest",
            track.display()
        ),
    );
    fs::copy(&track, folder.join("Lecture.en.srt")).unwrap();

    let plan = fixture.plan(&[&folder]);
    let id = plan.entries().next().unwrap().id;
    let target = Target::Existing {
        channel: fixture.channel,
    };
    fixture.run(&Batch::new(plan.move_entries(&[id], target)).unwrap());

    let (item, file) = fixture.item(fixture.items()["Lecture"]);
    assert_eq!(
        attachments(&item),
        [(
            "subtitles.en.srt".into(),
            AttachmentKind::Subtitles(Some("en".into()))
        )]
    );
    let streams = fixture.importer.tool.probe(&file).unwrap().streams;
    assert!(
        streams
            .iter()
            .all(|stream| stream.kind != StreamKind::Subtitle)
    );
}

#[test]
fn files_are_grouped_by_their_youtube_channel() {
    let fixture = Fixture::new();
    let existing = Channel::new("Known A", vec![SourceId::youtube(CHANNEL_A)]);
    let _ = fixture
        .archive
        .lock()
        .unwrap()
        .create_channel(&existing, &mut fixture.workspace.lock().unwrap())
        .unwrap();
    let folder = fixture.sources();
    let a = format!("From A [{VIDEO}]");
    fixture.clip(&folder.join(format!("{a}.mkv")), 300);
    info_json(&folder, &a, VIDEO, (CHANNEL_A, "Channel A"));
    let b = format!("From B [{OTHER_VIDEO}]");
    fixture.clip(&folder.join(format!("{b}.mp4")), 400);
    info_json(&folder, &b, OTHER_VIDEO, (CHANNEL_B, "Channel B"));
    let by_folder = folder.join(format!("Channel B [{CHANNEL_B}]"));
    fs::create_dir(&by_folder).unwrap();
    fixture.clip(&by_folder.join("Also B.mp4"), 500);
    fixture.clip(&folder.join("home video.mp4"), 600);

    let plan = fixture.plan(&[&folder]);

    assert_eq!(
        target_of(&plan, &format!("{a}.mkv")),
        Target::Existing {
            channel: existing.id()
        }
    );
    let channel_b = Target::New {
        name: "Channel B".into(),
        source: Some(SourceId::youtube(CHANNEL_B)),
    };
    assert_eq!(target_of(&plan, &format!("{b}.mp4")), channel_b);
    assert_eq!(target_of(&plan, "Also B.mp4"), channel_b);
    assert_eq!(target_of(&plan, "home video.mp4"), Target::Unassigned);
    assert_eq!(plan.groups.last().unwrap().target, Target::Unassigned);

    let home = entry(&plan, "home video.mp4").id;
    let plan = plan.move_entries(
        &[home],
        Target::New {
            name: "Family".into(),
            source: None,
        },
    );
    let states = fixture.run(&Batch::new(plan).unwrap());
    assert!(
        states
            .values()
            .all(|states| states.last().unwrap().starts_with("Done"))
    );

    let items = fixture.items();
    assert_eq!(
        fixture.owner(items[&format!("{a} from info")]).id(),
        existing.id()
    );
    let b = fixture.owner(items[&format!("From B [{OTHER_VIDEO}] from info")]);
    assert_eq!(
        (b.name.as_str(), b.sources()),
        ("Channel B", &[SourceId::youtube(CHANNEL_B)][..])
    );
    assert_eq!(fixture.owner(items["Also B"]).id(), b.id());
    let family = fixture.owner(items["home video"]);
    assert_eq!(
        (family.name.as_str(), family.sources()),
        ("Family", &[][..])
    );
}

#[test]
fn info_prefers_timestamp_then_release_timestamp_then_upload_day() {
    let published = |bytes: &[u8]| metadata::info_json(bytes).published;
    let exact = |seconds| {
        Some(Published::Exact {
            at: jiff::Timestamp::from_second(seconds).unwrap(),
        })
    };
    assert_eq!(
        published(br#"{"timestamp":10,"release_timestamp":20,"upload_date":"20210101"}"#),
        exact(10)
    );
    assert_eq!(
        published(br#"{"release_timestamp":20,"upload_date":"20210101"}"#),
        exact(20)
    );
    assert_eq!(
        published(br#"{"upload_date":"20210101"}"#),
        Some(Published::Day {
            on: date(2021, 1, 1)
        })
    );
}

#[test]
fn import_keeps_the_most_precise_publication_time() {
    let mut existing = Item::new("RSS", None);
    existing.published = Some(Published::Exact {
        at: jiff::Timestamp::from_second(1_700_000_000).unwrap(),
    });
    let mut sources = metadata::Sources {
        info: metadata::info_json(br#"{"upload_date":"20231114"}"#),
        ..metadata::Sources::default()
    };
    assert_eq!(sources.merge(Some(&existing)).published, existing.published);
    sources.info = metadata::info_json(br#"{"timestamp":10}"#);
    assert_eq!(
        sources.merge(Some(&existing)).published,
        sources.info.published
    );
    existing.published = Some(Published::Day {
        on: date(2023, 11, 14),
    });
    assert_eq!(
        sources.merge(Some(&existing)).published,
        sources.info.published
    );
}

fn example_plan() -> ImportPlan {
    let entry = |id, verdict| PlanEntry {
        id: EntryId(id),
        media: PathBuf::from(format!("{id}.mp4")),
        sidecars: Vec::new(),
        title: id.to_string(),
        youtube_id: None,
        published: None,
        size: 1,
        excluded: false,
        verdict,
    };
    let channel = Channel::new("Existing", vec![]).id();
    let item = Item::new("catalog", None).id();
    let proposed = Target::New {
        name: "Proposed".into(),
        source: Some(SourceId::youtube(CHANNEL_B)),
    };
    ImportPlan {
        groups: vec![
            PlanGroup {
                target: Target::Existing { channel },
                entries: vec![entry(0, Verdict::Attach { item }), entry(1, Verdict::Ready)],
            },
            PlanGroup {
                target: proposed,
                entries: vec![entry(2, Verdict::Ready)],
            },
            PlanGroup {
                target: Target::Unassigned,
                entries: vec![entry(3, Verdict::Ready)],
            },
        ],
        orphans: Vec::new(),
    }
}

#[test]
fn only_included_importable_entries_need_a_channel() {
    let mut plan = example_plan();
    let unassigned = &mut plan.groups.last_mut().unwrap().entries;
    let skipped = PlanEntry {
        id: EntryId(4),
        verdict: Verdict::Unsupported {
            reason: Unsupported::NoMedia,
        },
        ..unassigned[0].clone()
    };
    unassigned.push(skipped);
    assert_eq!(plan.unassigned_blocking_count(), 1);
    assert!(matches!(
        Batch::new(plan.clone()),
        Err(ImportError::UnassignedEntries(1))
    ));
    let omitted = [EntryId(0), EntryId(3)];
    let excluded = plan.clone().set_excluded(&omitted, true);
    assert_eq!(excluded.unassigned_blocking_count(), 0);
    let batch = Batch::new(excluded.clone()).unwrap();
    assert_eq!(batch.jobs().map(|(id, _)| id.0).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(excluded.set_excluded(&omitted, false), plan);
}

#[test]
fn moving_entries_keeps_attach_entries_and_drops_empty_groups() {
    let plan = example_plan();
    let Target::Existing { channel } = plan.groups[0].target else {
        panic!("expected an existing channel");
    };
    let ids = |plan: &ImportPlan| -> Vec<(Target, Vec<u32>)> {
        plan.groups
            .iter()
            .map(|group| {
                let ids = group.entries.iter().map(|entry| entry.id.0).collect();
                (group.target.clone(), ids)
            })
            .collect()
    };
    let renamed = Target::New {
        name: "Renamed".into(),
        source: Some(SourceId::youtube(CHANNEL_B)),
    };
    let plan = plan.move_entries(&[EntryId(2)], renamed.clone());
    assert_eq!(
        ids(&plan),
        [
            (Target::Existing { channel }, vec![0, 1]),
            (renamed.clone(), vec![2]),
            (Target::Unassigned, vec![3]),
        ]
    );

    let plan = plan.move_entries(&[EntryId(0), EntryId(1), EntryId(3)], renamed.clone());
    assert_eq!(
        ids(&plan),
        [
            (Target::Existing { channel }, vec![0]),
            (renamed, vec![2, 1, 3])
        ]
    );

    let merged = plan.move_entries(
        &[EntryId(2), EntryId(1), EntryId(3)],
        Target::Existing { channel },
    );
    assert_eq!(
        ids(&merged),
        [(Target::Existing { channel }, vec![0, 2, 1, 3])]
    );
}

#[test]
fn a_metadata_only_item_receives_the_media_and_keeps_its_identity() {
    let fixture = Fixture::new();
    let id = fixture.catalog_item("Catalog title", VIDEO);
    let dir = fixture.item_dir(id);
    let before = fs::read(dir.join("item.json")).unwrap();
    let folder = fixture.sources();
    let stem = format!("Song [{VIDEO}]");
    let source = fixture.clip(&folder.join(format!("{stem}.mp4")), 300);
    info_json(&folder, &stem, VIDEO, (CHANNEL_A, "Channel A"));

    let plan = fixture.plan(&[&folder]);
    let planned = entry(&plan, &format!("{stem}.mp4"));
    assert_eq!(planned.verdict, Verdict::Attach { item: id });
    assert_eq!(
        target_of(&plan, &format!("{stem}.mp4")),
        Target::Existing {
            channel: fixture.channel
        }
    );
    let elsewhere = plan.clone().move_entries(&[planned.id], Target::Unassigned);
    assert_eq!(elsewhere, plan);

    let states = fixture.run(&Batch::new(plan).unwrap());
    assert_eq!(
        states.values().next().unwrap().last().unwrap(),
        &format!("Done({id:?})")
    );
    assert_eq!(fixture.item_count(), 1);
    assert_eq!(fixture.item_dir(id), dir);
    let (item, file) = fixture.item(id);
    assert_eq!(item.title, format!("{stem} from info"));
    assert_eq!(item.description.as_deref(), Some("Line one\nLine two"));
    assert_eq!(item.representative(), Some(item.versions()[0]));
    assert_eq!(item.imports[0].version, item.versions()[0].id);
    assert_eq!(fixture.packets(&file), fixture.packets(&source));
    assert_eq!(fs::read(dir.join("history/000001.json")).unwrap(), before);
    assert_eq!(
        attachments(&item),
        [("info.json".into(), AttachmentKind::Info)]
    );
}

#[test]
fn a_youtube_id_with_media_is_a_duplicate_and_repeats_in_a_plan_import_once() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let existing = done(fixture.import(
        &fixture.clip(&fixture.dir.path().join("old.mp4"), 200),
        Some(VIDEO),
    ));
    fixture.clip(&folder.join(format!("Again [{VIDEO}].mp4")), 300);
    fixture.clip(&folder.join(format!("Twice [{OTHER_VIDEO}].mp4")), 400);
    fs::create_dir(folder.join("again")).unwrap();
    fixture.clip(
        &folder.join(format!("again/Twice [{OTHER_VIDEO}].mkv")),
        500,
    );

    let plan = fixture.plan(&[&folder]);

    assert_eq!(
        entry(&plan, &format!("Again [{VIDEO}].mp4")).verdict,
        Verdict::Duplicate { item: existing }
    );
    let first = entry(&plan, &format!("Twice [{OTHER_VIDEO}].mp4"));
    let second = entry(&plan, &format!("Twice [{OTHER_VIDEO}].mkv"));
    let (first, second) = if first.verdict == Verdict::Ready {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(first.verdict, Verdict::Ready);
    assert_eq!(
        second.verdict,
        Verdict::DuplicateInBatch { first: first.id }
    );

    let ids: Vec<_> = plan.entries().map(|entry| entry.id).collect();
    let target = Target::Existing {
        channel: fixture.channel,
    };
    let batch = Batch::new(plan.move_entries(&ids, target)).unwrap();
    assert_eq!(batch.jobs().count(), 1);
    fixture.run(&batch);
    assert_eq!(fixture.item_count(), 2);
}

#[test]
fn rerunning_a_folder_imports_nothing_again() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    let stem = format!("Song [{VIDEO}]");
    fixture.clip(&folder.join(format!("{stem}.mp4")), 300);
    info_json(&folder, &stem, VIDEO, (CHANNEL_A, "Channel A"));
    fixture.clip(&folder.join("home video.mp4"), 400);
    let everything = |plan: ImportPlan| {
        let ids: Vec<_> = plan.entries().map(|entry| entry.id).collect();
        let target = Target::Existing {
            channel: fixture.channel,
        };
        Batch::new(plan.move_entries(&ids, target)).unwrap()
    };
    fixture.run(&everything(fixture.plan(&[&folder])));
    let items = fixture.items();
    assert_eq!(items.len(), 2);
    fs::copy(
        folder.join("home video.mp4"),
        fixture.dir.path().join("renamed copy.mp4"),
    )
    .unwrap();

    let again = fixture.plan(&[&folder]);
    for entry in again.entries() {
        assert!(
            matches!(entry.verdict, Verdict::AlreadyImported { item } if items.values().any(|id| *id == item)),
            "{entry:?}"
        );
    }
    assert_eq!(everything(again).jobs().count(), 0);

    let copy = fixture.dir.path().join("renamed copy.mp4");
    let plan = fixture.plan(&[&copy]);
    assert_eq!(plan.entries().next().unwrap().verdict, Verdict::Ready);
    let states = fixture.run(&everything(plan));
    let last = states.values().next().unwrap().last().unwrap();
    assert_eq!(
        last,
        &format!("Failed(AlreadyImported({:?}))", items["home video"])
    );
    assert_eq!(fixture.item_count(), 2);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn cancelling_a_batch_stops_the_running_entry_and_the_queued_ones() {
    let fixture = Fixture::new();
    let folder = fixture.sources();
    for (number, tone) in [(1, 300), (2, 400), (3, 500)] {
        fixture.clip(&folder.join(format!("{number}.mp4")), tone);
    }
    let everything = |plan: ImportPlan| {
        let ids: Vec<_> = plan.entries().map(|entry| entry.id).collect();
        let target = Target::Existing {
            channel: fixture.channel,
        };
        Batch::new(plan.move_entries(&ids, target)).unwrap()
    };

    let plan = fixture.plan(&[&folder]);
    let second = entry(&plan, "2.mp4").id;
    let batch = everything(plan);
    let (_, cancel) = batch.jobs().find(|(id, _)| *id == second).unwrap();
    cancel.cancel();
    let states = fixture.run(&batch);
    assert_eq!(states[&second], ["Queued", "Cancelled"]);
    assert_eq!(fixture.item_count(), 2);

    let batch = everything(fixture.plan(&[&folder.join("2.mp4")]));
    let mut more = everything(fixture.plan(&[&fixture.video()]));
    let states = fixture.run_with(&batch, |_, status| {
        if matches!(status, Status::Copying { .. }) {
            batch.cancel().cancel();
        }
    });
    assert_eq!(states.values().next().unwrap().last().unwrap(), "Cancelled");
    more.cancel().cancel();
    let states = fixture.run(&more);
    assert_eq!(states.values().next().unwrap(), &["Queued", "Cancelled"]);
    more = everything(fixture.plan(&[&fixture.sources().join("clip.mp4")]));
    fixture.run(&more);
    assert_eq!(fixture.item_count(), 3);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn an_imported_item_survives_reopening_the_archive() {
    let fixture = Fixture::new();
    let id = done(fixture.import(&fixture.video(), Some(VIDEO)));
    let root = fixture.archive.lock().unwrap().root().to_owned();
    let Fixture {
        dir,
        archive,
        workspace,
        importer,
        ..
    } = fixture;
    drop((archive, workspace, importer));

    let archive = Archive::open(root).unwrap();
    let entry = &archive.catalog().items[&id];
    assert_eq!(entry.record.source(), Some(&SourceId::youtube(VIDEO)));
    assert!(entry.missing.is_empty());
    assert!(archive.catalog().problems.is_empty());
    drop(archive);
    drop(dir);
}

#[test]
fn files_without_audio_or_video_are_unsupported() {
    let fixture = Fixture::new();
    let text = fixture.dir.path().join("notes.txt");
    fs::write(&text, "not media").unwrap();
    let subtitles = fixture.dir.path().join("captions.srt");
    fs::write(&subtitles, "1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();

    for source in [text, subtitles] {
        let error = failed(fixture.import(&source, None));
        assert!(matches!(error, ImportError::Unsupported(_)), "{error:?}");
    }
    assert!(matches!(
        failed(fixture.import(&fixture.dir.path().join("absent.mp4"), None)),
        ImportError::Source(..)
    ));
    assert_eq!(fixture.item_count(), 0);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn a_known_youtube_id_is_refused_before_copying() {
    let fixture = Fixture::new();
    let first = done(fixture.import(&fixture.video(), Some(VIDEO)));
    let cover = fixture.cover("cover.jpg", "red");

    let states = fixture.import_with(
        &fixture.request(
            &fixture.song(&fixture.dir.path().join("song.m4a"), &cover),
            Some(VIDEO),
        ),
        &Cancel::default(),
        |_| {},
    );

    assert_eq!(
        states,
        ["Probing", &format!("Failed(Duplicate({first:?}))")]
    );
    assert_eq!(fixture.item_count(), 1);
}

#[test]
fn a_youtube_id_saved_during_the_copy_is_refused_at_publication() {
    let fixture = Fixture::new();
    let cover = fixture.cover("cover.jpg", "red");
    let song = fixture.song(&fixture.dir.path().join("song.m4a"), &cover);
    let mut other = None;

    let states = fixture.import_with(
        &fixture.request(&fixture.video(), Some(VIDEO)),
        &Cancel::default(),
        |status| {
            if matches!(status, Status::Copying { .. }) && other.is_none() {
                other = Some(done(fixture.import(&song, Some(VIDEO))));
            }
        },
    );

    let other = other.unwrap();
    assert_eq!(
        states.last().unwrap(),
        &format!("Failed(Duplicate({other:?}))")
    );
    assert_eq!(fixture.item_count(), 1);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn malformed_youtube_ids_are_refused() {
    let fixture = Fixture::new();
    let source = fixture.video();
    for id in [
        "",
        "dQw4w9WgXc",
        "dQw4w9WgXcQQ",
        "dQw4w9WgXc!",
        "https://youtu",
    ] {
        let error = failed(fixture.import(&source, Some(id)));
        assert!(matches!(error, ImportError::InvalidYoutubeId(_)), "{id}");
    }
    assert_eq!(fixture.item_count(), 0);
}

#[test]
fn a_source_being_imported_cannot_be_imported_again() {
    let fixture = Fixture::new();
    let source = fixture.video();
    let same_file = source.parent().unwrap().join(".").join("clip.mp4");
    let mut second = None;

    let first = fixture.import_with(
        &fixture.request(&source, None),
        &Cancel::default(),
        |status| {
            if matches!(status, Status::Copying { .. }) && second.is_none() {
                second = Some(fixture.import(&same_file, None));
            }
        },
    );

    let error = failed(second.unwrap());
    assert!(
        matches!(error, ImportError::AlreadyImporting(_)),
        "{error:?}"
    );
    assert!(first.last().unwrap().starts_with("Done"));
}

#[test]
fn a_file_inside_the_archive_is_refused() {
    let fixture = Fixture::new();
    let root = fixture.archive.lock().unwrap().root().to_owned();
    let inside = root.join("clip.mp4");
    fs::copy(fixture.video(), &inside).unwrap();

    let error = failed(fixture.import(&inside, None));

    assert!(matches!(error, ImportError::InsideArchive(_)), "{error:?}");
    assert_eq!(fixture.item_count(), 0);
    let plan = fixture.plan(&[&inside]);
    assert_eq!(
        plan.entries().next().unwrap().verdict,
        Verdict::Unsupported {
            reason: Unsupported::InsideArchive
        }
    );
    let plan = fixture.plan(&[fixture.dir.path()]);
    assert!(plan.entries().all(|entry| !entry.media.starts_with(&root)));
}

#[test]
fn cancelling_during_the_copy_removes_only_the_partial_files() {
    let fixture = Fixture::new();
    let cover = fixture.cover("cover.jpg", "red");
    let source = fixture.song(&fixture.sources().join("song.m4a"), &cover);
    let original = fs::read(&source).unwrap();
    let cancel = Cancel::default();

    let states = fixture.import_with(&fixture.request(&source, None), &cancel, |status| {
        if matches!(status, Status::Copying { .. }) {
            cancel.cancel();
        }
    });

    assert_eq!(states.last().unwrap(), "Cancelled");
    assert!(!states.iter().any(|state| state == "Publishing"));
    assert_eq!(fixture.staged_files(), 0);
    assert_eq!(fixture.item_count(), 0);
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn a_cancelled_import_stops_before_copying() {
    let fixture = Fixture::new();
    let cancel = Cancel::default();
    cancel.cancel();

    let states = fixture.import_with(&fixture.request(&fixture.video(), None), &cancel, |_| {});

    assert_eq!(states, ["Probing", "Cancelled"]);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn a_missing_media_tool_is_an_error() {
    let empty = tempfile::tempdir().unwrap();
    let error = MediaTool::find(empty.path().as_os_str()).unwrap_err();
    assert!(
        matches!(error, ImportError::MissingTool("ffmpeg")),
        "{error:?}"
    );
}

#[test]
fn subtitle_cues_ignore_headers_settings_and_line_endings() {
    let vtt =
        "WEBVTT\nKind: captions\n\nNOTE x\n\n1\n00:01.000 --> 00:02.500 align:start\nHi\nthere\n";
    let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\nHi\r\nthere\r\n\r\n";
    assert_eq!(same::cues(vtt), same::cues(srt));
    assert!(same::cues(vtt).is_some());
    assert_ne!(same::cues(vtt), same::cues(&srt.replace("there", "where")));
    assert_eq!(same::cues("WEBVTT\n\n"), None);
    assert!(same::same_text("a  \r\nb\n\n", "\na\nb"));
    assert!(!same::same_text("a\nb", "a\n\nb"));
}

#[test]
fn retrying_attach_preserves_unlisted_files() {
    let fixture = Fixture::new();
    let id = fixture.catalog_item("Catalog", VIDEO);
    let dir = fixture.item_dir(id);
    fs::write(dir.join("info.json"), "old").unwrap();
    fs::write(dir.join("INFO-2.JSON"), "older").unwrap();
    let folder = fixture.sources();
    fixture.clip(&folder.join("clip.mp4"), 300);
    let info = info_json(&folder, "clip", VIDEO, (CHANNEL_A, "A"));
    let plan = fixture.plan(&[&folder]);
    assert_eq!(
        entry(&plan, "clip.mp4").verdict,
        Verdict::Attach { item: id }
    );
    fixture.run(&Batch::new(plan).unwrap());
    assert_eq!(fs::read(dir.join("info.json")).unwrap(), b"old");
    assert_eq!(fs::read(dir.join("INFO-2.JSON")).unwrap(), b"older");
    assert_eq!(
        fs::read(dir.join("info-3.json")).unwrap(),
        fs::read(info).unwrap()
    );
    assert_eq!(fixture.item(id).0.attachments()[0].file, "info-3.json");
}
