//! Updates against a local release server that serves releases signed by a test key. The fake
//! `yt-dlp.exe` holds the version it prints.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use rsa::sha2::{Digest, Sha256};
use rsa::{Generate, PrivateKey};
use tempfile::TempDir;

use super::signature::Key;
use super::signature::tests::sign;
use super::*;

const NIGHTLY: &str = "/yt-dlp/yt-dlp-nightly-builds/releases";
const STABLE: &str = "/yt-dlp/yt-dlp/releases";
const FINGERPRINT: [u8; 20] = [7; 20];

#[derive(Clone)]
enum Reply {
    Redirect(String),
    Body(Vec<u8>),
    Status(u16),
    /// Promises more bytes than it sends, then closes, like a dropped connection.
    Cut(Vec<u8>),
}

/// Serves `routes` on a local port until the process ends.
struct Server {
    base: String,
    routes: Arc<Mutex<HashMap<String, Reply>>>,
    key: PrivateKey,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let routes: Arc<Mutex<HashMap<String, Reply>>> = Arc::default();
        let served = routes.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = String::new();
                let mut reader = BufReader::new(&mut stream);
                while reader.read_line(&mut request).is_ok_and(|read| read > 2) {}
                let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
                let reply = lock(&served)
                    .get(&path)
                    .cloned()
                    .unwrap_or(Reply::Status(404));
                let (head, body) = match reply {
                    Reply::Redirect(to) => (format!("302 Found\r\nLocation: {to}"), Vec::new()),
                    Reply::Status(code) => (format!("{code} Refused"), Vec::new()),
                    Reply::Body(body) => {
                        (format!("200 OK\r\nContent-Length: {}", body.len()), body)
                    }
                    Reply::Cut(body) => (
                        format!("200 OK\r\nContent-Length: {}", body.len() * 2),
                        body,
                    ),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {head}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\r\n"
                );
                let _ = stream.write_all(&body);
            }
        });
        let key = PrivateKey::generate();
        Self { base, routes, key }
    }

    fn set(&self, path: &str, reply: Reply) {
        lock(&self.routes).insert(path.to_owned(), reply);
    }

    /// Publishes `tag` as the newest release of `releases`, with a `yt-dlp.exe` that prints
    /// `version`.
    fn publish(&self, releases: &str, tag: &str, version: &str) {
        let exe = fake(version);
        let sums = format!(
            "{}  yt-dlp_x86.exe\n{}  yt-dlp.exe\n",
            "0".repeat(64),
            hex(&exe)
        );
        let signature = sign(&self.key, FINGERPRINT, sums.as_bytes());
        let download = format!("{releases}/download/{tag}");
        self.set(
            &format!("{releases}/latest"),
            Reply::Redirect(format!("{}{releases}/tag/{tag}", self.base)),
        );
        self.set(
            &format!("{download}/SHA2-256SUMS"),
            Reply::Body(sums.into_bytes()),
        );
        self.set(
            &format!("{download}/SHA2-256SUMS.sig"),
            Reply::Body(signature),
        );
        self.set(&format!("{download}/yt-dlp.exe"), Reply::Body(exe));
    }

    fn releases(&self) -> Releases {
        Releases::new(&self.base, Key::new(self.key.to_public_key(), FINGERPRINT))
    }
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn fake(version: &str) -> Vec<u8> {
    format!("fake yt-dlp {version}").into_bytes()
}

/// Reads the version from a fake, in the temporary folder it was given.
fn probe(exe: &Path, temp: &Path) -> io::Result<String> {
    assert!(temp.is_dir());
    let text = fs::read_to_string(exe)?;
    text.strip_prefix("fake yt-dlp ")
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("not a yt-dlp"))
}

/// A Fermata process on the install in `dir`.
fn open(dir: &TempDir, bundled: &Path, server: &Server) -> Arc<YtDlp> {
    Arc::new(YtDlp::new(
        dir.path().join("yt-dlp"),
        Some(bundled.to_owned()),
        server.releases(),
        probe,
    ))
}

