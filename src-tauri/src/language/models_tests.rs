//! Downloads from a local server that stands in for Hugging Face.
use super::super::catalog::Recommend;
use super::super::pc::Gpu;
use super::*;
use crate::asset::hub::Pin;
use fermata_core::diagnostics::{Event, MusicAsset, MusicDownload};
use rsa::sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::windows::fs::OpenOptionsExt;
use std::time::Instant;

const GB: u64 = 1_000_000_000;
/// Long enough that a break in the middle leaves headway.
const LONG: usize = 5 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
enum Fault {
    #[default]
    None,
    /// Closes the connection without an answer.
    Offline,
    /// Each body breaks off after this many bytes, though its length promised the rest.
    Cut(usize),
    /// Sends the whole file whatever range was asked for.
    NoRange,
    /// Answers a range with another one.
    WrongRange,
    WrongSize,
    Damaged,
    Status(u16, &'static str),
}

#[derive(Default)]
struct Served {
    fault: Fault,
    /// Each request's headers in lower case, after its path and first byte.
    requests: Vec<(String, u64, String)>,
    /// Sends the first half of a body, then waits until this is false.
    paused: bool,
}

struct Fixture {
    models: Models,
    purpose: &'static Purpose,
    served: Arc<Mutex<Served>>,
    root: String,
    dir: tempfile::TempDir,
}

fn body(entry: &Entry) -> Vec<u8> {
    let byte = entry.name.bytes().next().unwrap();
    (0..entry.pin.size)
        .map(|i| byte ^ (i % 251) as u8)
        .collect()
}

/// A small, a large and a huge model. The large one suits 8 GB of video memory.
fn purpose(length: usize) -> &'static Purpose {
    let entry = |name: &'static str, extra: usize, recommend| {
        let mut entry = Entry {
            id: name,
            version: 1,
            name,
            pin: Pin {
                repository: "maker/repository",
                revision: "0123",
                file: name,
                size: (length + extra) as u64,
                sha256: "",
            },
            memory: 1,
            translator: None,
            gpu_only: None,
            recommend,
        };
        entry.pin.sha256 = asset::hex(&Sha256::digest(body(&entry))).leak();
        entry
    };
    let models = vec![
        entry("small.gguf", 0, Recommend::Always),
        entry(
            "large.gguf",
            1,
            Recommend::From {
                vram: 8 * GB,
                ram: 16 * GB,
            },
        ),
        entry("huge.gguf", 2, Recommend::Never),
    ];
    Box::leak(Box::new(Purpose {
        folder: "summary",
        asset: MusicAsset::Summary,
        resumes: true,
        probe: fermata_core::summaries::probe,
        models: models.leak(),
    }))
}

fn serve(purpose: &'static Purpose) -> (String, Arc<Mutex<Served>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let served: Arc<Mutex<Served>> = Arc::default();
    let shared = served.clone();
    let answer = move |stream: std::net::TcpStream| -> io::Result<()> {
        let mut lines = BufReader::new(&stream).lines();
        let first = lines.next().unwrap_or(Ok(String::new()))?;
        let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
        let headers: String = (lines.map_while(io::Result::ok))
            .take_while(|line| !line.is_empty())
            .map(|line| line.to_lowercase() + "\n")
            .collect();
        let range = (headers
            .lines()
            .find_map(|line| line.strip_prefix("range: bytes=")))
        .map(|range| range.trim_end_matches('-').parse::<u64>().unwrap());
        let fault = {
            let mut served = lock(&shared);
            (served.requests).push((path.clone(), range.unwrap_or(0), headers));
            served.fault.clone()
        };
        if fault == Fault::Offline {
            return Ok(());
        }
        let mut out = &stream;
        // Hugging Face sends every download to another host.
        if let Some(file) = path.strip_prefix("/maker/repository/resolve/0123/")
            && !matches!(fault, Fault::Status(..))
        {
            return write!(
                out,
                "HTTP/1.1 302 Found\r\nLocation: /cdn/{file}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        if let Fault::Status(status, extra) = fault {
            return write!(
                out,
                "HTTP/1.1 {status} No\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        let entry = purpose.find(path.trim_start_matches("/cdn/")).unwrap();
        let mut bytes = body(entry);
        match fault {
            Fault::Damaged => *bytes.last_mut().unwrap() ^= 1,
            Fault::WrongSize => bytes.push(0),
            _ => {}
        }
        let size = bytes.len();
        let from = match fault {
            Fault::NoRange => None,
            Fault::WrongRange => range.map(|from| from - 1),
            _ => range,
        };
        let status = match from {
            Some(from) => format!(
                "206 Partial Content\r\nContent-Range: bytes {from}-{}/{size}",
                size - 1
            ),
            None => "200 OK".into(),
        };
        let bytes = &bytes[from.unwrap_or(0) as usize..];
        write!(
            out,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        )?;
        let sent = match fault {
            Fault::Cut(at) => &bytes[..at.min(bytes.len())],
            _ => bytes,
        };
        let (before, after) = sent.split_at(sent.len() / 2);
        out.write_all(before)?;
        while lock(&shared).paused {
            pause();
        }
        out.write_all(after)
    };
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = answer.clone();
            thread::spawn(move || answer(stream));
        }
    });
    (root, served)
}

