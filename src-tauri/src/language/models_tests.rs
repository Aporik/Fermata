//! Downloads from a local server that stands in for Hugging Face.
#[path = "models_tests_server.rs"]
mod server;

use super::*;
use fermata_core::diagnostics::{Event, MusicAsset, MusicDownload};
use server::{Fault, Served, body, purpose, serve};
use std::os::windows::fs::OpenOptionsExt;
use std::time::Instant;

/// Long enough that a break in the middle leaves headway.
const LONG: usize = 5 << 20;

struct Fixture {
    models: Models,
    purpose: &'static Purpose,
    served: Arc<Mutex<Served>>,
    root: String,
    dir: tempfile::TempDir,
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

impl Fixture {
    fn new(length: usize) -> Self {
        let purpose = purpose(length);
        let (root, served) = serve(purpose);
        let dir = tempfile::tempdir().unwrap();
        let models = open(&dir, purpose, &root);
        Self {
            models,
            purpose,
            served,
            root,
            dir,
        }
    }

    /// Another launch on the same folder.
    fn relaunch(&mut self) {
        self.stop();
        self.models = open(&self.dir, self.purpose, &self.root);
    }

    /// Stops the worker, which a paused server would hold up.
    fn stop(&self) {
        lock(&self.served).paused = false;
        self.models.stop().unwrap();
    }

