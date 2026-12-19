//! The comment coverage check of the roadmap: reads public past broadcasts anonymously as a first
//! setlist collection, paced like the app in the foreground, and saves what it finds into a
//! disposable Archive. Stops at the first throttling.
//!
//! `run <empty folder> <video-id>...` prints aggregates only: how often extra pages were read,
//! how many they cost, how often they found a qualifying source that page one lacked, incomplete
//! reads, requests, bytes and time. Keep the folder and the video IDs out of commits: the Archive
//! holds other people's comments.

use std::env::args;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use fermata_core::archive::{Archive, Channel, Item, SourceId};
use fermata_core::index::Workspace;
use fermata_core::queue::Context;
use fermata_core::queue::setlists::{Outcome, read_and_save};
use fermata_core::youtube::setlists::{Failed, Fetch, Http, Refused, Request, Stats};
use jiff::Timestamp;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

/// The InnerTube pacer's foreground spacing.
const SPACING: Duration = Duration::from_secs(30);

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    match args.split_first() {
        Some((run, rest)) if run == "run" && rest.len() >= 2 => {
            run_check(Path::new(&rest[0]), &rest[1..])
        }
        _ => Err("usage: setlist-check run <empty folder> <video-id>...".into()),
    }
}

/// Sends anonymously, at most one request per [`SPACING`].
struct Paced {
    http: Http,
    last: Option<Instant>,
}

impl Fetch for Paced {
    fn send(
        &mut self,
        request: &Request,
        context: Context,
    ) -> std::result::Result<String, Refused> {
        if context != Context::Anonymous {
            return Err(Refused::SignedOut);
        }
        if let Some(wait) = self.last.map(|last| SPACING.saturating_sub(last.elapsed())) {
            #[expect(
                clippy::disallowed_methods,
                reason = "spaces requests like the app's pacer"
            )]
            thread::sleep(wait);
        }
        self.last = Some(Instant::now());
        self.http.send(request)
    }

    fn signed_in(&self) -> bool {
        false
    }

    fn expired(&mut self) -> bool {
        false
    }

    fn limited(&mut self, _: Context) {}
}

fn run_check(root: &Path, videos: &[String]) -> Result {
    fs::create_dir_all(root)?;
    if fs::read_dir(root)?.next().is_some() {
        return Err(format!("{} is not empty", root.display()).into());
    }
    let mut archive = Archive::create(root.join("archive"))?;
    let mut workspace = Workspace::open(root.join("workspace.sqlite"))?;
    let channel = Channel::new("Broadcasters", Vec::new());
    let _ = archive.create_channel(&channel, &mut workspace)?;
    let mut items = Vec::new();
    for video in videos {
        let item = Item::new("Broadcast", Some(SourceId::youtube(video.as_str())));
        let _ = archive.create_item(channel.id(), &item, None, &[], &mut workspace)?;
        items.push(item.id());
    }
    let archive = Mutex::new(archive);
    let workspace = Mutex::new(workspace);
    let mut fetch = Paced {
        http: Http::default(),
        last: None,
    };
    let start = Instant::now();
    let mut total = Stats::default();
    let (mut read, mut extra, mut found, mut high, mut incomplete, mut sources) =
        (0, 0, 0, 0, 0, 0);
    for item in items {
        let mut stats = Stats::default();
        let (outcome, _) = read_and_save(
            &archive,
            &workspace,
            item,
            true,
            Context::Anonymous,
            &mut fetch,
            Timestamp::now(),
            &mut stats,
        );
        total.requests += stats.requests;
        total.bytes += stats.bytes;
        total.pages += stats.pages;
        total.extra_pages += stats.extra_pages;
        total.reply_pages += stats.reply_pages;
        match outcome {
            Outcome::Done { high: strong } => {
                read += 1;
                high += usize::from(strong);
                extra += usize::from(stats.extra_pages > 0);
                found += usize::from(stats.extra_found);
                sources += lock(&archive)
                    .catalog()
                    .music
                    .sources
                    .get(&item)
                    .map_or(0, |s| s.sources().len());
            }
            Outcome::Failed(Failed::Limited(status)) => {
                println!("throttled ({status:?}); stopped");
                incomplete += 1;
                break;
            }
            outcome => {
                println!("incomplete: {}", kind(&outcome));
                incomplete += 1;
            }
        }
    }
    println!("broadcasts read: {read}; incomplete: {incomplete}");
    println!("with a high-confidence source: {high}; sources saved: {sources}");
    println!(
        "extra pages read for {extra} of {read} ({} pages); found a qualifying source there: {found}",
        total.extra_pages
    );
    println!(
        "requests: {}; comment pages: {}; reply pages: {}; bytes: {}; time: {} s",
        total.requests,
        total.pages,
        total.reply_pages,
        total.bytes,
        start.elapsed().as_secs()
    );
    Ok(())
}

fn kind(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Failed(Failed::Unavailable) => "unavailable",
        Outcome::Failed(Failed::SignInRequired | Failed::Expired | Failed::NotEntitled) => {
            "sign-in"
        }
        Outcome::Failed(Failed::Unreadable(_)) => "unreadable",
        Outcome::Failed(Failed::Status(_) | Failed::Network(_)) => "network",
        Outcome::Failed(Failed::Storage(_)) => "storage",
        _ => "other",
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