#[expect(
    clippy::disallowed_methods,
    reason = "waits for a worker or a peer that signals nothing"
)]
fn pause() {
    thread::sleep(Duration::from_millis(5));
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        pause();
    }
}

const GPU: Pc = Pc {
    gpu: Gpu::Vulkan { own: 16 * GB },
    ram: 64 * GB,
};
const WEAK: Pc = Pc {
    gpu: Gpu::Vulkan { own: 2 * GB },
    ram: 64 * GB,
};

impl Fixture {
    fn new(length: usize, pc: Pc) -> Self {
        let purpose = purpose(length);
        let (root, served) = serve(purpose);
        let dir = tempfile::tempdir().unwrap();
        let models = open(&dir, purpose, &root, pc);
        Self {
            models,
            purpose,
            served,
            root,
            dir,
        }
    }

    /// Another launch on the same folder.
    fn relaunch(&mut self, pc: Pc) {
        self.stop();
        self.models = open(&self.dir, self.purpose, &self.root, pc);
    }

    /// Stops the worker, which a paused server would hold up.
    fn stop(&self) {
        lock(&self.served).paused = false;
        self.models.stop().unwrap();
    }

    fn set(&self, fault: Fault) {
        lock(&self.served).fault = fault;
    }

    /// One look without the worker.
    fn step(&self) -> Option<Duration> {
        self.models.shared.step()
    }

    /// Asks for a first model as a run does, then looks once without the worker.
    fn ask_and_step(&self) -> Option<Duration> {
        lock(&self.models.shared.state).demand = Demand::Asked;
        self.step()
    }

    /// Takes the paths and first bytes of the file requests since the last call.
    fn requests(&self) -> Vec<(String, u64)> {
        (lock(&self.served).requests.drain(..))
            .filter(|(path, ..)| path.starts_with("/cdn/"))
            .map(|(path, from, _)| (path["/cdn/".len()..].into(), from))
            .collect()
    }

    fn presence(&self, name: &str) -> Presence {
        let models = self.models.overview().models;
        let mut models = models.into_iter();
        models.find(|(entry, _)| entry.name == name).unwrap().1
    }

    /// Waits until half of the file that a paused server sends is here.
    fn until_half(&self, name: &str) {
        until("half of the file", || {
            fs::metadata(self.part(name)).is_ok_and(|m| m.len() > 0)
        });
    }

    fn choice(&self) -> Option<String> {
        fs::read_to_string(self.dir.path().join("summary/choice")).ok()
    }

    fn retrying(&self) -> bool {
        (self.models.download()).is_some_and(|download| download.retrying)
    }

    /// Holds a file as a program that lets nobody delete it.
    fn hold(&self, path: PathBuf) -> fs::File {
        const READ_AND_WRITE: u32 = 3;
        let mut options = fs::File::options();
        (options.read(true).share_mode(READ_AND_WRITE).open(path)).unwrap()
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.models.shared.folder(self.purpose.find(name).unwrap())
    }

    fn part(&self, name: &str) -> PathBuf {
        self.folder(name).join(format!("{name}.part"))
    }