    fn set(&self, fault: Fault) {
        lock(&self.served).fault = fault;
    }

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
        fs::read_to_string(self.dir.path().join("translation/choice")).ok()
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

fn open(dir: &tempfile::TempDir, purpose: &'static Purpose, root: &str) -> Models {
    let hub = Hub::local(root.into());
    Models::with(dir.path(), purpose, hub, |_, _| Ok(()), || Gpu::None)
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
    let f = Fixture::new(1000);
    let events = crate::diagnostics::capture(|| assert_eq!(f.ask_and_step(), None));
    assert!(matches!(
        events[..],
        [Event::MusicDownload(MusicDownload::Installed {
            asset: MusicAsset::Translation,
            old_version: None,
            new_version: 1,
            compressed_bytes: 1000,
            ..
        })]
    ));
    let opened = f.models.open(&Cancel::default()).unwrap().unwrap();
    assert!(opened.gguf.is_absolute());
    let entry = f.purpose.find("small.gguf").unwrap();
    assert_eq!(fs::read(&opened.gguf).unwrap(), body(entry));
    assert_eq!(opened.id, entry.id);
    assert!(!f.part("small.gguf").exists());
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
    for cut in [0, 500, 999] {
        let mut f = Fixture::new(1000);
        f.set(Fault::Cut(cut));
        let wait = f.ask_and_step().unwrap();
        assert!(wait <= asset::RETRY && wait > asset::RETRY - Duration::from_secs(5));
        assert_eq!(
            fs::metadata(f.part("small.gguf")).unwrap().len(),
            cut as u64
        );
        assert_eq!(f.requests(), [("small.gguf".into(), 0)]);
        assert_eq!(f.failures("small.gguf"), 0);
        assert!(!f.models.ready() && f.retrying());
        f.relaunch();
        // The saved wait holds across launches.
        assert!(f.step().is_some_and(|left| left <= asset::RETRY));
        assert_eq!(f.requests(), []);
        f.set(Fault::None);
        due(&f.folder("small.gguf"));
        assert_eq!(f.step(), None);
        assert_eq!(f.requests(), [("small.gguf".into(), cut as u64)]);
        assert!(f.models.open(&Cancel::default()).unwrap().is_some());
    }
}

#[test]
fn a_broken_transfer_that_made_headway_goes_on_in_the_same_attempt() {
    let f = Fixture::new(LONG);
    let step = 2 << 20;
    f.set(Fault::Cut(step));
    assert_eq!(f.ask_and_step(), None);
    let starts: Vec<_> = (f.requests().into_iter()).map(|(_, from)| from).collect();
    assert_eq!(starts, [0, step as u64, 2 * step as u64]);
}

#[test]
fn a_server_that_ignores_the_range_starts_the_file_over() {
    let f = Fixture::new(1000);
    f.set(Fault::Cut(600));
    f.ask_and_step();
    due(&f.folder("small.gguf"));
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
        let f = Fixture::new(1000);
        f.set(Fault::Cut(600));
        f.ask_and_step();
        due(&f.folder("small.gguf"));
        f.set(fault.clone());
        let events = crate::diagnostics::capture(|| {
            let left = f.step().unwrap().as_secs();
            assert!((wait - 5..=wait).contains(&left), "{fault:?}: {left}");
        });
        assert_eq!(events.len(), 1, "{fault:?}");
        assert_eq!(f.failures("small.gguf"), counted, "{fault:?}");
        let part = fs::metadata(f.part("small.gguf")).map_or(0, |m| m.len());
        assert_eq!(part, kept, "{fault:?}");
        assert!(!f.models.ready());
        // The next attempt finishes it.
        f.set(Fault::None);
        due(&f.folder("small.gguf"));
        assert_eq!(f.step(), None, "{fault:?}");
        assert!(f.models.ready());
    }
}

#[test]
fn low_disk_asks_only_for_the_missing_bytes_and_keeps_them() {
    let f = Fixture::new(1000);
    f.set(Fault::Cut(600));
    f.ask_and_step();
    let folder = f.folder("small.gguf");
    due(&folder);
    f.requests();
    let full = |_: &Path, needed| {
        assert_eq!(needed, 400);
        Err(io::ErrorKind::StorageFull.into())
    };
    let hub = Hub::local(f.root.clone());
    let models = Models::with(f.dir.path(), f.purpose, hub, full, || Gpu::None);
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
    assert_eq!(fs::metadata(f.part("small.gguf")).unwrap().len(), 600);
}

#[test]
fn the_first_model_is_used_at_once_and_later_ones_when_chosen() {
    let mut f = Fixture::new(1000);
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
    f.relaunch();
    assert_eq!(f.installed(), Some("large.gguf"));
    f.models.choose("small.gguf").unwrap();
    assert_eq!(f.installed(), Some("small.gguf"));
    f.relaunch();
    assert_eq!(f.installed(), Some("small.gguf"));
    assert_eq!(f.folders(), ["large.gguf-1", "small.gguf-1"]);
}

#[test]
fn a_model_in_use_without_a_choice_stays_in_use() {
    let mut f = Fixture::new(1000);
    f.models.fetch("huge.gguf").unwrap();
    until("the choice", || f.choice().is_some());
    f.stop();
    fs::remove_file(f.dir.path().join("translation/choice")).unwrap();
    f.relaunch();
    f.models.fetch("small.gguf").unwrap();
    until("small", || f.presence("small.gguf") == Presence::Installed);
    f.relaunch();
    assert_eq!(f.installed(), Some("huge.gguf"));
}

#[test]
fn a_removed_model_stays_for_the_run_that_holds_it() {
    let f = Fixture::new(1000);
    for id in ["small.gguf", "large.gguf"] {
        f.models.fetch(id).unwrap();
        until(id, || f.presence(id) == Presence::Installed);
    }
    f.models.choose("small.gguf").unwrap();
    let first = f.models.open(&Cancel::default()).unwrap().unwrap();
    let second = f.models.open(&Cancel::default()).unwrap().unwrap();
    f.models.remove("small.gguf").unwrap();
    assert_eq!(f.presence("small.gguf"), Presence::Absent);
    assert_eq!(f.installed(), Some("large.gguf"));
    assert_eq!(f.choice().unwrap(), "large.gguf");
    assert!(f.models.choose("small.gguf").is_err());
    let next = f.models.open(&Cancel::default()).unwrap().unwrap();
    assert!(next.gguf.ends_with("large.gguf"));
    drop(first);
    f.step();
    assert!(second.gguf.exists());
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
    let f = Fixture::new(LONG);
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
    let f = Fixture::new(LONG);
    lock(&f.served).paused = true;
    f.models.fetch("large.gguf").unwrap();
    f.until_half("large.gguf");
    f.models.cancel("large.gguf").unwrap();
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
fn a_cancel_after_the_download_is_done_keeps_the_model() {
    let f = Fixture::new(1000);
    f.ask_and_step();
    f.models.cancel("small.gguf").unwrap();
    assert_eq!(f.presence("small.gguf"), Presence::Installed);
    assert_eq!(f.installed(), Some("small.gguf"));
    assert_eq!(f.choice().unwrap(), "small.gguf");
    f.models.remove("small.gguf").unwrap();
    assert_eq!(f.presence("small.gguf"), Presence::Absent);
}

#[test]
fn a_deletion_that_a_program_blocks_is_tried_again() {
    let f = Fixture::new(1000);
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
    let mut f = Fixture::new(1000);
    f.ask_and_step();
    // Quitting never lets go of it.
    let _run = f.models.open(&Cancel::default()).unwrap().unwrap();
    f.models.remove("small.gguf").unwrap();
    f.stop();
    assert_eq!(f.folders(), ["small.gguf-1"]);
    f.relaunch();
    assert!(f.folders().is_empty() && !f.models.ready());
    assert_eq!(f.presence("small.gguf"), Presence::Absent);
}

#[test]
fn a_launch_deletes_a_cancelled_download_instead_of_resuming_it() {
    let mut f = Fixture::new(LONG);
    lock(&f.served).paused = true;
    f.models.fetch("large.gguf").unwrap();
    f.until_half("large.gguf");
    let held = f.hold(f.part("large.gguf"));
    f.models.cancel("large.gguf").unwrap();
    f.stop();
    f.requests();
    // A launch that cannot delete it yet does not resume it either.
    f.relaunch();
    assert_eq!(f.step(), Some(asset::RETRY));
    assert_eq!(f.presence("large.gguf"), Presence::Absent);
    assert_eq!(f.folders(), ["large.gguf-1"]);
    f.models.resume();
    drop(held);
    // Wakes the worker as the end of its wait would.
    let shared = &f.models.shared;
    shared.notify(&mut lock(&shared.state));
    until("the cleanup", || f.folders().is_empty());
    assert_eq!(f.requests(), []);
}

#[test]
fn a_download_after_a_removal_lasts_through_a_launch() {
    let mut f = Fixture::new(1000);
    f.ask_and_step();
    let run = f.models.open(&Cancel::default()).unwrap().unwrap();
    f.models.remove("small.gguf").unwrap();
    f.models.fetch("small.gguf").unwrap();
    drop(run);
    f.relaunch();
    assert_eq!(f.installed(), Some("small.gguf"));
}

#[test]
fn a_removal_that_cannot_be_noted_changes_nothing() {
    let f = Fixture::new(1000);
    f.ask_and_step();
    fs::create_dir(f.folder("small.gguf").join(REMOVED)).unwrap();
    assert!(f.models.remove("small.gguf").is_err());
    assert_eq!(f.presence("small.gguf"), Presence::Installed);
    assert_eq!(f.installed(), Some("small.gguf"));
    assert_eq!(f.choice().unwrap(), "small.gguf");
}

#[test]
fn a_launch_deletes_only_folders_that_the_catalog_does_not_name() {
    let mut f = Fixture::new(1000);
    f.ask_and_step();
    let folder = f.dir.path().join("translation");
    for old in ["small.gguf-0", "retired-1"] {
        fs::create_dir(folder.join(old)).unwrap();
        fs::write(folder.join(old).join("old.gguf"), "old").unwrap();
    }
    f.relaunch();
    assert_eq!(f.folders(), ["small.gguf-1"]);
    assert_eq!(f.installed(), Some("small.gguf"));
    assert_eq!(f.choice().unwrap(), "small.gguf");
    assert!(folder.join("writer.lock").exists());
}

#[test]
fn a_choice_whose_file_is_gone_gives_way_to_the_model_on_its_way() {
    let mut f = Fixture::new(1000);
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
    f.relaunch();
    assert_eq!(f.models.wanted().name, "huge.gguf");
    f.set(Fault::None);
    f.models.retry().unwrap();
    until("the choice", || f.choice().as_deref() == Some("huge.gguf"));
    assert_eq!(f.installed(), Some("huge.gguf"));
    assert_eq!(f.folders(), ["huge.gguf-1"]);
}

#[test]
fn a_download_that_cannot_begin_shows_as_failed_until_a_retry() {
    let f = Fixture::new(1000);
    // Takes the place of the model's folder.
    fs::create_dir(f.dir.path().join("translation")).unwrap();
    fs::write(f.folder("small.gguf"), "").unwrap();
    f.models.request();
    until("the failure", || f.retrying());
    fs::remove_file(f.folder("small.gguf")).unwrap();
    f.models.retry().unwrap();
    until("small", || f.installed() == Some("small.gguf"));
}

#[test]
fn the_last_model_leaves_no_choice() {
    let mut f = Fixture::new(1000);
    f.ask_and_step();
    f.models.remove("small.gguf").unwrap();
    assert!(!f.models.ready() && f.choice().is_none());
    assert!(f.folders().is_empty());
    f.relaunch();
    assert_eq!(f.presence("small.gguf"), Presence::Absent);
}

#[test]
fn a_run_asks_for_the_recommended_model_only_while_nothing_is_here_or_coming() {
    let f = Fixture::new(1000);
    assert_eq!(f.models.wanted().name, "small.gguf");
    assert_eq!(f.models.overview().recommended.name, "small.gguf");
    f.models.request();
    until("small", || f.installed() == Some("small.gguf"));

    let f = Fixture::new(1000);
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
    let f = Fixture::new(1000);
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
    let mut f = Fixture::new(1000);
    f.models.resume();
    assert!(lock(&f.models.worker).is_none(), "nothing was asked for");
    f.set(Fault::Cut(400));
    f.ask_and_step();
    f.relaunch();
    // Nothing starts by itself.
    assert!(lock(&f.models.worker).is_none() && f.requests().len() == 1);
    f.set(Fault::None);
    due(&f.folder("small.gguf"));
    f.models.resume();
    until("small", || f.models.ready());
    f.relaunch();
    assert!(f.models.ready());
    f.models.resume();
    assert!(lock(&f.models.worker).is_none(), "it is complete");
}

#[test]
fn a_launch_waits_for_the_lock_of_the_process_before_it() {
    let f = Fixture::new(1000);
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
    let f = Fixture::new(1000);
    f.set(Fault::Status(503, ""));
    f.ask_and_step();
    due(&f.folder("small.gguf"));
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
    assert!(!(served.requests.iter()).any(|(path, ..)| path.contains("small")));
    assert_eq!(f.failures("small.gguf"), 1);
}

#[test]
fn translation_switches_between_local_models_and_an_api_only_when_asked() {
    use crate::language::api::Api;
    use crate::language::api::tests::{Server, refuses, said};
    use crate::language::choice::ModelChoice;

    let f = Fixture::new(LONG);
    f.ask_and_step();
    f.requests();
    let folder = f.dir.path().join("api");
    let launch = || {
        let local = open(&f.dir, f.purpose, &f.root);
        ModelChoice::with(local, Api::load(folder.clone()))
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

    let server = Server::chat(&["m"], |_| said("안녕하세요"));
    assert!(model.connect(&server.root, None, "").unwrap().1.is_none());
    let through_api = |model: &ModelChoice| {
        model.request();
        assert!(model.ready() && model.connection().is_some());
        assert!(model.overview().1.unwrap().chosen);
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

    let f = Fixture::new(1000);
    let api = Api::load(f.dir.path().join("api"));
    let model = ModelChoice::with(open(&f.dir, f.purpose, &f.root), api);
    let server = Server::chat(&["m"], |_| said("안녕하세요"));
    assert!(model.connect(&server.root, None, "").unwrap().1.is_none());
    model.request();
    model.ask();
    assert!(model.ready());
    assert_eq!(model.local.shared.step(), None);
    assert_eq!(f.requests(), []);
    model.local.fetch("small.gguf").unwrap();
    until("small", || model.local.ready());
    assert!(model.overview().1.unwrap().chosen);
}

#[test]
fn a_retry_skips_the_saved_wait_but_not_its_count() {
    let f = Fixture::new(1000);
    f.models.retry().unwrap();
    until("the first download", || f.models.ready());
    let f = Fixture::new(1000);
    f.set(Fault::Status(429, "Retry-After: 9999\r\n"));
    f.models.request();
    until("the wait", || f.retrying());
    f.set(Fault::Status(500, ""));
    f.models.retry().unwrap();
    until("the second failure", || f.retrying());
    assert_eq!(f.failures("small.gguf"), 2);
    let left = asset::wait(&f.folder("small.gguf"), false).unwrap();
    assert!(left > Duration::from_secs(290) && left <= Duration::from_secs(300));
    f.set(Fault::None);
    f.models.retry().unwrap();
    until("the download", || f.models.ready());
}

#[test]
fn a_damaged_install_is_replaced_and_cancellation_leaves_it() {
    let f = Fixture::new(1000);
    f.models.request();
    until("small", || f.models.ready());
    let cancel = Cancel::default();
    cancel.cancel();
    assert!(f.models.open(&cancel).unwrap().is_none());
    assert!(f.models.ready());
    let file = f.folder("small.gguf").join("small.gguf");
    fs::write(&file, vec![0; 1000]).unwrap();
    f.requests();
    assert!(f.models.open(&Cancel::default()).is_err());
    until("the repair", || {
        f.models.ready() && f.models.open(&Cancel::default()).is_ok()
    });
    assert_eq!(f.requests(), [("small.gguf".into(), 0)]);
    assert!(lock(&f.models.shared.state).held.is_empty());
}

#[test]
fn a_damaged_choice_comes_back_into_use_after_its_repair() {
    let f = Fixture::new(1000);
    for id in ["large.gguf", "small.gguf"] {
        f.models.fetch(id).unwrap();
        until(id, || f.presence(id) == Presence::Installed);
    }
    f.models.choose("large.gguf").unwrap();
    f.set(Fault::Offline);
    fs::write(f.folder("large.gguf").join("large.gguf"), vec![0; 1001]).unwrap();
    assert!(f.models.open(&Cancel::default()).is_err());
    assert_eq!(f.installed(), Some("small.gguf"));
    let stand_in = f.models.open(&Cancel::default()).unwrap().unwrap();
    assert_eq!(stand_in.id, "small.gguf");
    assert_eq!(f.choice().unwrap(), "large.gguf");
    f.set(Fault::None);
    f.models.fetch("large.gguf").unwrap();
    until("the repair", || f.installed() == Some("large.gguf"));
}

/// Downloads a translation model of the catalog from Hugging Face and runs it on Vulkan, then on
/// the CPU:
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
    use super::super::{Device, Runtime, catalog::TRANSLATION};
    use fermata_core::translation::{Glossary, Message, translate};

    let folder = PathBuf::from(std::env::var_os("FERMATA_MODELS").expect("set FERMATA_MODELS"));
    let id = std::env::var("FERMATA_MODEL").expect("set FERMATA_MODEL");
    let entry = TRANSLATION.find(&id).expect("a model of the catalog");
    let models = Models::new(&folder, &TRANSLATION);
    println!("{:?}", models.overview().gpu);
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
    assert_eq!(opened.id, entry.id);
    println!("verified in {:.1?}", start.elapsed());
    let message = Message::talk("今日は空がきれいですね。", &Glossary::default()).unwrap();
    let sources: Vec<_> = message.sources().collect();
    let runtime = Runtime::translator(Program::bundled().unwrap());
    let cancel = Cancel::default();
    assert_eq!(runtime.program.device(&cancel), Ok(Device::Vulkan));
    for device in [Device::Vulkan, Device::Cpu] {
        let start = Instant::now();
        let mut session = runtime.load(&opened.gguf, 2048, &cancel, device).unwrap();
        let loaded = start.elapsed();
        let mut korean = None;
        let answered = translate(
            &mut session,
            entry.translator.unwrap(),
            &sources,
            |answers| {
                korean = answers.into_iter().next().unwrap().1;
            },
        );
        answered.unwrap();
        assert!(korean.is_some());
        println!(
            "{device:?} loaded in {loaded:.1?}, replied by {:.1?}",
            start.elapsed()
        );
    }
}
