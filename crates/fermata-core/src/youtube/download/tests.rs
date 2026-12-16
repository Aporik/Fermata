use std::sync::Mutex;

use tempfile::TempDir;

use super::*;
use crate::archive::{Channel, Item, SourceId};

/// Stands in for yt-dlp. The URL names the scenario, and files go to `--paths`.
const FAKE: &str = r#"
const args = Deno.args;
const value = (flag) => args[args.indexOf(flag) + 1];
const work = value("--paths");
const format = value("--format");
const write = (name, data) => Deno.writeTextFileSync(`${work}/${name}`, data);
// Signed URLs carry the address that requested them. 203.0.113.0/24 is reserved for examples.
const signed = "https://rr1---sn-example.googlevideo.com/videoplayback?expire=1700003600&ip=203.0.113.7&sig=AB";
const info = (formats, protocol = "https+https") => write("media.info.json", JSON.stringify({
  id: "aaaaaaaaaaa", extractor_key: "Youtube", title: "Saved title", description: "Saved text",
  timestamp: 1700000000, duration: 30, height: 1080, protocol, formats, url: signed,
  thumbnail: "https://i.ytimg.com/vi/aaaaaaaaaaa/maxresdefault.webp",
  webpage_url: "https://www.youtube.com/watch?v=aaaaaaaaaaa",
  requested_formats: [{ format_id: "137", url: signed, fragments: [{ url: signed }] }],
  subtitles: { en: [{ ext: "srv3", url: `https://www.youtube.com/api/timedtext?v=aaaaaaaaaaa&ip=203.0.113.7&expire=1700003600` }] },
}));
const progress = (vcodec, acodec) =>
  console.log(`fermata-progress downloading 512 1024 NA ${vcodec} ${acodec} https`);
const hold = () => setInterval(() => {}, 1000);
const save = () => {
  info([]);
  write("media.webp", "thumbnail");
  write("media.en.srv3", "<timedtext/>");
  write("media.ja.srv3", "");
  write("media.live_chat.json", "{}\n");
  progress("avc1", "none");
  progress("none", "opus");
  console.log("fermata-postprocess started Merger");
  write(`media.${value("--remux-video")}`, format);
  write("media.f137.mp4.part", "leftover");
  console.log("fermata-done 137+251");
};

switch (args[args.length - 1]) {
  case "save":
    save();
    break;
  case "hold": {
    // Stands in for the copy that yt-dlp's Windows build unpacks, and tells the test where.
    const temp = Deno.env.get("TMP") ?? Deno.env.get("TMPDIR");
    Deno.mkdirSync(`${temp}/_MEIfake`);
    Deno.writeTextFileSync(new URL("temp.txt", import.meta.url), temp);
    info([]);
    write("media.f137.mp4.part", "partial");
    progress("avc1", "none");
    hold();
    break;
  }
  case "private":
    console.error("ERROR: [youtube] aaaaaaaaaaa: Private video. Sign in if you've been granted access");
    Deno.exit(1);
  case "bot":
    console.error("ERROR: [youtube] aaaaaaaaaaa: Sign in to confirm you’re not a bot");
    hold();
    break;
  case "throttled":
    console.error("WARNING: Unable to download video subtitles for 'en': HTTP Error 429: Too Many Requests");
    save();
    break;
  case "filter":
    console.log("[download] Stream does not pass filter (live_status!=is_live), skipping ..");
    break;
  case "merge":
    if (format.includes("m3u8")) {
      // The retry starts without the first attempt's files.
      if ([...Deno.readDirSync(work)].some((entry) => entry.name.startsWith("media."))) Deno.exit(1);
      save();
    } else {
      info([
        { protocol: "m3u8_native", vcodec: "vp9", acodec: "none", height: 1080 },
        { protocol: "https", vcodec: "avc1", acodec: "none", height: 1080 },
        { protocol: "https", vcodec: "none", acodec: "opus" },
      ], "m3u8_native+https");
      write("media.f614.mp4", "unmerged");
      console.error("ERROR: Postprocessing: Conversion failed!");
      Deno.exit(1);
    }
    break;
}
"#;

