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
  if (args.includes("--write-comments") || args.includes("--write-subs") === args.includes("--write-auto-subs")) Deno.exit(1);
  const id = JSON.parse(Deno.readTextFileSync(value("--load-info-json"))).id;
  const key = value("--sub-langs");
  Deno.writeTextFileSync(new URL("tracks.txt", import.meta.url), `${id} ${key}\n`, { append: true });
  const missed = { "auto-limit": "429: Too Many Requests", "auto-refused": "403: Forbidden", "auto-lost": "404: Not Found" }[id];
  if (missed) console.error(`WARNING: Unable to download video subtitles for '${key}': HTTP Error ${missed}`);
  else if (args.includes("--write-auto-subs")) write(`automatic.${key}.srv3`, id === "silent" ? srv3("") : srv3("自動"));
  else write(`media.${key}.srv3`, srv3(key === "ja" ? "字幕" : "English"));
  Deno.exit(0);
}
const scenario = args[args.length - 1];
if (!args.includes("--write-comments") || args.includes("--sub-langs")) Deno.exit(1);
if (scenario === "members" && !cookies) {
  console.error("ERROR: [youtube] a: Join this channel to get access to members-only content");
  Deno.exit(1);
}
if (scenario === "forbidden") {
  console.error("ERROR: [youtube] a: unable to download webpage: HTTP Error 403: Forbidden");
  Deno.exit(1);
}
if (scenario === "limited") {
  console.error("ERROR: [youtube] a: unable to download webpage: HTTP Error 429: Too Many Requests");
  Deno.exit(1);
}
const track = (key) => ({ [key]: [{ url: `https://example.com/?lang=${key}` }] });
const automatic = scenario === "none" ? {} : track("ja-orig");
const subtitles = scenario === "none" ? track("live_chat")
  : { ...track("en"), ...track(".*"), ...(scenario === "publisher" ? track("ja") : {}) };
write("media.info.json", JSON.stringify({
  id: scenario, language: "ja", automatic_captions: automatic, subtitles,
  chapters: [{ start_time: 0, title: "<Untitled Chapter 1>" }, { start_time: 3725.0, title: "猫の話" }],
  comments: [{ id: "c", text: "1:00 夜空", author: "@viewer", is_pinned: true }],
}));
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
    let found = |scenario: &str, account: &dyn crate::youtube::account::Account| match read(
        scenario, account,
    ) {
        Ok(RemoteAnswer::Found(remote)) => remote,
        other => panic!("{scenario}: {other:?}"),
    };
    let said = |remote: Remote| {
        let captions = remote.captions.unwrap();
        let cue = &captions.cues[0];
        assert_eq!((cue.start, cue.end), (1.0, 3.0));
        (captions.automatic, captions.language, cue.text.clone())
    };
    let publisher = found("publisher", &SignedOut);
    let comment = |text: &str| RemoteComment {
        text: text.into(),
        pinned: false,
        uploader: true,
        is_chapters: true,
    };
    assert_eq!(
        publisher.comments,
        [
            comment("1:02:05 猫の話"),
            RemoteComment {
                pinned: true,
                uploader: false,
                is_chapters: false,
                ..comment("1:00 夜空")
            }
        ]
    );
    assert_eq!(said(publisher), (false, "ja".into(), "字幕".into()));
    let automatic = said(found("automatic", &SignedOut));
    assert_eq!(automatic, (true, "ja".into(), "自動".into()));
    // Another language is asked for only when the spoken one has no words.
    let other = said(found("silent", &SignedOut));
    assert_eq!(other, (false, "en".into(), "English".into()));
    let none = found("none", &SignedOut);
    assert_eq!((none.captions, none.comments.len()), (None, 2));
    assert_eq!(
        fs::read_to_string(f.dir.path().join("tracks.txt")).unwrap(),
        "publisher ja\nautomatic ja-orig\nsilent ja-orig\nsilent en\n"
    );

    // A limit is no sign that captions are missing, and one of captions alone limits nothing else.
    for scenario in ["auto-limit", "auto-refused", "forbidden"] {
        let answer = read(scenario, &SignedOut);
        assert!(matches!(answer, Ok(RemoteAnswer::Refused)), "{scenario}");
    }
    let reason = |scenario| read(scenario, &SignedOut).unwrap_err().reason();
    assert_eq!(reason("auto-lost"), FailureReason::Transient);
    assert_eq!(reason("limited"), FailureReason::Limited);
    assert_eq!(reason("members"), FailureReason::SignInRequired);

    fs::remove_file(f.dir.path().join("runs.txt")).unwrap();
    let account = Account(Mutex::default());
    assert!(said(found("members", &account)).0);
    let top = "comment_sort=top;max_comments=25,20,0,0";
    assert_eq!(
        fs::read_to_string(f.dir.path().join("runs.txt")).unwrap(),
        format!(
            "youtube:{top}\nyoutube:data_sync_id=brand||user;{top}\n\
             youtube:data_sync_id=brand||user\n"
        )
    );
}
