use super::*;
use crate::memory::RemoteComment;

/// Stands in for yt-dlp. The URL names the scenario, whose captions are in Japanese.
const FAKE: &str = r#"
const args = Deno.args;
const value = (flag) => args[args.indexOf(flag) + 1];
const write = (name, data) => Deno.writeTextFileSync(`${value("--paths")}/${name}`, data);
const srv3 = (text) => `<timedtext><body><p t="1000" d="2000">${text}</p></body></timedtext>`;
const cookies = args.includes("--cookies");
Deno.writeTextFileSync(new URL("runs.txt", import.meta.url), `${args.filter((arg) => arg.startsWith("youtube:"))}\n`, { append: true });
if (!args.includes("--skip-download") || !args.includes("--ignore-config") || !args.includes("--no-cookies-from-browser")
    || args.includes("--write-thumbnail") || args.includes("--format")) Deno.exit(1);
if (args.includes("--load-info-json")) {
  if (args.includes("--write-comments") || value("--sub-langs") !== "ja-orig") Deno.exit(1);
  if (JSON.parse(Deno.readTextFileSync(value("--load-info-json"))).id === "auto-limit")
    console.error("WARNING: Unable to download video subtitles for 'ja-orig': HTTP Error 429: Too Many Requests");
  else write("automatic.ja-orig.srv3", srv3("自動"));
  Deno.exit(0);
}
const scenario = args[args.length - 1];
if (!args.includes("--write-comments") || value("--sub-langs") !== "all,-live_chat") Deno.exit(1);
if (scenario === "members" && !cookies) {
  console.error("ERROR: [youtube] a: Join this channel to get access to members-only content");
  Deno.exit(1);
}
if (scenario === "forbidden") {
  console.error("ERROR: [youtube] a: unable to download webpage: HTTP Error 403: Forbidden");
  Deno.exit(1);
}
const automatic = scenario === "none" ? {} : { "ja-orig": [{ url: "https://example.com/?lang=ja" }] };
write("media.info.json", JSON.stringify({
  id: scenario, language: "ja", automatic_captions: automatic,
  chapters: [{ start_time: 0, title: "<Untitled Chapter 1>" }, { start_time: 3725.0, title: "猫の話" }],
  comments: [{ id: "c", text: "1:00 夜空", author: "@viewer", is_pinned: true }],
}));
if (scenario !== "none") write("media.en.srv3", srv3("English"));
if (scenario === "publisher") write("media.ja.srv3", srv3("字幕"));
"#;

const COOKIE_FILE: &str = ".youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\ta
.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret
";

struct Account(Mutex<Backoff>);

impl crate::youtube::account::Account for Account {
    fn session(&self) -> Option<Session> {
        Some(Session {
            id: 1,
            jar: Jar::parse(COOKIE_FILE.as_bytes()).unwrap(),
            data_sync_id: Some("brand||user".into()),
            page_id: None,
        })
    }

    fn expired(&self, _: u64) -> bool {
        false
    }

    fn backoff(&self) -> &Mutex<Backoff> {
        &self.0
    }
}

#[test]
fn captions_in_the_spoken_language_are_read_without_media() {
    let f = Fixture::new();
    fs::write(f.dir.path().join("fake-yt-dlp.js"), FAKE).unwrap();
    let read = |scenario: &str, account: &dyn crate::youtube::account::Account| {
        let mut downloader = Downloader::in_folder(
            &crate::test_tools(),
            &f.dir.path().join("temp"),
            &f.dir.path().join("chat"),
        );
        downloader.programs.as_mut().unwrap().fake = Some(f.dir.path().join("fake-yt-dlp.js"));
        downloader.url = Some(scenario.into());
        let scratch = tempfile::tempdir_in(f.dir.path()).unwrap();
        let cancel = Cancel::default();
        let read = downloader.remote_captions(&f.yt_dlp, "a", scratch.path(), account, &cancel);
        assert!(!scratch.path().join(COOKIES).exists());
        read.map(Option::unwrap)
    };
    let said = |remote: Remote| {
        let captions = remote.captions.unwrap();
        let cue = &captions.cues[0];
        assert_eq!((cue.start, cue.end), (1.0, 3.0));
        (captions.automatic, captions.language, cue.text.clone())
    };
    let publisher = read("publisher", &SignedOut).unwrap();
    let comment = |id: &str, text: &str| RemoteComment {
        id: id.into(),
        text: text.into(),
        author: None,
        pinned: false,
        uploader: true,
        is_chapters: true,
    };
    assert_eq!(
        publisher.comments,
        [
            comment("chapters", "1:02:05 猫の話"),
            RemoteComment {
                author: Some("@viewer".into()),
                pinned: true,
                uploader: false,
                is_chapters: false,
                ..comment("c", "1:00 夜空")
            }
        ]
    );
    assert_eq!(said(publisher), (false, "ja".into(), "字幕".into()));
    let automatic = said(read("automatic", &SignedOut).unwrap());
    assert_eq!(automatic, (true, "ja".into(), "自動".into()));
    let none = read("none", &SignedOut).unwrap();
    assert_eq!((none.captions, none.comments.len()), (None, 2));

    // A limit is no sign that captions are missing.
    let reason = |scenario| read(scenario, &SignedOut).unwrap_err().reason();
    assert_eq!(reason("auto-limit"), FailureReason::Limited);
    assert_eq!(reason("forbidden"), FailureReason::Limited);
    assert_eq!(reason("members"), FailureReason::SignInRequired);

    fs::remove_file(f.dir.path().join("runs.txt")).unwrap();
    let account = Account(Mutex::default());
    assert!(said(read("members", &account).unwrap()).0);
    let top = "comment_sort=top;max_comments=25,20,0,0";
    assert_eq!(
        fs::read_to_string(f.dir.path().join("runs.txt")).unwrap(),
        format!(
            "youtube:{top}\nyoutube:data_sync_id=brand||user;{top}\n\
             youtube:data_sync_id=brand||user\n"
        )
    );
}