struct Fixture {
    downloader: Downloader,
    /// The fake replaces it, so it only needs to exist.
    yt_dlp: PathBuf,
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
    item: ItemId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        let item = Item::new("Listed title", Some(SourceId::youtube("aaaaaaaaaaa")));
        let _ = archive
            .create_item(channel.id(), &item, None, &[], &mut workspace)
            .unwrap();
        let fake = dir.path().join("fake-yt-dlp.js");
        fs::write(&fake, FAKE).unwrap();
        let mut downloader =
            Downloader::in_folder(&crate::test_tools(), &dir.path().join("temp")).unwrap();
        downloader.programs.fake = Some(fake);
        Self {
            downloader,
            yt_dlp: bundled_yt_dlp(&crate::test_tools()).unwrap(),
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            item: item.id(),
            dir,
        }
    }

    fn save(&mut self, scenario: &str, quality: Quality, cancel: &Cancel) -> Vec<String> {
        self.downloader.url = Some(scenario.to_owned());
        let mut states = Vec::new();
        self.downloader.run(
            &self.yt_dlp,
            &self.archive,
            &self.workspace,
            self.item,
            quality,
            cancel,
            |status| {
                if matches!(status, Status::Downloading { .. }) && scenario == "hold" {
                    cancel.cancel();
                }
                states.push(format!("{status:?}"));
            },
        );
        states
    }

    fn record(&self) -> Item {
        lock(&self.archive).catalog().items[&self.item]
            .record
            .clone()
    }

    fn item_dir(&self) -> PathBuf {
        let archive = lock(&self.archive);
        archive
            .root()
            .join(&archive.catalog().items[&self.item].folder)
    }

    /// Everything a save left in `staging`.
    fn staging(&self) -> Vec<String> {
        let staging = lock(&self.archive).root().join("staging");
        fs::read_dir(staging).map_or_else(
            |_| Vec::new(),
            |entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            },
        )
    }
}

#[test]
fn a_height_limit_applies_to_the_shorter_side() {
    assert_eq!(Quality::Best.selector(true), "bv*+ba/b");
    assert_eq!(Quality::Audio.selector(true), "ba");
    assert_eq!(
        Quality::Height(720).selector(true),
        "bv*[aspect_ratio>=1][height<=720]+ba/bv*[aspect_ratio<1][width<=720]+ba/\
         b[aspect_ratio>=1][height<=720]/b[aspect_ratio<1][width<=720]"
    );
    assert_eq!(
        Quality::Best.selector(false),
        "bv*[protocol!*=m3u8]+ba[protocol!*=m3u8]/b[protocol!*=m3u8]"
    );
}