struct Fixture {
    server: Server,
    tool: Arc<YtDlp>,
    bundled: PathBuf,
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join("bundled").join(EXE);
        fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        fs::write(&bundled, fake("2026.12.12")).unwrap();
        let server = Server::start();
        let tool = open(&dir, &bundled, &server);
        Self {
            server,
            tool,
            bundled,
            dir,
        }
    }

    /// The same install after a restart.
    fn restart(self) -> Self {
        let Self {
            server,
            tool,
            bundled,
            dir,
        } = self;
        drop(tool);
        let tool = open(&dir, &bundled, &server);
        Self {
            server,
            tool,
            bundled,
            dir,
        }
    }

    fn check(&self, manual: bool) -> YtDlpOutcome {
        self.tool.check(manual, Instant::now());
        self.tool.status().last_check.unwrap().outcome
    }

    /// The version that a save starting now runs.
    fn running(&self) -> String {
        let resolved = self.tool.resolve().unwrap();
        probe(&resolved.path, self.dir.path()).unwrap()
    }

    fn folders(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.dir.path().join("yt-dlp"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != LOCK && name != TEMP)
            .collect();
        names.sort();
        names
    }

    fn record(&self) -> Record {
        let json = fs::read(self.dir.path().join("yt-dlp").join(RECORD)).unwrap();
        serde_json::from_slice(&json).unwrap()
    }
}

fn failed(outcome: &YtDlpOutcome) -> Option<UpdateFailure> {
    match outcome {
        YtDlpOutcome::Failed { failure, .. } => Some(*failure),
        _ => None,
    }
}

#[test]
fn a_check_installs_the_newest_nightly_and_records_it() {
    let fixture = Fixture::new();
    assert_eq!(fixture.running(), "2026.12.12");
    fixture
        .server
        .publish(NIGHTLY, "2026.12.14.235905", "2026.12.14.235905");
    assert!(matches!(
        fixture.check(false),
        YtDlpOutcome::Updated { tag } if tag == "2026.12.14.235905"
    ));
    assert_eq!(fixture.running(), "2026.12.14.235905");
    assert_eq!(fixture.folders(), ["2026.12.14.235905", RECORD]);
    let record = fixture.record();
    assert_eq!(record.channel, YtDlpChannel::Nightly);
    assert_eq!(record.active.unwrap().tag.as_str(), "2026.12.14.235905");
    assert!(matches!(fixture.check(false), YtDlpOutcome::UpToDate));
}

#[test]
fn a_bad_release_leaves_the_running_yt_dlp_and_no_files() {
    let fixture = Fixture::new();
    let tag = "2026.12.14.235905";
    let download = format!("{NIGHTLY}/download/{tag}");
    type Break = fn(&Server, &str);
    let cases: [(&str, &str, Break, UpdateFailure); 5] = [
        (
            "signature",
            tag,
            |server, download| {
                let sums = format!("{}  yt-dlp.exe\n", hex(&fake("2026.12.14.235905")));
                server.set(
                    &format!("{download}/SHA2-256SUMS"),
                    Reply::Body(sums.into_bytes()),
                );
            },
            UpdateFailure::Signature,
        ),
        (
            "checksum",
            tag,
            |server, download| {
                server.set(
                    &format!("{download}/yt-dlp.exe"),
                    Reply::Body(fake("2026.12.14.000000")),
                );
            },
            UpdateFailure::Checksum,
        ),
        (
            "version",
            "2026.12.13.000000",
            |_, _| {},
            UpdateFailure::Version,
        ),
        (
            "interrupted",
            tag,
            |server, download| {
                server.set(
                    &format!("{download}/yt-dlp.exe"),
                    Reply::Cut(fake("2026.12.14.235905")),
                );
            },
            UpdateFailure::Network,
        ),
        (
            "limited",
            tag,
            |server, _| {
                server.set(&format!("{NIGHTLY}/latest"), Reply::Status(429));
            },
            UpdateFailure::Limited,
        ),
    ];
    for (case, printed, break_it, expected) in cases {
        fixture.server.publish(NIGHTLY, tag, printed);
        break_it(&fixture.server, &download);
        assert_eq!(failed(&fixture.check(true)), Some(expected), "{case}");
        assert_eq!(fixture.running(), "2026.12.12", "{case}");
        let current = fixture.tool.status().current.unwrap();
        assert!(!current.downloaded, "{case}");
        assert!(fixture.folders().is_empty(), "{case}");
    }
}

#[test]
fn a_running_save_keeps_its_yt_dlp_through_updates() {
    let fixture = Fixture::new();
    fixture.server.publish(NIGHTLY, "2026.12.1", "2026.12.1");
    fixture.check(false);
    let held = fixture.tool.resolve().unwrap();
    for tag in ["2026.12.2", "2026.12.3"] {
        fixture.server.publish(NIGHTLY, tag, tag);
        fixture.check(false);
    }
    // The save that started on the first tag still runs it, and new saves run the newest.
    assert_eq!(probe(&held.path, fixture.dir.path()).unwrap(), "2026.12.1");
    assert_eq!(fixture.running(), "2026.12.3");
    assert_eq!(
        fixture.folders(),
        ["2026.12.1", "2026.12.2", "2026.12.3", RECORD]
    );

    drop(held);
    fixture.server.publish(NIGHTLY, "2026.12.4", "2026.12.4");
    fixture.check(false);
    assert_eq!(fixture.folders(), ["2026.12.3", "2026.12.4", RECORD]);
}

