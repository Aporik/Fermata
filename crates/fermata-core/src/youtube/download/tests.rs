mod remote;

use std::sync::{Arc, Mutex};

use jiff::SignedDuration;
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::archive::{Channel, ChatMode, ChatSource, ChatView, Item, SourceId};
use crate::queue::{self, Purpose};
use crate::youtube::Backoff;
use crate::youtube::account::{Jar, SignedOut};
use crate::youtube::chat::tests::{
    Fake, members_only_page, no_pace, not_a_member_page, public_replay, watch_page,
};

/// Stands in for yt-dlp. The URL names the scenario, and files go to `--paths`.
const FAKE: &str = r#"
const args = Deno.args;
const value = (flag) => args[args.indexOf(flag) + 1];
const work = value("--paths");
const format = value("--format");
const write = (name, data) => Deno.writeTextFileSync(`${work}/${name}`, data);
// Signed URLs carry the address that requested them. 203.0.113.0/24 is reserved for examples.
const signed = "https://rr1---sn-example.googlevideo.com/videoplayback?expire=1700003600&ip=203.0.113.7&sig=AB";
const scenario = args[args.length - 1];
// yt-dlp lists a broadcast's chat replay as `live_chat` subtitles.
const chat = scenario === "broadcast"
  ? { live_chat: [{ ext: "json", url: "https://www.youtube.com/watch?v=aaaaaaaaaaa" }] }
  : {};
const aired = scenario === "broadcast" ? { live_status: "was_live", release_timestamp: 1700000600 } : {};
const info = (formats, protocol = "https+https") => write("media.info.json", JSON.stringify({
  ...aired,
  id: "aaaaaaaaaaa", extractor_key: "Youtube", title: "Saved title", description: "Saved text",
  timestamp: 1700000000, duration: 30, height: 1080, protocol, formats, url: signed,
  thumbnail: "https://i.ytimg.com/vi/aaaaaaaaaaa/maxresdefault.webp",
  webpage_url: "https://www.youtube.com/watch?v=aaaaaaaaaaa",
  requested_formats: [{ format_id: "137", url: signed, fragments: [{ url: signed }] }],
  subtitles: { en: [{ ext: "srv3", url: `https://www.youtube.com/api/timedtext?v=aaaaaaaaaaa&ip=203.0.113.7&expire=1700003600` }], ...chat },
  automatic_captions: scenario.startsWith("auto") || scenario === "throttled" ? {
    ja: [{ url: signed + "&tlang=ja" }], live_chat: [{ url: signed }],
    "en-orig": [{ ext: "srv3", url: signed + "&kind=asr&lang=en" }],
  } : {},
  scenario,
}));
const progress = (vcodec, acodec) =>
  console.log(`fermata-progress downloading 512 1024 NA ${vcodec} ${acodec}`);
const hold = () => setInterval(() => {}, 1000);
const skip = args.includes("--skip-download");
const save = (captions = true) => {
  if (args.includes("--write-thumbnail")) {
    if (scenario === "no-thumbnail" && !skip)
      console.error("WARNING: Unable to download video thumbnail 44: HTTP Error 404: Not Found");
    // The streamer changes it after the save.
    else write("media.webp", skip ? "changed thumbnail" : "thumbnail");
  }
  if (captions) write("media.en.srv3", "<timedtext/>");
  write("media.ja.srv3", "");
  // Top chat, which a save must not ask for.
  if (!value("--sub-langs").split(",").includes("-live_chat")) write("media.live_chat.json", "{}\n");
  if (args.includes("--write-info-json")) info([]);
  if (skip) return;
  // yt-dlp knows both sizes only of formats that it merges.
  if (format.includes("+") && args.some((arg) => arg.startsWith("before_dl:fermata-sizes ")))
    console.log("fermata-sizes 1024 1024");
  progress("avc1", "none");
  progress("none", "opus");
  console.log("fermata-postprocess started Merger");
  write(`media.${value("--remux-video")}`, format);
  write("media.f137.mp4.part", "leftover");
  console.log("fermata-done 137+251");
};

// Records whether each run got cookies, and which value its file held.
const cookies = args.includes("--cookies") ? Deno.readTextFileSync(value("--cookies")) : null;
Deno.writeTextFileSync(new URL("runs.txt", import.meta.url),
  `${cookies === null ? (args.includes("--no-cookies") ? "anonymous" : "missing") : cookies.match(/LOGIN_INFO\t(\w+)/)?.[1]}${
    args.includes("youtube:data_sync_id=brand||user") ? " as brand" : ""}\n`,
  { append: true });
// yt-dlp writes rotated cookies back into the file it was given.
if (cookies !== null) Deno.writeTextFileSync(value("--cookies"), "rotated\n");