#[test]
fn a_save_adds_a_version_its_download_and_new_sidecars() {
    let mut fixture = Fixture::new();
    let states = fixture.save("save", Quality::Best, &Cancel::default());
    assert_eq!(states.first().map(String::as_str), Some("Preparing"));
    assert!(
        states.iter().any(|state| state == "Processing"),
        "{states:?}"
    );
    assert_eq!(
        states.last(),
        Some(&format!("{:?}", Status::Done(fixture.item))),
        "{states:?}"
    );

    let item = fixture.record();
    let dir = fixture.item_dir();
    assert_eq!(item.title, "Saved title");
    assert_eq!(item.description.as_deref(), Some("Saved text"));
    assert_eq!(item.duration, Some(30));
    let [version] = item.versions() else {
        panic!("{:?}", item.versions());
    };
    let [download] = item.downloads() else {
        panic!("{:?}", item.downloads());
    };
    assert_eq!(download.version, version.id);
    assert_eq!(download.formats, "137+251");
    let media = fs::read(dir.join(version.file_name())).unwrap();
    assert_eq!(media, b"bv*+ba/b");
    assert_eq!(download.size, 8);
    assert_eq!(
        download.sha256,
        same::sha256(&dir.join(version.file_name()), None)
            .unwrap()
            .unwrap()
    );
    // An empty caption track is left out.
    let files: Vec<_> = item.attachments().iter().map(|a| a.file.as_str()).collect();
    assert_eq!(
        files,
        [
            "subtitles.en.srv3",
            "info.json",
            "live_chat.json",
            "thumbnail.webp"
        ]
    );
    assert_eq!(fixture.staging(), Vec::<String>::new());
    // info.json keeps no signed URL or the address that requested it.
    let info = fs::read_to_string(dir.join("info.json")).unwrap();
    assert!(!info.contains("203.0.113.7"), "{info}");
    assert!(!info.contains("googlevideo"), "{info}");
    let info: serde_json::Value = serde_json::from_str(&info).unwrap();
    assert_eq!(
        info["webpage_url"],
        "https://www.youtube.com/watch?v=aaaaaaaaaaa"
    );
    assert_eq!(info["requested_formats"][0]["format_id"], "137");
    assert_eq!(info["subtitles"]["en"][0]["ext"], "srv3");

    // Audio only adds a second version. Sidecars with the same bytes are not added again.
    let states = fixture.save("save", Quality::Audio, &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
    let item = fixture.record();
    assert_eq!(item.versions().len(), 2);
    assert_eq!(item.versions()[1].kind, MediaKind::Audio);
    assert_eq!(item.downloads().len(), 2);
    assert_eq!(item.attachments().len(), 4);
    assert_eq!(fixture.staging(), Vec::<String>::new());
}

#[test]
fn cancelling_stops_yt_dlp_and_removes_its_files() {
    let mut fixture = Fixture::new();
    let before = fixture.record();
    let states = fixture.save("hold", Quality::Best, &Cancel::default());
    assert_eq!(states.last().map(String::as_str), Some("Cancelled"));
    assert_eq!(fixture.record(), before);
    assert_eq!(fixture.staging(), Vec::<String>::new());
    let temp = PathBuf::from(fs::read_to_string(fixture.dir.path().join("temp.txt")).unwrap());
    assert_eq!(
        temp.parent(),
        Some(fixture.dir.path().join("temp").as_path())
    );
    assert!(!temp.exists(), "{}", temp.display());
}

#[test]
fn a_limited_caption_does_not_stop_the_save() {
    let mut fixture = Fixture::new();
    let states = fixture.save("throttled", Quality::Best, &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
}

#[test]
fn failures_keep_the_item_and_earlier_versions() {
    let mut fixture = Fixture::new();
    fixture.save("save", Quality::Best, &Cancel::default());
    let saved = fixture.record();
    for (scenario, failure) in [
        ("private", Failure::Unavailable),
        ("bot", Failure::Limited),
        ("filter", Failure::NotReady),
    ] {
        fixture.downloader.url = Some(scenario.to_owned());
        let status = fixture.downloader.run(
            &fixture.yt_dlp,
            &fixture.archive,
            &fixture.workspace,
            fixture.item,
            Quality::Best,
            &Cancel::default(),
            |_| {},
        );
        assert!(
            matches!(&status, Status::Failed(DownloadError::YtDlp { failure: found, .. }) if *found == failure),
            "{scenario}: {status:?}"
        );
        assert_eq!(fixture.record(), saved, "{scenario}");
        assert_eq!(fixture.staging(), Vec::<String>::new(), "{scenario}");
    }
}

#[test]
fn a_failed_merge_retries_once_without_hls() {
    let mut fixture = Fixture::new();
    let states = fixture.save("merge", Quality::Height(1080), &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
    let preparing = states.iter().filter(|state| *state == "Preparing").count();
    assert_eq!(preparing, 2, "{states:?}");
    let item = fixture.record();
    let media = fs::read_to_string(fixture.item_dir().join(item.versions()[0].file_name()));
    assert_eq!(media.unwrap(), Quality::Height(1080).selector(false));
}

#[test]
fn the_version_is_what_yt_dlp_prints() {
    let dir = tempfile::tempdir().unwrap();
    let version = yt_dlp_version(&bundled_yt_dlp(&crate::test_tools()).unwrap(), dir.path());
    let version = version.unwrap();
    assert!(
        version.split('.').all(|part| part.parse::<u32>().is_ok()),
        "{version}"
    );
}

#[test]
fn one_item_saves_once_at_a_time() {
    let fixture = Fixture::new();
    let _claim = fixture.downloader.claim(fixture.item).unwrap();
    let status = fixture.downloader.run(
        &fixture.yt_dlp,
        &fixture.archive,
        &fixture.workspace,
        fixture.item,
        Quality::Best,
        &Cancel::default(),
        |_| {},
    );
    assert!(matches!(
        status,
        Status::Failed(DownloadError::AlreadySaving(_))
    ));
}
