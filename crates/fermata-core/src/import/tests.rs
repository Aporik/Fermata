use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use tempfile::TempDir;

use super::*;
use crate::MediaKind;
use crate::archive::Channel;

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
        Self {
            importer: Importer::new(tool),
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            channel: channel.id(),
            dir,
        }
    }

    fn request(&self, source: &Path, youtube_id: Option<&str>) -> Request {
        Request {
            channel: self.channel,
            source: source.to_owned(),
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

    /// Writes a file with ffmpeg's generated test sources.
    fn media(&self, name: &str, args: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        let status = Command::new(&self.importer.tool.ffmpeg)
            .args(["-v", "error", "-y"])
            .args(args.split(' '))
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg could not write {name}");
        path
    }

    /// One second of video with sound.
    fn video(&self) -> PathBuf {
        self.media(
            "clip.mp4",
            "-f lavfi -i testsrc=duration=1:size=64x48:rate=10 -f lavfi -i sine=duration=1 \
             -c:v mpeg4 -c:a aac -shortest",
        )
    }

    /// One second of sound with cover art, which ffprobe lists as a video stream.
    fn song(&self) -> PathBuf {
        self.media(
            "song.m4a",
            "-f lavfi -i sine=duration=1 -f lavfi -i color=c=red:size=16x16:duration=1 \
             -map 0 -map 1 -frames:v 1 -c:a aac -c:v png -disposition:v attached_pic",
        )
    }

    fn item(&self, id: ItemId) -> (Item, PathBuf) {
        let archive = self.archive.lock().unwrap();
        let entry = &archive.catalog().items[&id];
        let version = entry.record.versions()[0];
        let file = archive.root().join(&entry.folder).join(version.file_name());
        (entry.record.clone(), file)
    }

    fn item_count(&self) -> usize {
        self.archive.lock().unwrap().catalog().items.len()
    }

    fn staged_files(&self) -> usize {
        let staging = self.archive.lock().unwrap().root().join("staging");
        fs::read_dir(staging).map_or(0, Iterator::count)
    }

    /// Hashes of the packets in each audio and video stream, without the container.
    fn packets(&self, path: &Path) -> Vec<String> {
        let output = Command::new(&self.importer.tool.ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:V?", "-map", "0:a?", "-c", "copy"])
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
    assert_eq!(item.representative(), Some(item.versions()[0].id));
    assert_eq!(file.extension(), Some(OsStr::new("mkv")));
    assert_eq!(fixture.packets(&file), fixture.packets(&source));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fixture.staged_files(), 0);
}

#[test]
fn audio_with_cover_art_becomes_matroska_audio() {
    let fixture = Fixture::new();
    let source = fixture.song();

    let (item, file) = fixture.item(done(fixture.import(&source, None)));

    assert_eq!(item.title, "song");
    assert_eq!(item.versions()[0].kind, MediaKind::Audio);
    assert_eq!(file.extension(), Some(OsStr::new("mka")));
    assert_eq!(fixture.packets(&file), fixture.packets(&source));
}

#[test]
fn an_imported_item_survives_reopening_the_archive() {
    let fixture = Fixture::new();
    let id = done(fixture.import(&fixture.video(), Some("dQw4w9WgXcQ")));
    let root = fixture.archive.lock().unwrap().root().to_owned();
    let Fixture { dir, archive, .. } = fixture;
    drop(archive);

    let archive = Archive::open(root).unwrap();
    let entry = &archive.catalog().items[&id];
    assert_eq!(
        entry.record.source(),
        Some(&SourceId::youtube("dQw4w9WgXcQ"))
    );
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
    let first = done(fixture.import(&fixture.video(), Some("dQw4w9WgXcQ")));

    let states = fixture.import_with(
        &fixture.request(&fixture.song(), Some("dQw4w9WgXcQ")),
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
    let song = fixture.song();
    let mut other = None;

    let states = fixture.import_with(
        &fixture.request(&fixture.video(), Some("dQw4w9WgXcQ")),
        &Cancel::default(),
        |status| {
            if matches!(status, Status::Copying { .. }) && other.is_none() {
                other = Some(done(fixture.import(&song, Some("dQw4w9WgXcQ"))));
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
    assert!(matches!(fixture.import(&source, None), Status::Done(_)));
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
}

#[test]
fn cancelling_during_the_copy_removes_only_the_partial_file() {
    let fixture = Fixture::new();
    let source = fixture.video();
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