#[test]
fn a_recording_holds_updates_back_until_it_ends() {
    let fixture = Fixture::new();
    fixture.server.publish(NIGHTLY, "2026.12.1", "2026.12.1");
    let first = fixture.tool.hold();
    let second = fixture.tool.hold();
    fixture.tool.check(false, Instant::now());
    fixture.tool.check(true, Instant::now());
    assert!(fixture.tool.status().last_check.is_none());
    assert_eq!(fixture.running(), "2026.12.12");
    drop(first);
    assert_eq!(lock(&fixture.tool.holds).deferred, Some(true));
    // The last recording to end runs the check it deferred.
    drop(second);
    let deadline = Instant::now() + Duration::from_secs(30);
    while fixture.tool.status().last_check.is_none() {
        assert!(Instant::now() < deadline, "the deferred check never ran");
        thread::park_timeout(Duration::from_millis(20));
    }
    let _serial = lock(&fixture.tool.serial);
    assert_eq!(fixture.running(), "2026.12.1");
}

#[test]
fn a_rollback_holds_until_the_person_checks_or_a_newer_tag_arrives() {
    let fixture = Fixture::new();
    for tag in ["2026.12.1", "2026.12.2"] {
        fixture.server.publish(NIGHTLY, tag, tag);
        fixture.check(false);
    }
    fixture.tool.roll_back().unwrap();
    assert_eq!(fixture.running(), "2026.12.1");
    assert_eq!(fixture.tool.status().previous.as_deref(), Some("2026.12.2"));
    assert!(matches!(fixture.check(false), YtDlpOutcome::UpToDate));
    assert_eq!(fixture.running(), "2026.12.1");

    assert!(matches!(fixture.check(true), YtDlpOutcome::Updated { .. }));
    assert_eq!(fixture.running(), "2026.12.2");

    fixture.tool.roll_back().unwrap();
    fixture.server.publish(NIGHTLY, "2026.12.3", "2026.12.3");
    assert!(matches!(fixture.check(false), YtDlpOutcome::Updated { .. }));
    assert_eq!(fixture.running(), "2026.12.3");
}

#[test]
fn a_restart_keeps_the_record_and_falls_back_when_files_vanish() {
    let fixture = Fixture::new();
    for tag in ["2026.12.1", "2026.12.2"] {
        fixture.server.publish(NIGHTLY, tag, tag);
        fixture.check(false);
    }
    fixture.tool.set_channel(YtDlpChannel::Stable).unwrap();
    let fixture = fixture.restart();
    assert_eq!(fixture.tool.status().channel, YtDlpChannel::Stable);
    assert_eq!(fixture.running(), "2026.12.2");

    // Antivirus can quarantine a download at any time.
    fs::remove_file(fixture.dir.path().join("yt-dlp/2026.12.2").join(EXE)).unwrap();
    assert_eq!(fixture.running(), "2026.12.1");
    fs::remove_file(fixture.dir.path().join("yt-dlp/2026.12.1").join(EXE)).unwrap();
    assert_eq!(fixture.running(), "2026.12.12");

    // A record that does not parse starts over with the bundled copy.
    fs::write(fixture.dir.path().join("yt-dlp").join(RECORD), "{").unwrap();
    let fixture = fixture.restart();
    assert_eq!(fixture.running(), "2026.12.12");
}

#[test]
fn a_vanished_or_damaged_copy_keeps_saves_running() {
    let fixture = Fixture::new();
    for tag in ["2026.12.1", "2026.12.2"] {
        fixture.server.publish(NIGHTLY, tag, tag);
        fixture.check(false);
    }
    // An update after the active copy vanished keeps the previous one, which saves ran.
    fs::remove_file(fixture.dir.path().join("yt-dlp/2026.12.2").join(EXE)).unwrap();
    fixture.server.publish(NIGHTLY, "2026.12.3", "2026.12.3");
    fixture.check(false);
    assert_eq!(fixture.tool.status().previous.as_deref(), Some("2026.12.1"));
    assert_eq!(fixture.folders(), ["2026.12.1", "2026.12.3", RECORD]);

    // A check the person starts replaces a damaged active copy.
    fs::write(
        fixture.dir.path().join("yt-dlp/2026.12.3").join(EXE),
        "damaged",
    )
    .unwrap();
    assert!(matches!(fixture.check(true), YtDlpOutcome::UpToDate));
    assert_eq!(fixture.running(), "2026.12.3");
}

