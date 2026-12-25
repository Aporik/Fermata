use std::fs;

use fermata_core::diagnostics::MusicAsset;
use rsa::sha2::{Digest, Sha256};
use serde_json::Value;

use super::super::catalog::{Entry, Purpose, Recommend};
use super::super::tests::Fixture as Server;
use super::*;
use crate::asset::{
    self,
    hub::{Hub, Pin},
};

const MODEL: &[u8] = b"a tiny model";

fn purpose() -> &'static Purpose {
    let entry = Entry {
        id: "tiny",
        version: 1,
        name: "Tiny",
        pin: Pin {
            repository: "maker/repository",
            revision: "0123",
            file: "tiny.gguf",
            size: MODEL.len() as u64,
            sha256: asset::hex(&Sha256::digest(MODEL)).leak(),
        },
        memory: 1,
        translator: None,
        gpu_only: None,
        recommend: Recommend::Always,
    };
    Box::leak(Box::new(Purpose {
        folder: "embedding",
        asset: MusicAsset::Embedding,
        resumes: false,
        probe: || (String::new(), Value::Null),
        models: vec![entry].leak(),
    }))
}

/// An embedder on the fake runtime, for a machine whose GPU has `own` memory of its own. No
/// address of the hub answers.
fn on(
    server: &Server,
    installed: Option<&[u8]>,
    own: fn(&str) -> u64,
) -> (tempfile::TempDir, Embedder) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("embedding/tiny-1");
    if let Some(bytes) = installed {
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("tiny.gguf"), bytes).unwrap();
    }
    let hub = Hub::local("http://127.0.0.1:9".into());
    let probe = || unreachable!("the model is the same on every PC");
    let models = Models::with(dir.path(), purpose(), hub, |_, _| Ok(()), probe);
    (dir, Embedder::with(models, Ok(server.runtime.clone()), own))
}