if (args.includes("--load-info-json")) {
  const source = JSON.parse(Deno.readTextFileSync(value("--load-info-json")));
  if (!skip || !args.includes("--write-auto-subs") || args.includes("--write-subs")
      || args.includes("--write-thumbnail") || args.includes("--write-info-json") || args.includes("--")
      || value("--sub-langs") !== "en-orig" || value("--sub-format") !== "srv3/best"
      || value("--sleep-subtitles") !== "3" || value("--output") !== "automatic.%(ext)s"
      || !source.automatic_captions["en-orig"][0].url.includes("kind=asr")) Deno.exit(1);
  if (source.scenario === "auto-limit") {
    // A bot check or limit on stderr ends the run at once.
    console.error("ERROR: Unable to download video subtitles for 'en-orig': HTTP Error 429: Too Many Requests");
    hold();
  } else if (source.scenario === "auto-warned") {
    // `--ignore-errors` leaves the track out with a warning.
    console.error("WARNING: Unable to download video subtitles for 'en-orig': HTTP Error 429: Too Many Requests");
  } else {
    progress("NA", "NA");
    write("automatic.en-orig.srv3", source.scenario === "auto-empty" ? "" : "<timedtext>auto</timedtext>");
  }
} else switch (scenario) {
  case "auto":
  case "auto-empty":
  case "auto-limit":
  case "auto-warned":
    save();
    break;
  case "temporary-audio":
    if (format !== "ba" || !args.includes("--match-filters") || args.includes("--write-subs")
        || args.includes("--write-thumbnail") || args.includes("--write-info-json")) Deno.exit(1);
    write("media.mka", "audio");
    console.log("fermata-done audio");
    break;
  case "members":
    if (cookies?.includes("fresh")) {
      save();
    } else {
      if (cookies !== null) {
        console.error("WARNING: [youtube] The provided YouTube account cookies are no longer valid.");
      }
      console.error("ERROR: [youtube] aaaaaaaaaaa: Join this channel to get access to members-only content");
      Deno.exit(1);
    }
    break;
  case "save":
  case "no-thumbnail":
  case "broadcast":
    save();
    break;
  case "copy":
    // A real file, which the test puts beside this one.
    save();
    Deno.copyFileSync(new URL("source.mkv", import.meta.url), `${work}/media.${value("--remux-video")}`);
    break;
  case "late":
    // A real file that starts 100 seconds into its clock, which the test puts beside this one.
    save();
    Deno.copyFileSync(new URL("late.mkv", import.meta.url), `${work}/media.${value("--remux-video")}`);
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
    // The caption comes through when only the attachments are saved again.
    if (!skip)
      console.error("WARNING: Unable to download video subtitles for 'en': HTTP Error 429: Too Many Requests");
    save(skip);
    break;
  case "caption-error":
    // Retries ran out on a caption. yt-dlp goes on to the media, then exits with 1.
    if (skip) {
      save();
      break;
    }
    console.error("ERROR: Unable to download video subtitles for 'en': HTTP Error 503: Service Unavailable");
    save(false);
    Deno.exit(1);
  case "thumbnail":
    // yt-dlp falls back to a smaller thumbnail after the first one fails.
    console.error("WARNING: Unable to download video thumbnail 44: HTTP Error 404: Not Found");
    save();
    break;
  case "filter":
    console.log("[download] Stream does not pass filter (live_status!=is_live), skipping ..");
    break;
  case "live":
  case "premiere":
  case "processing": {
    // yt-dlp prints this before the filter skips the video, so it needs no request of its own.
    const [status, type] = {
      live: ["is_live", "livestream"], premiere: ["is_live", "video"], processing: ["post_live", "livestream"],
    }[scenario];
    const print = args.find((arg) => arg.startsWith("pre_process:"))?.slice("pre_process:".length);
    if (print) console.log(print.replace("%(live_status)s", status).replace("%(media_type)s", type));
    console.log("[download] Stream does not pass filter (live_status!=is_live), skipping ..");
    break;
  }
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

pub(super) struct Fixture {
    downloader: Downloader,
    /// The fake replaces it, so it only needs to exist.
    yt_dlp: PathBuf,
    pub(super) archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
    item: ItemId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    pub(super) dir: TempDir,
}

impl Fixture {
    pub(super) fn new() -> Self {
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
        let mut downloader = Downloader::in_folder(
            &crate::test_tools(),
            &dir.path().join("temp"),
            &dir.path().join("chat"),
        );
        downloader.programs.as_mut().unwrap().fake = Some(fake);
        Self {
            downloader,
            yt_dlp: bundled_yt_dlp(&crate::test_tools()).unwrap(),
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            item: item.id(),
            dir,
        }
    }

    pub(super) fn save(&mut self, scenario: &str, job: Job, cancel: &Cancel) -> Vec<String> {
        self.downloader.url = Some(scenario.to_owned());
        let mut states = Vec::new();
        self.downloader.run(
            &self.archive,
            &self.workspace,
            &SignedOut,
            self.item,
            job,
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

    pub(super) fn media(&self, quality: Quality) -> Job {
        Job::Media {
            yt_dlp: self.yt_dlp.clone(),
            quality,
        }
    }

    /// Answers chat requests from `fake` without waiting between them.
    fn chat(&mut self, fake: Fake) -> Arc<Fake> {
        let fake = Arc::new(fake);
        self.downloader.chat = fake.clone();
        self.downloader.pace = no_pace();
        fake
    }

    pub(super) fn record(&self) -> Item {
        lock(&self.archive).catalog().items[&self.item]
            .record
            .clone()
    }

    pub(super) fn item_dir(&self) -> PathBuf {
        let archive = lock(&self.archive);
        archive
            .root()
            .join(&archive.catalog().items[&self.item].folder)
    }

    /// Runs a chat job, reporting each state to `report`.
    fn save_chat(&self, cancel: &Cancel, report: impl FnMut(&Status)) -> Status {
        self.downloader.run(
            &self.archive,
            &self.workspace,
            &SignedOut,
            self.item,
            Job::Chat,
            cancel,
            report,
        )
    }

    /// The files that chat fetches keep outside the Archive, sorted.
    fn spool(&self) -> Vec<String> {
        let mut files: Vec<_> = fs::read_dir(self.dir.path().join("chat")).map_or_else(
            |_| Vec::new(),
            |entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            },
        );
        files.sort();
        files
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
    let states = fixture.save("save", fixture.media(Quality::Best), &Cancel::default());
    assert_eq!(states.first().map(String::as_str), Some("Preparing"));
    assert!(
        states.iter().any(|state| state == "Processing"),
        "{states:?}"
    );
    let first = states.iter().find(|state| state.starts_with("Downloading"));
    assert_eq!(
        first.map(String::as_str),
        Some("Downloading { part: Video, received: 512, size: Some(2048) }")
    );
    assert!(
        !states.iter().any(|state| state.contains("part: Audio")),
        "{states:?}"
    );
    assert_eq!(
        states.last(),
        Some(&format!(
            "{:?}",
            Status::Done {
                item: fixture.item,
                saved: Saved {
                    uncaptioned: true,
                    ..Saved::default()
                },
            }
        )),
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
    assert_eq!(files, ["subtitles.en.srv3", "info.json", "thumbnail.webp"]);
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
    let states = fixture.save("save", fixture.media(Quality::Audio), &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
    let item = fixture.record();
    assert_eq!(item.versions().len(), 2);
    assert_eq!(item.versions()[1].kind, MediaKind::Audio);
    assert_eq!(item.downloads().len(), 2);
    assert_eq!(item.attachments().len(), 3);
    assert_eq!(fixture.staging(), Vec::<String>::new());
}

#[test]
fn cancelling_stops_yt_dlp_and_removes_its_files() {
    let mut fixture = Fixture::new();
    let before = fixture.record();
    let states = fixture.save("hold", fixture.media(Quality::Best), &Cancel::default());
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
fn a_missed_caption_does_not_stop_the_save_and_retries_without_the_media() {
    let files = |item: &Item| -> Vec<String> {
        let mut files: Vec<_> = item.attachments().iter().map(|a| a.file.clone()).collect();
        files.sort();
        files
    };
    for scenario in ["throttled", "caption-error"] {
        let mut fixture = Fixture::new();
        let states = fixture.save(scenario, fixture.media(Quality::Best), &Cancel::default());
        let last = states.last().unwrap();
        assert!(last.starts_with("Done"), "{scenario}: {states:?}");
        assert!(
            last.contains("Unable to download video subtitles"),
            "{scenario}: {last}"
        );
        let saved = fixture.record();
        assert_eq!(fixture.runs(), 1, "no further request after a 429");
        assert!(!files(&saved).contains(&"subtitles.en.srv3".to_owned()));

        let job = Job::Attachments {
            yt_dlp: fixture.yt_dlp.clone(),
        };
        let states = fixture.save(scenario, job, &Cancel::default());
        let last = states.last().unwrap();
        let item = fixture.record();
        assert_eq!(item.versions(), saved.versions());
        assert_eq!(item.downloads(), saved.downloads());
        let mut expected = files(&saved);
        expected.push("subtitles.en.srv3".into());
        if scenario == "throttled" {
            expected.push("automatic_captions.en.srv3".into());
            assert_eq!(fixture.runs(), 3);
        }
        expected.sort();
        assert_eq!(files(&item), expected, "{scenario}");
        assert_eq!(fixture.staging(), Vec::<String>::new());
        assert!(last.contains("missed: None"), "{scenario}: {states:?}");
    }
}

impl Fixture {
    fn runs(&self) -> usize {
        fs::read_to_string(self.dir.path().join("runs.txt"))
            .unwrap()
            .lines()
            .count()
    }
}

#[test]
fn original_automatic_captions_stay_separate_and_retries_keep_one_copy() {
    let mut f = Fixture::new();
    let states = f.save("auto", f.media(Quality::Best), &Cancel::default());
    assert!(
        states.last().unwrap().contains("missed: None"),
        "{states:?}"
    );
    // Captions that follow the media never look like a part that starts over.
    assert!(
        !states.iter().any(|state| state.contains("Captions")),
        "{states:?}"
    );
    assert_eq!(f.runs(), 2);
    let item = f.record();
    let file = "automatic_captions.en.srv3";
    assert!(kinds(&item).contains(&(file.into(), AttachmentKind::AutomaticCaptions("en".into()))));
    assert_eq!(
        fs::read(f.item_dir().join(file)).unwrap(),
        b"<timedtext>auto</timedtext>"
    );
    assert_eq!(
        fs::read(f.item_dir().join("subtitles.en.srv3")).unwrap(),
        b"<timedtext/>"
    );
    let job = Job::Attachments {
        yt_dlp: f.yt_dlp.clone(),
    };
    let states = f.save("auto", job, &Cancel::default());
    assert!(
        states.last().unwrap().contains("missed: None"),
        "{states:?}"
    );
    assert_eq!(f.runs(), 4);
    assert_eq!(kinds(&f.record()), kinds(&item));
    assert!(f.staging().is_empty());
}

#[test]
fn absent_empty_and_limited_automatic_tracks_keep_the_media_and_publisher_track() {
    for (scenario, runs) in [
        ("save", 1),
        ("auto-empty", 2),
        ("auto-limit", 2),
        ("auto-warned", 2),
    ] {
        let mut f = Fixture::new();
        let states = f.save(scenario, f.media(Quality::Best), &Cancel::default());
        let last = states.last().unwrap();
        assert!(last.starts_with("Done"), "{states:?}");
        let missed = matches!(scenario, "auto-limit" | "auto-warned");
        assert_eq!(last.contains("HTTP Error 429"), missed, "{states:?}");
        assert_eq!(f.runs(), runs);
        let saved = f.record();
        assert_eq!(saved.versions().len(), 1);
        assert!(f.item_dir().join("subtitles.en.srv3").is_file());
        assert!(!f.item_dir().join("automatic_captions.en.srv3").exists());
        assert!(f.staging().is_empty());
        if missed {
            // The retry keeps the publisher track it already has and misses the automatic one
            // again, without adding its own info.json.
            let job = Job::Attachments {
                yt_dlp: f.yt_dlp.clone(),
            };
            let states = f.save(scenario, job, &Cancel::default());
            let last = states.last().unwrap();
            assert!(last.contains("MissingAttachments"), "{states:?}");
            assert_eq!(f.runs(), 4);
            assert_eq!(kinds(&f.record()), kinds(&saved));
            assert!(f.staging().is_empty());
        }
    }
}

#[test]
fn never_guess_the_language_or_pass_a_pattern_to_yt_dlp() {
    let track = |key: &str, url: &str| {
        let info = json!({"language": "ja", "automatic_captions": {key: [{"url": url}]}});
        info::original(&serde_json::to_vec(&info).unwrap())
    };
    for key in ["ja", "live_chat", ".*-orig", "all,en-orig", "-ja-orig"] {
        assert_eq!(track(key, "test"), None);
    }
    assert_eq!(track("ja-orig", "test?lang=en&tlang=ja"), None);
    assert_eq!(
        track("zh-Hans-orig", "test?lang=zh-Hans").as_deref(),
        Some("zh-Hans-orig")
    );
}

#[test]
fn a_dubbed_broadcast_keeps_the_captions_of_its_spoken_language() {
    // YouTube also captions each dub, and yt-dlp lists all of them as originals.
    let track = |language: serde_json::Value| {
        let info = json!({"language": language, "automatic_captions": {
            "en-orig": [{"url": "test?lang=en"}],
            "ja-orig": [{"url": "test?lang=ja"}],
            "und-orig": [{"url": "test?lang=und"}],
        }});
        info::original(&serde_json::to_vec(&info).unwrap())
    };
    for (language, key) in [
        (json!("ja"), "ja-orig"),
        (json!("ja-JP"), "ja-orig"),
        (json!("en-US"), "en-orig"),
        (json!("ko"), "en-orig"),
        (json!(null), "en-orig"),
        (json!("und"), "en-orig"),
    ] {
        assert_eq!(track(language).as_deref(), Some(key));
    }
}

#[test]
fn a_thumbnail_that_fell_back_to_a_smaller_one_is_not_missed() {
    let mut fixture = Fixture::new();
    let states = fixture.save(
        "thumbnail",
        fixture.media(Quality::Best),
        &Cancel::default(),
    );
    let last = states.last().unwrap();
    assert!(last.contains("missed: None"), "{states:?}");
}

#[test]
fn a_download_or_a_vod_says_when_youtube_lists_no_automatic_captions() {
    for (scenario, stage, uncaptioned) in [
        ("save", None, true),
        ("auto", None, false),
        // A track that it lists and misses retries instead.
        ("auto-warned", None, false),
        ("save", Some(Stage::Vod), true),
        ("auto", Some(Stage::Vod), false),
        ("save", Some(Stage::PostLive), false),
    ] {
        let mut fixture = Fixture::new();
        let quality = Quality::Best;
        let job = match stage {
            None => fixture.media(quality),
            Some(stage) => {
                let _ = lock(&fixture.archive)
                    .update_item(
                        fixture.item,
                        None,
                        &[],
                        &mut lock(&fixture.workspace),
                        |item| item.live = Some(archive::Live::Provisional),
                    )
                    .unwrap();
                Job::Live {
                    yt_dlp: fixture.yt_dlp.clone(),
                    quality,
                    stage,
                }
            }
        };
        let states = fixture.save(scenario, job, &Cancel::default());
        let last = states.last().unwrap();
        assert!(
            last.contains(&format!("uncaptioned: {uncaptioned}")),
            "{scenario} {stage:?}: {last}"
        );
    }
}

#[test]
fn later_asks_bring_the_automatic_captions_once_youtube_lists_them() {
    let mut fixture = Fixture::new();
    fixture.save(
        "broadcast",
        fixture.media(Quality::Best),
        &Cancel::default(),
    );
    let saved = fixture.record();
    let ended = saved.started().unwrap() + SignedDuration::from_secs(30);
    let after = |hours| ended + SignedDuration::from_hours(hours);
    queue_by_hand(&fixture, Purpose::Media, ended);
    let ask = {
        let workspace = &mut lock(&fixture.workspace);
        let save = workspace
            .job(fixture.item, Purpose::Media)
            .unwrap()
            .unwrap();
        workspace.delete_job(save.id).unwrap();
        queue::ask_captions(workspace, &save, queue::Context::Anonymous, ended).unwrap()
    };
    assert_eq!(ask.and_then(|ask| ask.at), Some(after(3)));
    let planned = |fixture: &Fixture| {
        let workspace = lock(&fixture.workspace);
        let job = workspace.job(fixture.item, Purpose::Attachments).unwrap();
        job.unwrap().at
    };
    run_due(&mut fixture, "broadcast", after(3));
    assert_eq!(kinds(&fixture.record()), kinds(&saved));
    assert_eq!(planned(&fixture), Some(after(24)));
    run_due(&mut fixture, "auto", after(24));
    let captions = AttachmentKind::AutomaticCaptions("en".into());
    let added = ("automatic_captions.en.srv3".to_owned(), captions);
    assert!(kinds(&fixture.record()).contains(&added));
    assert_eq!(kinds(&fixture.record()).len(), kinds(&saved).len() + 1);
    assert_eq!(planned(&fixture), None);
}

#[test]
fn an_item_without_a_known_end_is_asked_for_from_its_save() {
    let mut fixture = Fixture::new();
    fixture.save("save", fixture.media(Quality::Best), &Cancel::default());
    let _ = lock(&fixture.archive)
        .update_item(
            fixture.item,
            None,
            &[],
            &mut lock(&fixture.workspace),
            |item| item.published = None,
        )
        .unwrap();
    let saved = fixture.record().downloads()[0].at;
    queue_by_hand(&fixture, Purpose::Media, saved);
    let workspace = &mut lock(&fixture.workspace);
    let save = workspace
        .job(fixture.item, Purpose::Media)
        .unwrap()
        .unwrap();
    let ask = queue::ask_captions(workspace, &save, queue::Context::Anonymous, saved).unwrap();
    let first = saved + SignedDuration::from_hours(3);
    assert_eq!(ask.and_then(|ask| ask.at), Some(first));
}

#[test]
fn attachments_alone_bring_a_thumbnail_only_to_an_item_without_one() {
    for (scenario, thumbnail) in [("save", "thumbnail"), ("no-thumbnail", "changed thumbnail")] {
        let mut fixture = Fixture::new();
        fixture.save(scenario, fixture.media(Quality::Best), &Cancel::default());
        for _ in 0..2 {
            let job = Job::Attachments {
                yt_dlp: fixture.yt_dlp.clone(),
            };
            let states = fixture.save(scenario, job, &Cancel::default());
            assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
            let item = fixture.record();
            let thumbnails: Vec<_> = (item.attachments().iter())
                .filter(|attachment| attachment.kind == AttachmentKind::Thumbnail)
                .map(|attachment| fs::read(fixture.item_dir().join(&attachment.file)).unwrap())
                .collect();
            assert_eq!(thumbnails, [thumbnail.as_bytes()], "{scenario}");
        }
    }
}

#[test]
fn failures_keep_the_item_and_earlier_versions() {
    let mut fixture = Fixture::new();
    fixture.save("save", fixture.media(Quality::Best), &Cancel::default());
    let saved = fixture.record();
    for (scenario, failure) in [
        ("private", Failure::Unavailable),
        ("bot", Failure::BotCheck),
        ("members", Failure::SignInRequired),
        ("filter", Failure::NotReady),
    ] {
        fixture.downloader.url = Some(scenario.to_owned());
        let status = fixture.downloader.run(
            &fixture.archive,
            &fixture.workspace,
            &SignedOut,
            fixture.item,
            fixture.media(Quality::Best),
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

/// Runs the save or attachments job that is due at `now` through the queue, with yt-dlp in `scenario`. Returns the
/// item's open media and recording jobs.
fn run_due(
    fixture: &mut Fixture,
    scenario: &str,
    now: Timestamp,
) -> (Option<queue::Job>, Option<queue::Job>) {
    fixture.downloader.url = Some(scenario.to_owned());
    let (item, media) = (fixture.item, fixture.media(Quality::Audio));
    let attachments = Job::Attachments {
        yt_dlp: fixture.yt_dlp.clone(),
    };
    let backoff = Mutex::default();
    queue::run_next(
        &fixture.workspace,
        &backoff,
        &backoff,
        &queue::NoAccount,
        &[],
        || now,
        |job| {
            let status = fixture.downloader.run(
                &fixture.archive,
                &fixture.workspace,
                &SignedOut,
                item,
                match job.purpose {
                    Purpose::Attachments => attachments,
                    _ => media,
                },
                &Cancel::default(),
                |_| {},
            );
            let outcome = match status {
                Status::Done { .. } => queue::Outcome::Done,
                Status::Failed(error) => queue::Outcome::from(&error),
                status => panic!("{status:?}"),
            };
            Some((outcome, job.context))
        },
    )
    .unwrap();
    let workspace = lock(&fixture.workspace);
    let open = |purpose| {
        let job = workspace.job(item, purpose).unwrap();
        job.filter(|job| job.state.is_open())
    };
    (open(Purpose::Media), open(Purpose::Record))
}

/// Queues `purpose` of the item by hand at `now`.
fn queue_by_hand(fixture: &Fixture, purpose: Purpose, now: Timestamp) {
    let workspace = &mut lock(&fixture.workspace);
    let origin = queue::Origin::User;
    queue::enqueue(
        workspace,
        fixture.item,
        purpose,
        Quality::Audio,
        origin,
        now,
    )
    .unwrap();
}

/// Runs the item's media save, saved by hand, as [`run_due`] does.
fn save_by_hand(
    fixture: &mut Fixture,
    scenario: &str,
    now: Timestamp,
) -> (Option<queue::Job>, Option<queue::Job>) {
    queue_by_hand(fixture, Purpose::Media, now);
    run_due(fixture, scenario, now)
}

#[test]
fn a_missed_recording_saves_its_replay_once_youtube_has_it() {
    let now = Timestamp::now();
    let mut fixture = Fixture::new();
    queue_by_hand(&fixture, Purpose::Record, now);
    let ended = crate::live::jobs::Ending::Missed {
        detail: "post_live".into(),
        context: queue::Context::Anonymous,
        over: Some(crate::live::Replay::PostLive),
    };
    crate::live::jobs::end(
        &lock(&fixture.archive),
        &mut lock(&fixture.workspace),
        fixture.item,
        ended,
        now,
    )
    .unwrap();

    let hour = now + SignedDuration::from_hours(1);
    let (media, record) = run_due(&mut fixture, "processing", now);
    assert_eq!((media.and_then(|job| job.at), record), (Some(hour), None));
    assert_eq!(run_due(&mut fixture, "broadcast", hour), (None, None));
    let saved = fixture.record();
    let origins: Vec<_> = (saved.versions().iter())
        .map(|version| version.origin)
        .collect();
    assert_eq!(origins, [crate::archive::Origin::Download]);
    // Nothing holds back its analysis, which waits on a live item for a promotion.
    assert_eq!(saved.live, None);
    assert_eq!(queue::open_jobs(&lock(&fixture.workspace)).unwrap(), []);
}

#[test]
fn a_save_that_finds_its_stream_live_records_it_at_once() {
    let now = Timestamp::now();
    let mut fixture = Fixture::new();
    let (media, record) = save_by_hand(&mut fixture, "live", now);
    let record = record.expect("a recording is queued");
    // The save waits in case the stream ends before a probe finds it live.
    let retry = now + SignedDuration::from_hours(1);
    assert_eq!(media.and_then(|job| job.at), Some(retry));
    assert_eq!(
        (record.state, record.at, record.quality, record.origin),
        (
            queue::State::Waiting,
            Some(now),
            Quality::Audio,
            queue::Origin::User
        )
    );
}

#[test]
fn a_save_of_a_premiere_or_a_stream_that_is_not_live_waits_to_check_again() {
    let now = Timestamp::now();
    for scenario in ["premiere", "processing", "filter"] {
        let (media, record) = save_by_hand(&mut Fixture::new(), scenario, now);
        assert_eq!(record, None, "{scenario}");
        assert_eq!(
            media.and_then(|job| job.at),
            Some(now + SignedDuration::from_hours(1)),
            "{scenario}"
        );
    }
}

#[test]
fn a_failed_merge_retries_once_without_hls() {
    let mut fixture = Fixture::new();
    let states = fixture.save(
        "merge",
        fixture.media(Quality::Height(1080)),
        &Cancel::default(),
    );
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
    let _claim = (fixture.downloader)
        .claim(&fixture.downloader.active, fixture.item)
        .unwrap();
    let status = fixture.downloader.run(
        &fixture.archive,
        &fixture.workspace,
        &SignedOut,
        fixture.item,
        fixture.media(Quality::Best),
        &Cancel::default(),
        |_| {},
    );
    assert!(matches!(
        status,
        Status::Failed(DownloadError::AlreadySaving(_))
    ));
}

fn chat_lines(path: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn kinds(item: &Item) -> Vec<(String, AttachmentKind)> {
    item.attachments()
        .iter()
        .map(|attachment| (attachment.file.clone(), attachment.kind.clone()))
        .collect()
}

/// The chat files that Fermata fetched, with their view.
fn fetched(item: &Item) -> Vec<(String, ChatView)> {
    item.attachments()
        .iter()
        .filter_map(|attachment| {
            let chat = attachment.chat.as_ref()?;
            assert_eq!(attachment.kind, AttachmentKind::LiveChat);
            assert_eq!(chat.mode, ChatMode::Replay);
            Some((attachment.file.clone(), chat.view))
        })
        .collect()
}

#[test]
fn a_broadcast_save_ends_with_its_media_and_leaves_chat_to_its_own_job() {
    let mut fixture = Fixture::new();
    let fake = fixture.chat(public_replay());
    let states = fixture.save(
        "broadcast",
        fixture.media(Quality::Best),
        &Cancel::default(),
    );
    let done = format!(
        "{:?}",
        Status::Done {
            item: fixture.item,
            saved: Saved {
                missed: None,
                uncaptioned: true,
                chat: true,
            },
        }
    );
    assert_eq!(states.last(), Some(&done), "{states:?}");
    assert!(fake.sent().is_empty(), "the save fetches no chat");
    let item = fixture.record();
    assert_eq!(item.versions().len(), 1);
    // Its info.json says it was live, and nothing recorded it.
    let shelf = fixture.item_dir().parent().unwrap().to_owned();
    assert!(shelf.ends_with("lives"), "{shelf:?}");
    // info.json's `release_timestamp` gives the broadcast's actual start.
    assert_eq!(item.started(), Timestamp::from_second(1_700_000_600).ok());
    // yt-dlp's Top chat is never asked for.
    assert!(fetched(&item).is_empty());

    let states = fixture.save("unused", Job::Chat, &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
    let item = fixture.record();
    assert_eq!(
        kinds(&item).last(),
        Some(&("live_chat.json".to_owned(), AttachmentKind::LiveChat))
    );
    assert_eq!(
        fetched(&item),
        [("live_chat.json".to_owned(), ChatView::Full)]
    );
    let started = item.attachments().last().unwrap().chat.as_ref().unwrap().at;
    assert!(started <= Timestamp::now());
    let lines = chat_lines(&fixture.item_dir().join("live_chat.json"));
    assert_eq!(lines.len(), 4);
    assert!(
        lines[1]["replayChatItemAction"]["actions"][0]["markChatItemAsDeletedAction"].is_object()
    );
    assert_eq!(fixture.staging(), Vec::<String>::new());
    assert_eq!(fixture.spool(), Vec::<String>::new());
    assert_eq!(fake.sent().len(), 5);

    // A video that never had chat lists none.
    let mut fixture = Fixture::new();
    let states = fixture.save("save", fixture.media(Quality::Best), &Cancel::default());
    assert!(states.last().unwrap().contains("chat: false"), "{states:?}");
    assert_eq!(fixture.record().started(), None);
}

#[test]
fn chat_progress_reports_the_position_against_the_items_length() {
    let mut fixture = Fixture::new();
    fixture.chat(public_replay());
    fixture.save("save", fixture.media(Quality::Best), &Cancel::default());
    let mut pages = Vec::new();
    fixture.downloader.run(
        &fixture.archive,
        &fixture.workspace,
        &SignedOut,
        fixture.item,
        Job::Chat,
        &Cancel::default(),
        |status| {
            if let Status::Chat(ChatStep::Page { summary, duration }) = status {
                pages.push((summary.reached_ms, *duration));
            }
        },
    );
    assert_eq!(
        pages,
        [(1500, Some(30)), (2500, Some(30)), (2500, Some(30))]
    );
}

#[test]
fn a_failed_chat_keeps_the_saved_media_and_starts_over_next_time() {
    let mut fixture = Fixture::new();
    fixture.chat(public_replay().status("full-2", 400));
    fixture.save(
        "broadcast",
        fixture.media(Quality::Best),
        &Cancel::default(),
    );
    let status = fixture.save_chat(&Cancel::default(), |_| {});
    assert!(
        matches!(
            status,
            Status::Failed(DownloadError::Chat {
                failure: chat::Failure::Rejected,
                ..
            })
        ),
        "{status:?}"
    );
    let item = fixture.record();
    assert_eq!(item.versions().len(), 1);
    assert!(fetched(&item).is_empty());
    assert_eq!(fixture.staging(), Vec::<String>::new());
    // A token YouTube refused cannot lead on, so nothing is kept to resume.
    assert_eq!(fixture.spool(), Vec::<String>::new());
}

#[test]
fn cancelling_the_chat_keeps_the_saved_media_and_its_progress() {
    let mut fixture = Fixture::new();
    fixture.chat(public_replay());
    fixture.save(
        "broadcast",
        fixture.media(Quality::Best),
        &Cancel::default(),
    );
    let cancel = Cancel::default();
    let status = fixture.save_chat(&cancel, |status| {
        if matches!(status, Status::Chat(ChatStep::Page { .. })) {
            cancel.cancel();
        }
    });
    assert!(matches!(status, Status::Cancelled), "{status:?}");
    let item = fixture.record();
    assert_eq!(item.versions().len(), 1);
    assert!(fetched(&item).is_empty());
    assert_eq!(fixture.staging(), Vec::<String>::new());
    let id = fixture.item;
    assert_eq!(
        fixture.spool(),
        [format!("{id}.json"), format!("{id}.jsonl")]
    );

    // A chat job that ends for good drops what it kept.
    fixture.downloader.discard_chat(fixture.item);
    assert_eq!(fixture.spool(), Vec::<String>::new());
}

/// What one uninterrupted fetch of [`public_replay`] saves.
fn uninterrupted() -> Vec<u8> {
    let mut fixture = Fixture::new();
    fixture.chat(public_replay());
    let status = fixture.save_chat(&Cancel::default(), |_| {});
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    fs::read(fixture.item_dir().join("live_chat.json")).unwrap()
}

#[test]
fn a_resumed_fetch_saves_the_same_bytes_as_one_that_never_stopped() {
    let whole = uninterrupted();
    for stop_after in 1..=2 {
        let mut fixture = Fixture::new();
        let fake = fixture.chat(public_replay());
        let cancel = Cancel::default();
        let mut pages = 0;
        let status = fixture.save_chat(&cancel, |status| {
            if matches!(status, Status::Chat(ChatStep::Page { .. })) {
                pages += 1;
                if pages == stop_after {
                    cancel.cancel();
                }
            }
        });
        assert!(matches!(status, Status::Cancelled), "{status:?}");
        // A crash can leave lines past the checkpoint, which the next fetch drops.
        let id = fixture.item;
        let mut lines = fs::OpenOptions::new()
            .append(true)
            .open(fixture.dir.path().join(format!("chat/{id}.jsonl")))
            .unwrap();
        io::Write::write_all(&mut lines, b"{\"partial\":").unwrap();
        drop(lines);

        let sent = fake.sent().len();
        let mut steps = Vec::new();
        let status = fixture.save_chat(&Cancel::default(), |status| {
            if let Status::Chat(step) = status {
                steps.push(*step);
            }
        });
        assert!(matches!(status, Status::Done { .. }), "{status:?}");
        let resumed = match steps.first() {
            Some(ChatStep::Began {
                resumed: Some(resumed),
                signed_in: false,
            }) => *resumed,
            other => panic!("{other:?}"),
        };
        assert_eq!(resumed.pages, u32::try_from(stop_after).unwrap());
        // No watch page, no view menu, only the pages after the checkpoint.
        let again: Vec<_> = fake.sent()[sent..].to_vec();
        assert!(
            again
                .iter()
                .all(|request| matches!(request, chat::Request::Replay { .. })),
            "{again:?}"
        );
        assert_eq!(again.len(), 3 - stop_after);
        assert_eq!(
            fs::read(fixture.item_dir().join("live_chat.json")).unwrap(),
            whole,
            "stopped after page {stop_after}"
        );
        assert_eq!(fixture.spool(), Vec::<String>::new());
    }
}

#[test]
fn a_stale_checkpoint_starts_over_from_the_watch_page() {
    let whole = uninterrupted();
    // The first page's next token is refused once when the fetch resumes from it, or a later
    // one is, which is a failure of its own that a retry starts over.
    for (fake, stale) in [
        (public_replay().flaky("full-2", &[403]), true),
        (public_replay().flaky("full-3", &[400]), false),
    ] {
        let mut fixture = Fixture::new();
        let fake = fixture.chat(fake);
        let cancel = Cancel::default();
        let status = fixture.save_chat(&cancel, |status| {
            if matches!(status, Status::Chat(ChatStep::Page { .. })) {
                cancel.cancel();
            }
        });
        assert!(matches!(status, Status::Cancelled), "{status:?}");
        let sent = fake.sent().len();
        let mut steps = Vec::new();
        let status = fixture.save_chat(&Cancel::default(), |status| {
            if let Status::Chat(step) = status {
                steps.push(*step);
            }
        });
        let restarted = steps
            .iter()
            .any(|step| matches!(step, ChatStep::Restarted { dropped } if dropped.pages == 1));
        assert_eq!(restarted, stale, "{steps:?}");
        if stale {
            assert!(matches!(status, Status::Done { .. }), "{status:?}");
            assert!(
                matches!(fake.sent()[sent + 1], chat::Request::Watch { .. }),
                "{:?}",
                fake.sent()
            );
            assert_eq!(
                fs::read(fixture.item_dir().join("live_chat.json")).unwrap(),
                whole
            );
        } else {
            assert!(
                matches!(
                    status,
                    Status::Failed(DownloadError::Chat {
                        failure: chat::Failure::Rejected,
                        ..
                    })
                ),
                "{status:?}"
            );
            assert!(fetched(&fixture.record()).is_empty());
        }
        assert_eq!(fixture.spool(), Vec::<String>::new());
    }
}

#[test]
fn a_kept_fetch_continues_only_for_the_same_video_and_context() {
    let mut fixture = Fixture::new();
    let Contexts {
        anonymous, signed, ..
    } = fixture.chat_as(public_replay(), public_replay());
    let cancel = Cancel::default();
    let status = fixture.save_chat(&cancel, |status| {
        if matches!(status, Status::Chat(ChatStep::Page { .. })) {
            cancel.cancel();
        }
    });
    assert!(matches!(status, Status::Cancelled), "{status:?}");
    assert_eq!(anonymous.sent().len(), 3);
    // The same item fetched signed in starts from the watch page.
    let account = FakeAccount {
        starts_signed_in: true,
        ..FakeAccount::new(&["fresh"], true)
    };
    let status = fixture.save_chat_as(&account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert!(matches!(signed.sent()[0], chat::Request::Watch { .. }));
    assert_eq!(
        chat_lines(&fixture.item_dir().join("live_chat.json")).len(),
        4
    );
}

#[test]
fn chat_saves_while_the_same_item_saves_media() {
    let mut fixture = Fixture::new();
    fixture.chat(public_replay());
    let _claim = (fixture.downloader)
        .claim(&fixture.downloader.active, fixture.item)
        .unwrap();
    let status = fixture.save_chat(&Cancel::default(), |_| {});
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    // Yet one item saves one chat replay at a time.
    let _chat = (fixture.downloader)
        .claim(&fixture.downloader.chats, fixture.item)
        .unwrap();
    let status = fixture.save_chat(&Cancel::default(), |_| {});
    assert!(
        matches!(status, Status::Failed(DownloadError::AlreadySaving(_))),
        "{status:?}"
    );
}

/// Counts requests in flight, and holds each one until another arrives or `hold` passes.
struct Gate {
    fake: Fake,
    flight: Arc<Mutex<(usize, usize)>>,
    hold: Duration,
}

impl chat::Transport for Gate {
    fn send(&self, request: &chat::Request) -> Result<String, chat::TransportError> {
        {
            let mut flight = lock(&self.flight);
            flight.0 += 1;
            flight.1 = flight.1.max(flight.0);
        }
        let until = Instant::now() + self.hold;
        while Instant::now() < until && lock(&self.flight).1 < 2 {
            #[expect(clippy::disallowed_methods, reason = "a test waits for another thread")]
            std::thread::sleep(Duration::from_millis(5));
        }
        let result = self.fake.send(request);
        lock(&self.flight).0 -= 1;
        result
    }

    fn signed_in(&self) -> bool {
        chat::Transport::signed_in(&self.fake)
    }
}

impl Fixture {
    /// A second broadcast of the same channel.
    fn another_item(&self) -> ItemId {
        let mut archive = lock(&self.archive);
        let owner = archive.catalog().items[&self.item].owner;
        let item = Item::new("Another title", Some(SourceId::youtube("bbbbbbbbbbb")));
        let _ = archive
            .create_item(owner, &item, None, &[], &mut lock(&self.workspace))
            .unwrap();
        item.id()
    }
}

#[test]
fn one_context_fetches_one_replay_at_a_time_and_two_contexts_overlap() {
    let hold = Duration::from_millis(300);
    for (signed_second, overlapping) in [(false, 1), (true, 2)] {
        let mut fixture = Fixture::new();
        let flight = Arc::new(Mutex::new((0, 0)));
        let gate = |fake: Fake| Gate {
            fake,
            flight: flight.clone(),
            hold,
        };
        fixture.downloader.chat = Arc::new(gate(public_replay()));
        fixture.downloader.pace = no_pace();
        let signed = Arc::new(gate(public_replay().signed()));
        fixture.downloader.signed_chat = Box::new(move |_| {
            Box::new(SignedChat {
                fake: signed.clone(),
            })
        });
        fixture.downloader.signed_pace = no_pace();
        let second = fixture.another_item();
        let account = FakeAccount {
            starts_signed_in: signed_second,
            ..FakeAccount::new(&["fresh"], true)
        };
        let fixture = &fixture;
        let run = |item, account: &dyn Account| {
            fixture.downloader.run(
                &fixture.archive,
                &fixture.workspace,
                account,
                item,
                Job::Chat,
                &Cancel::default(),
                |_| {},
            )
        };
        let [first, second] = std::thread::scope(|scope| {
            let first = scope.spawn(|| run(fixture.item, &SignedOut));
            let second = scope.spawn(|| run(second, &account));
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert!(matches!(first, Status::Done { .. }), "{first:?}");
        assert!(matches!(second, Status::Done { .. }), "{second:?}");
        assert_eq!(lock(&flight).1, overlapping, "signed in: {signed_second}");
    }
}

impl Fixture {
    /// Lists realtime chat that adds messages with these IDs, as a collection during the stream
    /// leaves it.
    fn add_realtime_chat(&self, ids: &[&str]) {
        let mut lines = String::new();
        for id in ids {
            let action = json!({ "addChatItemAction": { "item": {
                "liveChatTextMessageRenderer": { "id": id, "timestampUsec": "1700000000000000" },
            }}});
            let line = json!({
                "replayChatItemAction": { "actions": [action], "videoOffsetTimeMsec": "0" },
                "isLive": true,
            });
            lines.push_str(&format!("{line}\n"));
        }
        let mut archive = lock(&self.archive);
        let staged = archive
            .stage_attachment(Attachment {
                file: "live_chat.realtime.json".into(),
                kind: AttachmentKind::LiveChat,
                chat: Some(ChatSource {
                    mode: ChatMode::Realtime,
                    view: ChatView::Full,
                    at: Timestamp::now(),
                    gaps: vec![archive::Gap { from: 5.0, to: 8.0 }],
                }),
            })
            .unwrap();
        fs::write(staged.path(), lines).unwrap();
        let _: archive::Saved = archive
            .update_item(
                self.item,
                None,
                &[staged],
                &mut lock(&self.workspace),
                |_| {},
            )
            .unwrap();
    }
}

#[test]
fn a_saved_replay_takes_live_chat_json_and_reduces_the_realtime_chat() {
    // The replay serves `a` and `b`, but not `deleted`, which only the realtime chat saw.
    let mut fixture = Fixture::new();
    fixture.add_realtime_chat(&["a", "deleted", "b"]);
    fixture.chat(public_replay());
    let states = fixture.save("unused", Job::Chat, &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
    let item = fixture.record();
    let files: Vec<_> = kinds(&item).into_iter().map(|(file, _)| file).collect();
    assert_eq!(files, ["live_chat.realtime.json", "live_chat.json"]);
    let kept = fs::read_to_string(fixture.item_dir().join("live_chat.realtime.json")).unwrap();
    assert_eq!(kept.lines().count(), 1);
    assert!(kept.contains("\"deleted\""), "{kept}");

    // A replay that holds every realtime message replaces it.
    let mut fixture = Fixture::new();
    fixture.add_realtime_chat(&["b", "a"]);
    fixture.chat(public_replay());
    let states = fixture.save("unused", Job::Chat, &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
    let files: Vec<_> = kinds(&fixture.record())
        .into_iter()
        .map(|(file, _)| file)
        .collect();
    assert_eq!(files, ["live_chat.json"]);
    assert!(!fixture.item_dir().join("live_chat.realtime.json").exists());
}

#[test]
fn saving_chat_again_keeps_every_earlier_chat_file() {
    let mut fixture = Fixture::new();
    // An R1 save kept yt-dlp's Top chat.
    {
        let mut archive = lock(&fixture.archive);
        let staged = archive
            .stage_attachment(Attachment {
                file: "live_chat.json".into(),
                kind: AttachmentKind::LiveChat,
                chat: None,
            })
            .unwrap();
        fs::write(staged.path(), "{\"top\":1}\n").unwrap();
        let _: archive::Saved = archive
            .update_item(
                fixture.item,
                None,
                &[staged],
                &mut lock(&fixture.workspace),
                |_| {},
            )
            .unwrap();
    }
    fixture.chat(public_replay());
    for _ in 0..2 {
        let states = fixture.save("unused", Job::Chat, &Cancel::default());
        assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
    }
    let item = fixture.record();
    assert_eq!(
        kinds(&item),
        [
            ("live_chat.json".to_owned(), AttachmentKind::LiveChat),
            ("live_chat-2.json".to_owned(), AttachmentKind::LiveChat),
            ("live_chat-3.json".to_owned(), AttachmentKind::LiveChat),
        ]
    );
    // The R1 file keeps no chat details, since its view is unknown.
    assert_eq!(
        fetched(&item),
        [
            ("live_chat-2.json".to_owned(), ChatView::Full),
            ("live_chat-3.json".to_owned(), ChatView::Full),
        ]
    );
    let dir = fixture.item_dir();
    assert_eq!(
        fs::read_to_string(dir.join("live_chat.json")).unwrap(),
        "{\"top\":1}\n"
    );
    assert_eq!(
        chat_lines(&dir.join("live_chat-2.json")),
        chat_lines(&dir.join("live_chat-3.json"))
    );
    assert_eq!(fixture.staging(), Vec::<String>::new());
}

#[test]
fn chat_for_a_video_without_a_replay_fails_plainly() {
    let mut fixture = Fixture::new();
    let fake = fixture.chat(public_replay().with("watch", watch_page(&json!({}))));
    let before = fixture.record();
    let status = fixture.downloader.run(
        &fixture.archive,
        &fixture.workspace,
        &SignedOut,
        fixture.item,
        Job::Chat,
        &Cancel::default(),
        |_| {},
    );
    assert!(
        matches!(
            status,
            Status::Failed(DownloadError::Chat {
                failure: chat::Failure::NoReplay,
                ..
            })
        ),
        "{status:?}"
    );
    assert_eq!(fixture.record(), before);
    assert_eq!(fixture.staging(), Vec::<String>::new());
    assert_eq!(fake.sent().len(), 1);
}

#[test]
fn a_name_taken_during_the_fetch_moves_the_chat_to_the_next_one() {
    let mut fixture = Fixture::new();
    fixture.chat(public_replay());
    let dir = fixture.item_dir();
    let status = fixture.downloader.run(
        &fixture.archive,
        &fixture.workspace,
        &SignedOut,
        fixture.item,
        Job::Chat,
        &Cancel::default(),
        |status| {
            if matches!(status, Status::Chat(ChatStep::Page { .. }))
                && !dir.join("live_chat.json").exists()
            {
                fs::write(dir.join("live_chat.json"), "copied by hand").unwrap();
            }
        },
    );
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(
        fetched(&fixture.record()),
        [("live_chat-2.json".to_owned(), ChatView::Full)]
    );
    assert_eq!(chat_lines(&dir.join("live_chat-2.json")).len(), 4);
    assert_eq!(
        fs::read_to_string(dir.join("live_chat.json")).unwrap(),
        "copied by hand"
    );
    assert_eq!(fixture.staging(), Vec::<String>::new());
}

#[test]
fn chat_saves_without_the_programs_that_media_needs() {
    let mut fixture = Fixture::new();
    fixture.chat(public_replay());
    fixture.downloader.programs = Err("deno");
    let states = fixture.save("unused", fixture.media(Quality::Best), &Cancel::default());
    assert!(
        states.last().unwrap().contains("MissingTool(\"deno\")"),
        "{states:?}"
    );
    let states = fixture.save("unused", Job::Chat, &Cancel::default());
    assert!(states.last().unwrap().starts_with("Done"), "{states:?}");
    assert_eq!(fetched(&fixture.record()).len(), 1);
}

/// Hands out sessions in order and records every expiry signal.
struct FakeAccount {
    sessions: Mutex<Vec<&'static str>>,
    still_signed_in: bool,
    expired: Mutex<Vec<u64>>,
    backoff: Mutex<Backoff>,
    starts_signed_in: bool,
}

impl FakeAccount {
    fn new(sessions: &[&'static str], still_signed_in: bool) -> Self {
        Self {
            sessions: Mutex::new(sessions.iter().rev().copied().collect()),
            still_signed_in,
            expired: Mutex::default(),
            backoff: Mutex::default(),
            starts_signed_in: false,
        }
    }
}

impl Account for FakeAccount {
    fn session(&self) -> Option<Session> {
        let value = lock(&self.sessions).pop()?;
        let file = format!(
            ".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\t{value}\n\
             .youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret\n"
        );
        Some(Session {
            id: u64::from(value == "fresh") + 1,
            jar: Jar::parse(file.as_bytes()).unwrap(),
            data_sync_id: Some("brand||user".to_owned()),
            page_id: Some("brand".to_owned()),
        })
    }

    fn expired(&self, id: u64) -> bool {
        lock(&self.expired).push(id);
        self.still_signed_in
    }

    fn backoff(&self) -> &Mutex<Backoff> {
        &self.backoff
    }

    fn starts_signed_in(&self) -> bool {
        self.starts_signed_in
    }
}

impl Fixture {
    fn save_as(&mut self, scenario: &str, account: &FakeAccount) -> (Status, Vec<String>) {
        self.downloader.url = Some(scenario.to_owned());
        let status = self.downloader.run(
            &self.archive,
            &self.workspace,
            account,
            self.item,
            self.media(Quality::Best),
            &Cancel::default(),
            |_| {},
        );
        let runs = fs::read_to_string(self.dir.path().join("runs.txt")).unwrap_or_default();
        (status, runs.lines().map(str::to_owned).collect())
    }

    fn no_cookie_file_left(&self) -> bool {
        let temp = self.dir.path().join("temp");
        fs::read_dir(&temp).map_or(true, |mut entries| entries.next().is_none())
    }
}

#[test]
fn only_a_sign_in_failure_gets_the_account() {
    let mut fixture = Fixture::new();
    let account = FakeAccount::new(&["fresh"], true);
    let (status, runs) = fixture.save_as("save", &account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(runs, ["anonymous"]);
    assert_eq!(
        lock(&account.sessions).len(),
        1,
        "the session was not taken"
    );

    let (status, runs) = fixture.save_as("members", &account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(runs[1..], ["anonymous", "fresh as brand"]);
    assert!(lock(&account.expired).is_empty());
    assert!(fixture.no_cookie_file_left());
}

#[test]
fn a_save_known_to_need_a_sign_in_sends_nothing_anonymous() {
    let mut fixture = Fixture::new();
    let account = FakeAccount {
        starts_signed_in: true,
        ..FakeAccount::new(&["fresh"], true)
    };
    let (status, runs) = fixture.save_as("members", &account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(runs, ["fresh as brand"]);
    assert!(fixture.no_cookie_file_left());
}

#[test]
fn a_save_sends_nothing_signed_in_while_that_context_backs_off() {
    let mut fixture = Fixture::new();
    let account = FakeAccount::new(&["fresh"], true);
    lock(&account.backoff).throttled(Timestamp::now());
    let (status, runs) = fixture.save_as("members", &account);
    assert!(
        matches!(status, Status::Failed(DownloadError::HeldBack(_))),
        "{status:?}"
    );
    assert_eq!(runs, ["anonymous"]);
    assert_eq!(lock(&account.sessions).len(), 1, "the session was taken");
}

#[test]
fn signed_out_members_only_fails_without_cookies() {
    let mut fixture = Fixture::new();
    let (status, runs) = fixture.save_as("members", &FakeAccount::new(&[], true));
    assert!(
        matches!(
            status,
            Status::Failed(DownloadError::YtDlp {
                failure: Failure::SignInRequired,
                ..
            })
        ),
        "{status:?}"
    );
    assert_eq!(runs, ["anonymous"]);
}

#[test]
fn expired_cookies_refresh_once_and_then_fail() {
    let mut fixture = Fixture::new();
    let account = FakeAccount::new(&["stale", "fresh"], true);
    let (status, runs) = fixture.save_as("members", &account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(runs, ["anonymous", "stale as brand", "fresh as brand"]);
    assert_eq!(*lock(&account.expired), [1]);

    let mut fixture = Fixture::new();
    let account = FakeAccount::new(&["stale", "stale", "fresh"], true);
    let (status, runs) = fixture.save_as("members", &account);
    assert!(
        matches!(
            status,
            Status::Failed(DownloadError::YtDlp {
                failure: Failure::Expired,
                ..
            })
        ),
        "{status:?}"
    );
    assert_eq!(runs, ["anonymous", "stale as brand", "stale as brand"]);
    // The second signal reaches the account too, which then signs out without another refresh.
    assert_eq!(*lock(&account.expired), [1, 1]);
    assert!(fixture.no_cookie_file_left());

    let mut fixture = Fixture::new();
    let account = FakeAccount::new(&["stale", "fresh"], false);
    let (status, runs) = fixture.save_as("members", &account);
    assert!(
        matches!(
            status,
            Status::Failed(DownloadError::YtDlp {
                failure: Failure::Expired,
                ..
            })
        ),
        "{status:?}"
    );
    assert_eq!(runs, ["anonymous", "stale as brand"]);
}

/// Hands the signed-in chat requests of every session to one fake, and keeps each session's brand
/// channel.
struct SignedChat {
    fake: Arc<dyn chat::Transport>,
}

impl chat::Transport for SignedChat {
    fn send(&self, request: &chat::Request) -> Result<String, chat::TransportError> {
        self.fake.send(request)
    }

    fn signed_in(&self) -> bool {
        self.fake.signed_in()
    }
}

/// The chat fakes of both contexts, and the brand channel of each session that signed-in chat
/// used.
struct Contexts {
    anonymous: Arc<Fake>,
    signed: Arc<Fake>,
    brands: Arc<Mutex<Vec<Option<String>>>>,
}

impl Fixture {
    /// Answers signed-out chat with `anonymous` and signed-in chat with `signed`.
    fn chat_as(&mut self, anonymous: Fake, signed: Fake) -> Contexts {
        let anonymous = self.chat(anonymous);
        let signed = Arc::new(signed.signed());
        let brands = Arc::new(Mutex::new(Vec::new()));
        let (fake, used) = (signed.clone(), brands.clone());
        self.downloader.signed_chat = Box::new(move |session| {
            lock(&used).push(session.page_id.clone());
            Box::new(SignedChat { fake: fake.clone() })
        });
        self.downloader.signed_pace = no_pace();
        Contexts {
            anonymous,
            signed,
            brands,
        }
    }

    fn save_chat_as(&self, account: &FakeAccount) -> Status {
        self.downloader.run(
            &self.archive,
            &self.workspace,
            account,
            self.item,
            Job::Chat,
            &Cancel::default(),
            |_| {},
        )
    }
}

fn chat_failure(status: &Status) -> Option<(chat::Failure, bool)> {
    match status {
        Status::Failed(DownloadError::Chat {
            failure, signed_in, ..
        }) => Some((*failure, *signed_in)),
        _ => None,
    }
}

#[test]
fn members_only_chat_is_fetched_again_as_the_account() {
    let mut fixture = Fixture::new();
    let Contexts {
        anonymous,
        signed,
        brands,
    } = fixture.chat_as(
        public_replay().with("watch", members_only_page()),
        public_replay(),
    );
    let account = FakeAccount::new(&["fresh"], true);
    let status = fixture.save_chat_as(&account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(
        anonymous.sent().len(),
        1,
        "only the watch page goes out signed out"
    );
    assert_eq!(signed.sent().len(), 5);
    assert_eq!(*lock(&brands), [Some("brand".to_owned())]);
    assert_eq!(
        fetched(&fixture.record()),
        [("live_chat.json".to_owned(), ChatView::Full)]
    );
    assert_eq!(
        chat_lines(&fixture.item_dir().join("live_chat.json")).len(),
        4
    );
    assert_eq!(fixture.staging(), Vec::<String>::new());
}

#[test]
fn members_only_chat_waits_for_a_sign_in_and_then_resumes() {
    let mut fixture = Fixture::new();
    let Contexts {
        anonymous, signed, ..
    } = fixture.chat_as(
        public_replay().with("watch", members_only_page()),
        public_replay(),
    );
    let status = fixture.save_chat_as(&FakeAccount::new(&[], false));
    assert_eq!(
        chat_failure(&status),
        Some((chat::Failure::SignInRequired, false))
    );
    if let Status::Failed(error) = &status {
        assert_eq!(error.reason(), FailureReason::SignInRequired);
    }
    assert!(signed.sent().is_empty());
    assert!(fetched(&fixture.record()).is_empty());
    assert_eq!(fixture.staging(), Vec::<String>::new());

    let status = fixture.save_chat_as(&FakeAccount::new(&["fresh"], true));
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(anonymous.sent().len(), 2);
    assert_eq!(fetched(&fixture.record()).len(), 1);
}

#[test]
fn a_fetch_that_turned_signed_in_continues_after_its_next_anonymous_probe() {
    let mut fixture = Fixture::new();
    let Contexts {
        anonymous, signed, ..
    } = fixture.chat_as(
        public_replay().with("watch", members_only_page()),
        public_replay(),
    );
    let account = FakeAccount::new(&["fresh"], true);
    let cancel = Cancel::default();
    let status = fixture.downloader.run(
        &fixture.archive,
        &fixture.workspace,
        &account,
        fixture.item,
        Job::Chat,
        &cancel,
        |status| {
            if matches!(status, Status::Chat(ChatStep::Page { .. })) {
                cancel.cancel();
            }
        },
    );
    assert!(matches!(status, Status::Cancelled), "{status:?}");
    let sent = signed.sent().len();
    // The next attempt starts signed out again, which needs the sign-in before it writes.
    let status = fixture.save_chat_as(&FakeAccount::new(&["fresh"], true));
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(anonymous.sent().len(), 2);
    let again = &signed.sent()[sent..];
    assert!(
        again
            .iter()
            .all(|request| matches!(request, chat::Request::Replay { .. })),
        "{again:?}"
    );
    assert_eq!(
        fs::read(fixture.item_dir().join("live_chat.json")).unwrap(),
        uninterrupted()
    );
}

#[test]
fn a_member_of_no_such_channel_gets_no_chat() {
    let mut fixture = Fixture::new();
    let Contexts { signed, .. } = fixture.chat_as(
        public_replay().with("watch", members_only_page()),
        public_replay().with("watch", not_a_member_page()),
    );
    let account = FakeAccount::new(&["fresh"], true);
    let status = fixture.save_chat_as(&account);
    assert_eq!(
        chat_failure(&status),
        Some((chat::Failure::SignInRequired, true))
    );
    assert_eq!(signed.sent().len(), 1);
    assert!(lock(&account.expired).is_empty());
    assert!(fetched(&fixture.record()).is_empty());
}

#[test]
fn a_public_replay_never_gets_the_account() {
    let mut fixture = Fixture::new();
    let Contexts {
        anonymous,
        signed,
        brands,
    } = fixture.chat_as(public_replay(), public_replay());
    let account = FakeAccount::new(&["fresh"], true);
    let status = fixture.save_chat_as(&account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(anonymous.sent().len(), 5);
    assert!(signed.sent().is_empty() && lock(&brands).is_empty());
    assert_eq!(
        lock(&account.sessions).len(),
        1,
        "the session was not taken"
    );
}

#[test]
fn a_limit_on_signed_in_chat_backs_off_only_the_signed_in_context() {
    let mut fixture = Fixture::new();
    let Contexts {
        anonymous, signed, ..
    } = fixture.chat_as(
        public_replay().with("watch", members_only_page()),
        public_replay().flaky("full-2", &[429]),
    );
    let account = FakeAccount::new(&["fresh", "fresh"], true);
    let status = fixture.save_chat_as(&account);
    assert_eq!(chat_failure(&status), Some((chat::Failure::Limited, true)));
    assert!(lock(&account.backoff).until(Timestamp::now()).is_some());
    let sent = signed.sent().len();

    // While it backs off, the next save sends nothing signed in, nor takes the session.
    let status = fixture.save_chat_as(&account);
    assert!(
        matches!(status, Status::Failed(DownloadError::HeldBack(_))),
        "{status:?}"
    );
    assert_eq!(signed.sent().len(), sent);
    assert_eq!(lock(&account.sessions).len(), 1);
    assert_eq!(anonymous.sent().len(), 2);
    assert!(fetched(&fixture.record()).is_empty());
}

#[test]
fn expired_chat_cookies_refresh_once() {
    let mut fixture = Fixture::new();
    let Contexts { signed, .. } = fixture.chat_as(
        public_replay().with("watch", members_only_page()),
        public_replay().flaky("watch", &[401]),
    );
    let account = FakeAccount::new(&["stale", "fresh"], true);
    let status = fixture.save_chat_as(&account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(*lock(&account.expired), [1]);
    assert_eq!(signed.sent().len(), 6);

    // A refresh after pages were written starts the file over.
    let mut fixture = Fixture::new();
    fixture.chat_as(
        public_replay().with("watch", members_only_page()),
        public_replay().flaky("full-3", &[401]),
    );
    let account = FakeAccount::new(&["stale", "fresh"], true);
    let status = fixture.save_chat_as(&account);
    assert!(matches!(status, Status::Done { .. }), "{status:?}");
    assert_eq!(
        chat_lines(&fixture.item_dir().join("live_chat.json")).len(),
        4
    );
}

#[test]
fn a_save_that_starts_late_joins_its_item_copied_to_start_at_zero() {
    use crate::{test_media as media, timestamps};
    let mut fixture = Fixture::new();
    media::clip(&fixture.dir.path().join("late.mkv"), 100);
    let states = fixture.save("late", fixture.media(Quality::Best), &Cancel::default());
    assert!(
        states.last().is_some_and(|state| state.starts_with("Done")),
        "{states:?}"
    );
    let item = fixture.record();
    let file = fixture.item_dir().join(item.versions()[0].file_name());
    assert_eq!(timestamps::check(&media::ffprobe(), &file).unwrap(), None);
    assert!((media::duration(&file) - 4.0).abs() < 0.2);
    let download = &item.downloads()[0];
    assert_eq!(download.size, fs::metadata(&file).unwrap().len());
    assert_eq!(download.sha256, same::sha256(&file, None).unwrap().unwrap());
    assert_eq!(fixture.staging(), Vec::<String>::new());
}

#[test]
fn temporary_audio_never_adds_a_version_or_sidecar() {
    let mut fixture = Fixture::new();
    fixture.downloader.url = Some("temporary-audio".into());
    let scratch = tempfile::tempdir_in(fixture.dir.path()).unwrap();
    let before = fixture.record();
    let file = fixture
        .downloader
        .temporary_audio(
            &fixture.yt_dlp,
            "synthetic",
            scratch.path(),
            &SignedOut,
            &Cancel::default(),
            |_| {},
        )
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"audio");
    drop(scratch);
    assert!(!file.exists());
    assert_eq!(fixture.record(), before);
}

#[test]
fn a_save_titles_the_item_from_info_json_unless_that_title_is_blank() {
    let titled = |info: serde_json::Value| {
        let mut item = Item::new("Listed title", Some(SourceId::youtube("aaaaaaaaaaa")));
        apply(&metadata::info_json(info.to_string().as_bytes()), &mut item);
        item.title
    };
    assert_eq!(titled(json!({"title": "Original title"})), "Original title");
    assert_eq!(titled(json!({"title": "  "})), "Listed title");
    assert_eq!(titled(json!({})), "Listed title");
}