#[test]
fn a_second_process_only_resolves() {
    let fixture = Fixture::new();
    fixture.server.publish(NIGHTLY, "2026.12.1", "2026.12.1");
    fixture.check(false);
    let second = open(&fixture.dir, &fixture.bundled, &fixture.server);
    assert!(
        second
            .resolve()
            .is_some_and(|resolved| resolved.install.is_some())
    );

    fixture.server.publish(NIGHTLY, "2026.12.2", "2026.12.2");
    second.check(true, Instant::now());
    assert!(second.status().last_check.is_none());
    assert!(second.set_channel(YtDlpChannel::Stable).is_err());
    assert!(second.roll_back().is_err());
    assert_eq!(fixture.folders(), ["2026.12.1", RECORD]);
    assert_eq!(fixture.record().channel, YtDlpChannel::Nightly);
}

#[test]
fn channels_pick_their_repository_and_bundled_never_checks() {
    let fixture = Fixture::new();
    fixture.server.publish(STABLE, "2026.12.13", "2026.12.13");
    fixture.tool.set_channel(YtDlpChannel::Stable).unwrap();
    assert!(matches!(fixture.check(false), YtDlpOutcome::Updated { .. }));
    assert_eq!(fixture.running(), "2026.12.13");

    fixture.tool.set_channel(YtDlpChannel::Bundled).unwrap();
    fixture.server.publish(STABLE, "2026.12.14", "2026.12.14");
    fixture.tool.check(true, Instant::now());
    assert_eq!(fixture.running(), "2026.12.12");
    assert!(
        fixture
            .tool
            .status()
            .current
            .is_some_and(|current| !current.downloaded)
    );
}

#[test]
fn an_outdated_save_retries_only_with_a_different_yt_dlp() {
    let fixture = Fixture::new();
    let cancel = Cancel::default();
    let started = Instant::now();
    let used = fixture.tool.resolve().unwrap();
    fixture
        .server
        .set(&format!("{NIGHTLY}/latest"), Reply::Status(503));
    assert!(
        fixture
            .tool
            .after_outdated(&used, started, &cancel)
            .is_none()
    );

    // A check that started after the save already answered it.
    fixture.server.publish(NIGHTLY, "2026.12.1", "2026.12.1");
    assert!(
        fixture
            .tool
            .after_outdated(&used, started, &cancel)
            .is_none()
    );

    let started = Instant::now();
    let newer = fixture
        .tool
        .after_outdated(&used, started, &cancel)
        .unwrap();
    assert_eq!(probe(&newer.path, fixture.dir.path()).unwrap(), "2026.12.1");
}

/// Updates from GitHub into a temporary folder: the newest nightly, then stable, then a rollback
/// to the nightly and a switch to the bundled copy. Each step runs the real `--version`.
#[test]
#[ignore = "downloads two yt-dlp releases from GitHub"]
fn live_update_from_github() {
    let dir = tempfile::tempdir().unwrap();
    let bundled = bundled_yt_dlp(&bundled_folder());
    assert!(
        bundled.is_some(),
        "run through mise, which sets FERMATA_TOOLS"
    );
    let tool = Arc::new(YtDlp::new(
        dir.path().join("yt-dlp"),
        bundled,
        Releases::github(),
        yt_dlp_version,
    ));
    let running = || {
        let resolved = tool.resolve().unwrap();
        let version = yt_dlp_version(&resolved.path, dir.path()).unwrap();
        println!("runs {version} from {}", resolved.path.display());
        version
    };
    let bundled = running();
    for channel in [YtDlpChannel::Nightly, YtDlpChannel::Stable] {
        let started = Instant::now();
        tool.set_channel(channel).unwrap();
        tool.check(true, Instant::now());
        let outcome = tool.status().last_check.unwrap().outcome;
        let YtDlpOutcome::Updated { tag } = outcome else {
            panic!("{channel:?}: {:?}", serde_json::to_string(&outcome));
        };
        println!("{channel:?}: installed {tag} in {:.1?}", started.elapsed());
        assert_eq!(running(), tag);
    }
    let stable = running();
    tool.roll_back().unwrap();
    let nightly = running();
    assert_ne!(nightly, stable);
    assert_eq!(nightly.split('.').count(), 4, "{nightly}");
    tool.set_channel(YtDlpChannel::Bundled).unwrap();
    assert_eq!(running(), bundled);
    println!(
        "{}",
        String::from_utf8(fs::read(dir.path().join("yt-dlp").join(RECORD)).unwrap()).unwrap()
    );
}