    fn installed(&self) -> Option<&'static str> {
        self.models.installed().map(|entry| entry.name)
    }

    fn folders(&self) -> Vec<String> {
        let mut names: Vec<_> = (fs::read_dir(&self.models.shared.folder).unwrap().flatten())
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn failures(&self, name: &str) -> u64 {
        let text = fs::read(self.folder(name).join("checked")).unwrap();
        serde_json::from_slice::<serde_json::Value>(&text).unwrap()["failures"]
            .as_u64()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn open(dir: &tempfile::TempDir, purpose: &'static Purpose, root: &str, pc: Pc) -> Models {
    let hub = Hub::local(root.into());
    Models::with(dir.path(), purpose, hub, |_, _| Ok(()), move || pc)
}

/// Ends the saved wait of `folder` as time would.
fn due(folder: &Path) {
    fs::File::options()
        .write(true)
        .open(folder.join("checked"))
        .unwrap()
        .set_modified(SystemTime::now() - asset::DAY)
        .unwrap();
}

#[test]
fn a_verified_file_installs_with_a_generic_client_name() {
    let f = Fixture::new(1000, GPU);
    let events = crate::diagnostics::capture(|| assert_eq!(f.ask_and_step(), None));
    assert!(matches!(
        events[..],
        [Event::MusicDownload(MusicDownload::Installed {
            asset: MusicAsset::Summary,
            old_version: None,
            new_version: 1,
            compressed_bytes: 1001,
            ..
        })]
    ));
    let opened = f.models.open(&Cancel::default()).unwrap().unwrap();
    assert!(opened.gguf.is_absolute());
    let entry = f.purpose.find("large.gguf").unwrap();
    assert_eq!(fs::read(&opened.gguf).unwrap(), body(entry));
    assert_eq!(
        (opened.id, opened.version, opened.sha256),
        (entry.id, 1, entry.pin.sha256)
    );
    assert!(!f.part("large.gguf").exists());
    let served = lock(&f.served);
    assert_eq!(served.requests.len(), 2);
    for (_, _, headers) in &served.requests {
        let mut names: Vec<_> = (headers.lines())
            .map(|line| line.split(": ").next().unwrap())
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["accept", "accept-encoding", "host", "user-agent"]);
        assert!(headers.contains("user-agent: ureq\n"));
        assert!(headers.contains("accept-encoding: identity\n"));
    }
}

#[test]
fn a_broken_download_resumes_by_range_across_attempts_and_launches() {
    // At the start, in the middle and before the last byte.
    for cut in [0, 500, 1000] {
        let mut f = Fixture::new(1000, GPU);
        f.set(Fault::Cut(cut));
        let wait = f.ask_and_step().unwrap();
        assert!(wait <= asset::RETRY && wait > asset::RETRY - Duration::from_secs(5));
        assert_eq!(
            fs::metadata(f.part("large.gguf")).unwrap().len(),
            cut as u64
        );
        assert_eq!(f.requests(), [("large.gguf".into(), 0)]);
        assert_eq!(f.failures("large.gguf"), 0);
        assert!(!f.models.ready() && f.retrying());
        f.relaunch(GPU);
        // The saved wait holds across launches.
        assert!(f.step().is_some_and(|left| left <= asset::RETRY));
        assert_eq!(f.requests(), []);
        f.set(Fault::None);
        due(&f.folder("large.gguf"));
        assert_eq!(f.step(), None);
        assert_eq!(f.requests(), [("large.gguf".into(), cut as u64)]);
        assert!(f.models.open(&Cancel::default()).unwrap().is_some());
    }
}

#[test]
fn a_broken_transfer_that_made_headway_goes_on_in_the_same_attempt() {
    let f = Fixture::new(LONG, GPU);
    let step = 2 << 20;
    f.set(Fault::Cut(step));
    assert_eq!(f.ask_and_step(), None);
    let starts: Vec<_> = (f.requests().into_iter()).map(|(_, from)| from).collect();
    assert_eq!(starts, [0, step as u64, 2 * step as u64]);
}

#[test]
fn a_server_that_ignores_the_range_starts_the_file_over() {
    let f = Fixture::new(1000, GPU);
    f.set(Fault::Cut(600));
    f.ask_and_step();
    due(&f.folder("large.gguf"));
    f.set(Fault::NoRange);
    assert_eq!(f.step(), None);
    assert!(f.models.open(&Cancel::default()).unwrap().is_some());
}

#[test]
fn a_failed_attempt_waits_by_its_kind_and_keeps_what_it_can_use() {
    let hour = 3600;
    for (fault, wait, counted, kept) in [
        (Fault::Offline, 60, 0, 600),
        (Fault::WrongRange, 60, 1, 600),
        (Fault::WrongSize, 60, 1, 600),
        (Fault::Damaged, 60, 1, 0),
        (Fault::Status(404, ""), 60, 1, 600),
        (Fault::Status(429, "Retry-After: 900\r\n"), 900, 1, 600),
        (
            Fault::Status(429, "Retry-After: 99999\r\n"),
            6 * hour,
            1,
            600,
        ),
        (Fault::Status(503, ""), 60, 1, 600),
    ] {
        let f = Fixture::new(1000, GPU);
        f.set(Fault::Cut(600));
        f.ask_and_step();
        due(&f.folder("large.gguf"));
        f.set(fault.clone());
        let events = crate::diagnostics::capture(|| {
            let left = f.step().unwrap().as_secs();
            assert!((wait - 5..=wait).contains(&left), "{fault:?}: {left}");
        });
        assert_eq!(events.len(), 1, "{fault:?}");
        assert_eq!(f.failures("large.gguf"), counted, "{fault:?}");
        let part = fs::metadata(f.part("large.gguf")).map_or(0, |m| m.len());
        assert_eq!(part, kept, "{fault:?}");
        assert!(!f.models.ready());
        // The next attempt finishes it.
        f.set(Fault::None);
        due(&f.folder("large.gguf"));
        assert_eq!(f.step(), None, "{fault:?}");
        assert!(f.models.ready());
    }
}

#[test]
fn low_disk_asks_only_for_the_missing_bytes_and_keeps_them() {
    let f = Fixture::new(1000, GPU);
    f.set(Fault::Cut(600));
    f.ask_and_step();
    let folder = f.folder("large.gguf");
    due(&folder);
    f.requests();
    let full = |_: &Path, needed| {
        assert_eq!(needed, 401);
        Err(io::ErrorKind::StorageFull.into())
    };
    let hub = Hub::local(f.root.clone());
    let models = Models::with(f.dir.path(), f.purpose, hub, full, || GPU);
    let events = crate::diagnostics::capture(|| {
        let left = models.shared.step().unwrap();
        assert!(left > Duration::from_secs(6 * 3600 - 5));
    });
    assert!(matches!(
        &events[..],
        [Event::MusicDownload(MusicDownload::Failed { failure, .. })] if failure == "io"
    ));
    assert!(models.download().unwrap().retrying);
    assert_eq!(f.requests(), []);
    assert_eq!(fs::metadata(f.part("large.gguf")).unwrap().len(), 600);
}

#[test]
fn the_first_model_is_used_at_once_and_later_ones_when_chosen() {
    let mut f = Fixture::new(1000, WEAK);
    for id in ["large.gguf", "other"] {
        assert!(f.models.choose(id).is_err(), "{id} is not installed");
    }
    f.models.fetch("large.gguf").unwrap();
    until("the choice", || f.choice().as_deref() == Some("large.gguf"));
    assert_eq!(f.installed(), Some("large.gguf"));
    f.models.fetch("small.gguf").unwrap();
    until("small", || f.presence("small.gguf") == Presence::Installed);
    assert_eq!(f.presence("large.gguf"), Presence::Installed);
    assert_eq!(f.presence("huge.gguf"), Presence::Absent);
    f.relaunch(WEAK);
    assert_eq!(f.installed(), Some("large.gguf"));
    f.models.choose("small.gguf").unwrap();
    assert_eq!(f.installed(), Some("small.gguf"));
    f.relaunch(WEAK);
    assert_eq!(f.installed(), Some("small.gguf"));
    assert_eq!(f.folders(), ["large.gguf-1", "small.gguf-1"]);
}

#[test]
fn a_model_in_use_without_a_choice_stays_in_use() {
    let mut f = Fixture::new(1000, WEAK);
    f.models.fetch("huge.gguf").unwrap();
    until("the choice", || f.choice().is_some());
    f.stop();
    fs::remove_file(f.dir.path().join("summary/choice")).unwrap();
    f.relaunch(WEAK);
    f.models.fetch("small.gguf").unwrap();
    until("small", || f.presence("small.gguf") == Presence::Installed);
    f.relaunch(WEAK);
    assert_eq!(f.installed(), Some("huge.gguf"));
}

#[test]
fn a_removed_model_stays_for_the_run_that_holds_it() {
    let f = Fixture::new(1000, WEAK);
    for id in ["small.gguf", "large.gguf"] {
        f.models.fetch(id).unwrap();
        until(id, || f.presence(id) == Presence::Installed);
    }
    f.models.choose("small.gguf").unwrap();
    let first = f.models.open(&Cancel::default()).unwrap().unwrap();
    let second = f.models.open(&Cancel::default()).unwrap().unwrap();
    f.models.remove("small.gguf").unwrap();
    // It counts as gone at once, and another one takes its place.
    assert_eq!(f.presence("small.gguf"), Presence::Absent);
    assert_eq!(f.installed(), Some("large.gguf"));
    assert_eq!(f.choice().unwrap(), "large.gguf");
    assert!(f.models.choose("small.gguf").is_err());
    let next = f.models.open(&Cancel::default()).unwrap().unwrap();
    assert!(next.gguf.ends_with("large.gguf"));
    drop(first);
    f.step();
    assert!(second.gguf.exists());
    // A download takes the removal back.
    f.requests();
    f.models.fetch("small.gguf").unwrap();
    assert_eq!(f.presence("small.gguf"), Presence::Installed);
    f.models.remove("small.gguf").unwrap();
    drop(second);
    assert_eq!(f.folders(), ["large.gguf-1"]);
    assert_eq!(f.requests(), []);
}

#[test]
fn a_file_goes_while_another_model_downloads() {
    let f = Fixture::new(LONG, WEAK);
    f.ask_and_step();
    lock(&f.served).paused = true;
    f.models.fetch("huge.gguf").unwrap();
    f.until_half("huge.gguf");
    f.models.remove("small.gguf").unwrap();
    assert_eq!(f.folders(), ["huge.gguf-1"]);
    assert!(matches!(
        f.presence("huge.gguf"),
        Presence::Downloading(Download {
            retrying: false,
            percent: Some(_)
        })
    ));
}

#[test]
fn a_cancelled_download_stops_and_deletes_what_came() {
    let f = Fixture::new(LONG, WEAK);
    lock(&f.served).paused = true;
    f.models.fetch("large.gguf").unwrap();
    f.until_half("large.gguf");
    f.models.remove("large.gguf").unwrap();
    assert_eq!(f.presence("large.gguf"), Presence::Absent);
    lock(&f.served).paused = false;
    until("the cleanup", || f.folders().is_empty());
    assert!(!f.models.ready());
    f.requests();
    // Runs do not bring it back until the person asks.
    f.models.request();
    assert_eq!(f.models.shared.step(), None);
    assert!(f.folders().is_empty() && f.models.download().is_none());
    f.models.ask();
    until("small", || f.installed() == Some("small.gguf"));
    assert_eq!(f.requests(), [("small.gguf".into(), 0)]);
}

#[test]
fn a_deletion_that_a_program_blocks_is_tried_again() {
    let f = Fixture::new(1000, WEAK);
    f.ask_and_step();
    let held = f.hold(f.folder("small.gguf").join("small.gguf"));
    f.models.remove("small.gguf").unwrap();
    assert_eq!(f.presence("small.gguf"), Presence::Absent);
    assert_eq!(f.step(), Some(asset::RETRY));
    assert_eq!(f.folders(), ["small.gguf-1"]);
    drop(held);
    assert_eq!(f.step(), None);
    assert!(f.folders().is_empty());
}

#[test]
fn a_launch_deletes_what_was_removed_while_a_run_held_it() {
    let mut f = Fixture::new(1000, WEAK);
    f.ask_and_step();
    // Quitting never lets go of it.
    let _run = f.models.open(&Cancel::default()).unwrap().unwrap();
    f.models.remove("small.gguf").unwrap();
    f.stop();
    assert_eq!(f.folders(), ["small.gguf-1"]);
    f.relaunch(WEAK);
    assert!(f.folders().is_empty() && !f.models.ready());
    assert_eq!(f.presence("small.gguf"), Presence::Absent);
}

#[test]
fn a_launch_deletes_a_cancelled_download_instead_of_resuming_it() {
    let mut f = Fixture::new(LONG, WEAK);
    lock(&f.served).paused = true;
    f.models.fetch("large.gguf").unwrap();
    f.until_half("large.gguf");
    let held = f.hold(f.part("large.gguf"));
    f.models.remove("large.gguf").unwrap();
    f.stop();
    f.requests();
    // A launch that cannot delete it yet does not resume it either.
    f.relaunch(WEAK);
    f.models.resume();
    assert_eq!(f.step(), Some(asset::RETRY));
    assert_eq!(f.presence("large.gguf"), Presence::Absent);
    assert_eq!(f.folders(), ["large.gguf-1"]);
    drop(held);
    f.relaunch(WEAK);
    assert!(f.folders().is_empty());
    assert_eq!((f.step(), f.requests()), (None, vec![]));
}

#[test]
fn a_download_after_a_removal_lasts_through_a_launch() {
    let mut f = Fixture::new(1000, WEAK);
    f.ask_and_step();
    let run = f.models.open(&Cancel::default()).unwrap().unwrap();
    f.models.remove("small.gguf").unwrap();
    f.models.fetch("small.gguf").unwrap();
    drop(run);
    f.relaunch(WEAK);
    assert_eq!(f.installed(), Some("small.gguf"));
}

#[test]
fn a_removal_that_cannot_be_noted_changes_nothing() {
    let f = Fixture::new(1000, WEAK);
    f.ask_and_step();
    fs::create_dir(f.folder("small.gguf").join(REMOVED)).unwrap();
    assert!(f.models.remove("small.gguf").is_err());
    assert_eq!(f.presence("small.gguf"), Presence::Installed);
    assert_eq!(f.installed(), Some("small.gguf"));
    assert_eq!(f.choice().unwrap(), "small.gguf");
}

#[test]
fn a_launch_deletes_only_folders_that_the_catalog_does_not_name() {
    let mut f = Fixture::new(1000, WEAK);
    f.ask_and_step();
    let folder = f.dir.path().join("summary");
    for old in ["small.gguf-0", "retired-1"] {
        fs::create_dir(folder.join(old)).unwrap();
        fs::write(folder.join(old).join("old.gguf"), "old").unwrap();
    }
    f.relaunch(WEAK);
    assert_eq!(f.folders(), ["small.gguf-1"]);
    assert_eq!(f.installed(), Some("small.gguf"));
    assert_eq!(f.choice().unwrap(), "small.gguf");
    assert!(folder.join("writer.lock").exists());
}

#[test]
fn a_choice_whose_file_is_gone_gives_way_to_the_model_on_its_way() {
    let mut f = Fixture::new(1000, WEAK);
    f.ask_and_step();
    f.set(Fault::Offline);
    f.models.fetch("huge.gguf").unwrap();
    until("the failure", || {
        matches!(
            f.presence("huge.gguf"),
            Presence::Downloading(Download { retrying: true, .. })
        )
    });
    f.stop();
    fs::remove_dir_all(f.folder("small.gguf")).unwrap();
    f.relaunch(WEAK);
    assert_eq!(f.models.wanted().name, "huge.gguf");
    f.set(Fault::None);
    f.models.retry().unwrap();
    until("the choice", || f.choice().as_deref() == Some("huge.gguf"));
    assert_eq!(f.installed(), Some("huge.gguf"));
    assert_eq!(f.folders(), ["huge.gguf-1"]);
}

#[test]
fn a_download_that_cannot_begin_shows_as_failed_until_a_retry() {
    let f = Fixture::new(1000, WEAK);
    // Takes the place of the model's folder.
    fs::create_dir(f.dir.path().join("summary")).unwrap();
    fs::write(f.folder("small.gguf"), "").unwrap();
    f.models.request();
    until("the failure", || f.retrying());
    fs::remove_file(f.folder("small.gguf")).unwrap();
    f.models.retry().unwrap();
    until("small", || f.installed() == Some("small.gguf"));
}

#[test]
fn the_last_model_leaves_no_choice() {
    let mut f = Fixture::new(1000, WEAK);
    f.ask_and_step();
    f.models.remove("small.gguf").unwrap();
    assert!(!f.models.ready() && f.choice().is_none());
    assert!(f.folders().is_empty());
    f.relaunch(WEAK);
    assert_eq!(f.presence("small.gguf"), Presence::Absent);
}

#[test]
fn a_run_asks_for_the_recommended_model_only_while_nothing_is_here_or_coming() {
    let unknown = Pc {
        gpu: Gpu::Unknown,
        ram: 0,
    };
    for (pc, name) in [
        (WEAK, "small.gguf"),
        (GPU, "large.gguf"),
        (unknown, "small.gguf"),
    ] {
        let f = Fixture::new(1000, pc);
        assert_eq!(f.models.wanted().name, name);
        assert_eq!(f.models.overview().recommended.name, name);
        f.models.request();
        until(name, || f.installed() == Some(name));
    }

    let f = Fixture::new(1000, GPU);
    f.set(Fault::Offline);
    f.models.fetch("huge.gguf").unwrap();
    until("the failure", || f.retrying());
    f.models.request();
    f.models.shared.step();
    assert_eq!(f.folders(), ["huge.gguf-1"]);
    f.set(Fault::None);
    f.models.fetch("huge.gguf").unwrap();
    until("huge", || f.installed() == Some("huge.gguf"));
    f.models.request();
    assert_eq!(f.step(), None);
    assert_eq!(f.folders(), ["huge.gguf-1"]);
}

#[test]
fn a_failed_download_does_not_hold_up_another_one() {
    let f = Fixture::new(1000, WEAK);
    f.set(Fault::Cut(400));
    f.models.fetch("small.gguf").unwrap();
    until("the failure", || f.retrying());
    f.set(Fault::None);
    f.requests();
    f.models.fetch("large.gguf").unwrap();
    until("large", || f.installed() == Some("large.gguf"));
    let waiting = Presence::Downloading(Download {
        retrying: true,
        percent: None,
    });
    until("the wait", || f.presence("small.gguf") == waiting);
    // The button does not wait for the saved backoff.
    f.models.fetch("small.gguf").unwrap();
    until("small", || f.presence("small.gguf") == Presence::Installed);
    let requests = [("large.gguf".into(), 0), ("small.gguf".into(), 400)];
    assert_eq!(f.requests(), requests);
}

#[test]
fn a_launch_resumes_only_what_was_left_unfinished() {
    let mut f = Fixture::new(1000, GPU);
    f.models.resume();
    assert!(lock(&f.models.worker).is_none(), "nothing was asked for");
    f.set(Fault::Cut(400));
    f.ask_and_step();
    f.relaunch(GPU);
    // A purpose whose mode is off never calls `resume`, and nothing starts by itself.
    assert!(lock(&f.models.worker).is_none() && f.requests().len() == 1);
    f.set(Fault::None);
    due(&f.folder("large.gguf"));
    f.models.resume();
    until("large", || f.models.ready());
    f.relaunch(GPU);
    assert!(f.models.ready());
    f.models.resume();
    assert!(lock(&f.models.worker).is_none(), "it is complete");
}

#[test]
fn a_launch_waits_for_the_lock_of_the_process_before_it() {
    let f = Fixture::new(1000, GPU);
    let lock = asset::writer(&f.models.shared.folder).unwrap();
    thread::scope(|scope| {
        let step = scope.spawn(|| f.ask_and_step());
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(200) {
            assert!(!step.is_finished() && !f.retrying());
            pause();
        }
        assert_eq!(f.requests(), []);
        drop(lock);
        assert_eq!(step.join().unwrap(), None);
    });
    assert!(f.models.ready());
}

#[test]
fn a_stopped_attempt_sends_nothing_more_and_keeps_its_failures() {
    let f = Fixture::new(1000, GPU);
    f.set(Fault::Status(503, ""));
    f.ask_and_step();
    due(&f.folder("large.gguf"));
    f.set(Fault::Offline);
    lock(&f.served).requests.clear();
    let writer = asset::writer(&f.models.shared.folder).unwrap();
    thread::scope(|scope| {
        let step = scope.spawn(|| f.step());
        until("the attempt", || !f.retrying());
        f.models.stop().unwrap();
        drop(writer);
        assert_eq!(step.join().unwrap(), None);
    });
    let served = lock(&f.served);
    assert!(!(served.requests.iter()).any(|(path, ..)| path.contains("large")));
    assert_eq!(f.failures("large.gguf"), 1);
}

#[test]
fn summaries_switch_between_local_models_and_an_api_only_when_asked() {
    use crate::language::api::Api;
    use crate::language::api::tests::{Server, refuses, said};
    use crate::language::choice::{Engine, ModelChoice};

    let f = Fixture::new(LONG, WEAK);
    f.ask_and_step();
    f.requests();
    let folder = f.dir.path().join("api");
    let launch = || {
        let api = Arc::new(Api::load(folder.clone()));
        ModelChoice::with(f.purpose, open(&f.dir, f.purpose, &f.root, WEAK), api)
    };
    let model = launch();
    assert!(!model.choose_api().unwrap(), "nothing to choose yet");
    // A failed check leaves the local model at work.
    let wrong = Server::chat(&["m"], |_| refuses(401, "no"));
    let (names, problem) = model.connect(&wrong.root, None, "m").unwrap();
    assert!(names == ["m"] && problem.is_some());
    let local = |model: &ModelChoice| {
        let (overview, api) = model.overview();
        assert!(api.is_none_or(|api| !api.chosen));
        overview.installed.unwrap().name
    };
    assert_eq!(local(&model), "small.gguf");

    let answer = r#"{"sentences":[],"keywords":[]}"#;
    let server = Server::chat(&["m"], move |_| said(answer));
    assert!(model.connect(&server.root, None, "").unwrap().1.is_none());
    let through_api = |model: &ModelChoice| {
        assert!(model.ready_or_request());
        assert!(model.overview().1.unwrap().chosen);
        assert!(matches!(model.open(&Cancel::default()), Ok(Engine::Api(_))));
    };
    through_api(&model);
    // The next launch goes on through it and fetches nothing.
    let model = launch();
    through_api(&model);
    assert_eq!(f.requests(), []);
    assert!(!model.disconnect().unwrap(), "it is in use");
    // A choice that fails changes nothing.
    assert!(model.choose_local("large.gguf").is_err(), "not installed");
    through_api(&model);
    model.choose_local("small.gguf").unwrap();
    assert!(model.ready() && local(&model) == "small.gguf");
    assert!(f.requests().is_empty());
    assert!(model.choose_api().unwrap());
    through_api(&model);
    model.choose_local("small.gguf").unwrap();
    assert!(model.disconnect().unwrap() && model.overview().1.is_none());
}

#[test]
fn an_api_needs_no_model_but_the_person_can_still_download_one() {
    use crate::language::api::Api;
    use crate::language::api::tests::{Server, said};
    use crate::language::choice::ModelChoice;

    let f = Fixture::new(1000, WEAK);
    let api = Arc::new(Api::load(f.dir.path().join("api")));
    let local = open(&f.dir, f.purpose, &f.root, WEAK);
    let model = ModelChoice::with(f.purpose, local, api);
    let server = Server::chat(&["m"], |_| said(r#"{"sentences":[],"keywords":[]}"#));
    assert!(model.connect(&server.root, None, "").unwrap().1.is_none());
    assert!(model.ready_or_request());
    model.ask();
    assert_eq!(model.local.shared.step(), None);
    assert_eq!(f.requests(), []);
    model.local.fetch("small.gguf").unwrap();
    until("small", || model.local.ready());
    assert!(model.overview().1.unwrap().chosen);
}

#[test]
fn a_retry_skips_the_saved_wait_but_not_its_count() {
    let f = Fixture::new(1000, GPU);
    f.models.retry().unwrap();
    until("the first download", || f.models.ready());
    let f = Fixture::new(1000, GPU);
    f.set(Fault::Status(429, "Retry-After: 9999\r\n"));
    f.models.request();
    until("the wait", || f.retrying());
    f.set(Fault::Status(500, ""));
    f.models.retry().unwrap();
    until("the second failure", || f.retrying());
    assert_eq!(f.failures("large.gguf"), 2);
    let left = asset::wait(&f.folder("large.gguf"), false).unwrap();
    assert!(left > Duration::from_secs(290) && left <= Duration::from_secs(300));
    f.set(Fault::None);
    f.models.retry().unwrap();
    until("the download", || f.models.ready());
}

#[test]
fn a_damaged_install_is_replaced_and_cancellation_leaves_it() {
    let f = Fixture::new(1000, GPU);
    f.models.request();
    until("large", || f.models.ready());
    let cancel = Cancel::default();
    cancel.cancel();
    assert!(f.models.open(&cancel).unwrap().is_none());
    assert!(f.models.ready());
    let file = f.folder("large.gguf").join("large.gguf");
    fs::write(&file, vec![0; 1001]).unwrap();
    f.requests();
    assert!(f.models.open(&Cancel::default()).is_err());
    until("the repair", || {
        f.models.ready() && f.models.open(&Cancel::default()).is_ok()
    });
    assert_eq!(f.requests(), [("large.gguf".into(), 0)]);
    assert!(lock(&f.models.shared.state).held.is_empty());
}

#[test]
fn a_damaged_choice_comes_back_into_use_after_its_repair() {
    let f = Fixture::new(1000, WEAK);
    for id in ["large.gguf", "small.gguf"] {
        f.models.fetch(id).unwrap();
        until(id, || f.presence(id) == Presence::Installed);
    }
    f.models.choose("large.gguf").unwrap();
    f.set(Fault::Offline);
    fs::write(f.folder("large.gguf").join("large.gguf"), vec![0; 1001]).unwrap();
    assert!(f.models.open(&Cancel::default()).is_err());
    // Another one stands in for it meanwhile.
    assert_eq!(f.installed(), Some("small.gguf"));
    let stand_in = f.models.open(&Cancel::default()).unwrap().unwrap();
    assert_eq!(stand_in.id, "small.gguf");
    assert_eq!(f.choice().unwrap(), "large.gguf");
    f.set(Fault::None);
    f.models.fetch("large.gguf").unwrap();
    until("the repair", || f.installed() == Some("large.gguf"));
}

/// Downloads a model of the catalog from Hugging Face and runs it on Vulkan, then on the CPU:
///
/// ```text
/// FERMATA_MODELS=<disposable folder> FERMATA_MODEL=<id> \
///   node tools/dev/run.mjs cargo test -p fermata catalog_model -- --ignored --nocapture
/// ```
///
/// Kill it during the transfer and run it again to resume. A folder that already holds the
/// verified file sends no request. A release build looks for the bundled programs beside it.
#[test]
#[ignore = "downloads gigabytes"]
fn a_catalog_model_downloads_and_runs_on_both_devices() {
    use super::super::{Device, Session, catalog};
    use fermata_core::language::{Model, Request};

    let folder = PathBuf::from(std::env::var_os("FERMATA_MODELS").expect("set FERMATA_MODELS"));
    let id = std::env::var("FERMATA_MODEL").expect("set FERMATA_MODEL");
    let purpose = [&catalog::SUMMARY, &catalog::TRANSLATION]
        .into_iter()
        .find(|purpose| purpose.find(&id).is_some())
        .expect("a model of the catalog");
    let entry = purpose.find(&id).unwrap();
    let models = Models::new(&folder, purpose);
    let pc = models.shared.pc();
    println!("{pc:?}, recommended {}", purpose.recommended(pc).name);
    let part = fs::metadata((models.shared.folder(entry)).join(format!("{}.part", entry.pin.file)));
    println!(
        "starts at {} of {}",
        part.map_or(0, |m| m.len()),
        entry.pin.size
    );
    let start = Instant::now();
    let mut wait = None;
    fs::create_dir_all(models.shared.folder(entry)).unwrap();
    let events = crate::diagnostics::capture(|| wait = models.shared.step());
    assert!(wait.is_none(), "next attempt in {wait:?} after {events:?}");
    println!("installed after {:.1?}", start.elapsed());
    let start = Instant::now();
    let opened = models.open(&Cancel::default()).unwrap().unwrap();
    assert_eq!((opened.id, opened.sha256), (entry.id, entry.pin.sha256));
    println!("verified in {:.1?}", start.elapsed());
    let prompt = "<|turn>user\nReply in JSON. Put one short Korean sentence about the weather in \
                  `text`.<turn|>\n<|turn>model\n";
    let schema = serde_json::json!({
        "type": "object",
        "properties": {"text": {"type": "string", "maxLength": 60}},
        "required": ["text"],
    });
    let runtime = Runtime::bundled().unwrap();
    let cancel = Cancel::default();
    assert_eq!(runtime.device(&cancel), Ok(Device::Vulkan));
    for device in [Device::Vulkan, Device::Cpu] {
        let start = Instant::now();
        let server = runtime.start(&opened.gguf, 2048, &cancel, device).unwrap();
        let mut session = Session {
            server,
            context: 2048,
        };
        session.verify().unwrap();
        let loaded = start.elapsed();
        let reply = session.generate(&Request {
            prompt,
            json_schema: &schema,
            temperature: Some(0.),
            top_k: Some(1),
            top_p: Some(1.),
            seed: Some(42),
            output_tokens: 128,
        });
        assert!(
            reply.unwrap()["text"]
                .as_str()
                .is_some_and(|t| !t.is_empty())
        );
        println!(
            "{device:?} loaded in {loaded:.1?}, replied by {:.1?}",
            start.elapsed()
        );
    }
}