/// A ready embedder whose vectors tell texts apart by their length, and what it needs to stay.
pub(crate) fn working() -> (impl Drop, Embedder) {
    struct Kept(#[expect(dead_code, reason = "holds the files")] (Server, tempfile::TempDir));
    impl Drop for Kept {
        fn drop(&mut self) {}
    }
    let server = Server::new("embed");
    let (dir, embedder) = on(&server, Some(MODEL), |_| 0);
    (Kept((server, dir)), embedder)
}

/// An embedder with the model of [`working`] that never gets through the documents it is at.
pub(crate) fn busy() -> (impl Drop, Arc<Embedder>) {
    struct Kept {
        embedder: Arc<Embedder>,
        documents: Option<thread::JoinHandle<()>>,
        _files: (Server, tempfile::TempDir),
    }
    impl Drop for Kept {
        fn drop(&mut self) {
            self.embedder.stop();
            if let Some(documents) = self.documents.take() {
                let _ = documents.join();
            }
        }
    }
    let server = Server::new("embed-hang");
    let (dir, embedder) = on(&server, Some(MODEL), |_| 0);
    let embedder = Arc::new(embedder);
    let documents = embedder.clone();
    let handle = thread::spawn(move || {
        let _ = documents.embed_documents(&["a"], &Cancel::default());
    });
    let start = Instant::now();
    while !server.events().contains("embed none") {
        assert!(start.elapsed() < Duration::from_secs(60));
        thread::park_timeout(Duration::from_millis(10));
    }
    (
        Kept {
            embedder: embedder.clone(),
            documents: Some(handle),
            _files: (server, dir),
        },
        embedder,
    )
}

/// The starts by their device and the requests that the fake runtime saw.
fn seen(server: &Server) -> Vec<String> {
    (server.events().lines())
        .filter(|line| line.parse::<u16>().is_err())
        .map(|line| match line.strip_suffix("tiny.gguf") {
            Some(start) => start.split(' ').next().unwrap().to_owned(),
            None => line.to_owned(),
        })
        .collect()
}

#[test]
fn only_a_gpu_of_12_gb_with_free_memory_runs_it() {
    const GB: u64 = 1_000_000_000;
    assert!(suits(12 * GB, LEAST_FREE));
    assert!(!suits(12 * GB, LEAST_FREE - 1));
    assert!(!suits(8 * GB, u64::MAX));
    assert!(!suits(0, u64::MAX));
}

#[test]
fn a_query_and_batches_of_documents_run_on_the_cpu_beside_a_small_gpu() {
    let server = Server::new("embed");
    let (_dir, embedder) = on(&server, Some(MODEL), |_| 8_000_000_000);
    assert_eq!(embedder.status(), EmbeddingModelState::Ready);
    let cancel = Cancel::default();
    let query = "task: search result | query: 水族館";
    let vector = embedder.embed_query("水族館", &cancel).unwrap();
    assert_eq!(vector, [query.chars().count() as f32, 1.5]);

    let texts: Vec<String> = (0..20).map(|n| "あ".repeat(n)).collect();
    let vectors = embedder.embed_documents(&texts, &cancel).unwrap();
    let prefix = "title: none | text: ".len();
    let expected: Vec<_> = (0..20).map(|n| vec![(prefix + n) as f32, 1.5]).collect();
    assert_eq!(vectors, expected);
    assert_eq!(
        seen(&server),
        [
            "none".to_owned(),
            format!("embed none 1 {query}"),
            "embed none 16 title: none | text: ".to_owned(),
            format!("embed none 4 title: none | text: {}", "あ".repeat(16)),
        ]
    );

    let long = "あ".repeat(LONGEST + 9);
    let vectors = embedder.embed_documents(&[long], &cancel).unwrap();
    assert_eq!(vectors, [[(prefix + LONGEST) as f32, 1.5]]);
    embedder.stop();
    assert_eq!(embedder.embed_query("a", &cancel), Err(Error::Cancelled));
}

#[test]
fn a_roomy_gpu_runs_it_and_a_failure_there_continues_on_the_cpu() {
    for (scenario, devices) in [
        ("embed", &["Vulkan0"][..]),
        ("embed-crash", &["Vulkan0", "none"]),
    ] {
        let server = Server::new(scenario);
        let (_dir, embedder) = on(&server, Some(MODEL), |_| 16_000_000_000);
        let vectors = embedder.embed_documents(&["a"], &Cancel::default());
        assert_eq!(vectors.unwrap(), [[21.0, 1.5]], "{scenario}");
        let starts: Vec<_> = (seen(&server).into_iter())
            .filter(|line| !line.starts_with("embed"))
            .collect();
        assert_eq!(starts, devices);
        assert!(embedder.is_ready());
    }
}

#[test]
fn a_broken_runtime_stays_failed_until_a_retry() {
    for scenario in ["embed-dead", "embed-short"] {
        let server = Server::new(scenario);
        let (_dir, embedder) = on(&server, Some(MODEL), |_| 0);
        assert!(embedder.embed_query("a", &Cancel::default()).is_err());
        assert_eq!(embedder.status(), EmbeddingModelState::Failed, "{scenario}");
        assert!(!embedder.is_ready());
        embedder.retry().unwrap();
        assert_eq!(embedder.status(), EmbeddingModelState::Ready);
    }
}

#[test]
fn an_unused_model_unloads_and_loads_again() {
    let server = Server::new("embed");
    let (_dir, mut embedder) = on(&server, Some(MODEL), |_| 0);
    Arc::get_mut(&mut embedder.0).unwrap().idle = Duration::ZERO;
    let start = Instant::now();
    // The thread unloads between two requests, whichever comes first.
    while seen(&server).iter().filter(|line| *line == "none").count() < 2 {
        assert!(start.elapsed() < Duration::from_secs(60));
        embedder.embed_query("a", &Cancel::default()).unwrap();
        thread::yield_now();
    }
}

#[test]
fn a_cancelled_caller_and_a_stop_return_at_once() {
    let server = Server::new("embed-hang");
    let (_dir, embedder) = on(&server, Some(MODEL), |_| 0);
    let cancel = Cancel::default();
    thread::scope(|scope| {
        let caller = scope.spawn(|| embedder.embed_query("a", &cancel));
        let start = Instant::now();
        while !server.events().contains("embed none") {
            assert!(start.elapsed() < Duration::from_secs(60));
            thread::park_timeout(Duration::from_millis(10));
        }
        let stopping = Instant::now();
        cancel.cancel();
        assert_eq!(caller.join().unwrap(), Err(Error::Cancelled));
        embedder.stop();
        assert!(stopping.elapsed() < Duration::from_secs(5));
    });
}

/// Waits until a search is in line for the model.
pub(crate) fn wait_for_query(embedder: &Embedder) {
    let start = Instant::now();
    while lock(&embedder.0.desk).queries.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(60));
        thread::park_timeout(Duration::from_millis(5));
    }
}

#[test]
fn a_search_gives_up_soon_behind_documents_and_at_once_for_the_next_search() {
    let (_kept, embedder) = busy();
    let start = Instant::now();
    let result = embedder.embed_query("a", &embedder.next_search());
    assert_eq!(result, Err(Error::Timeout));
    assert!(start.elapsed() < Duration::from_secs(5));

    let first = embedder.next_search();
    let start = Instant::now();
    embedder.next_search();
    assert_eq!(embedder.embed_query("a", &first), Err(Error::Cancelled));
    assert!(start.elapsed() < BUSY);
}

#[test]
fn nothing_downloads_until_asked_and_a_damaged_file_downloads_again() {
    let size = MODEL.len() as u64;
    let coming = |embedder: &Embedder| matches!(embedder.status(), EmbeddingModelState::Downloading { size: found, .. } if found == size);
    let server = Server::new("embed");
    let (dir, embedder) = on(&server, None, |_| 0);
    assert_eq!(
        embedder.status(),
        EmbeddingModelState::NotInstalled { size }
    );
    assert!(!embedder.is_ready());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    embedder.request();
    assert!(coming(&embedder));
    drop(embedder);
    drop(dir);

    let (_dir, embedder) = on(&server, Some(b"a tiny modem"), |_| 0);
    assert_eq!(embedder.status(), EmbeddingModelState::Ready);
    assert!(embedder.embed_query("a", &Cancel::default()).is_err());
    assert!(coming(&embedder));
    assert_eq!(server.events(), "");
}
