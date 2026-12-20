use std::fs;
use std::net::TcpListener;
use std::thread;
use std::time::Instant;

use fermata_core::language::{Model, Request};
use serde_json::{Value, json};

use super::*;

pub(super) struct Fixture {
    folder: tempfile::TempDir,
    pub(super) runtime: Runtime,
    pub(super) model: PathBuf,
}

impl Fixture {
    pub(super) fn new(scenario: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let script = folder.path().join(format!("{scenario}.mjs"));
        fs::write(&script, include_str!("fake.mjs")).unwrap();
        let model = folder.path().join("test model.gguf");
        fs::write(&model, []).unwrap();
        let runtime = Runtime {
            program: process::bundled(&crate::tools::bundled_folder(), "deno").unwrap(),
            fake: Some(script),
            // Generous for Deno's start under a parallel test load.
            limits: Limits {
                detect: Duration::from_secs(60),
                start: Duration::from_secs(60),
                request: Duration::from_secs(60),
            },
        };
        Self {
            folder,
            runtime,
            model,
        }
    }

    fn events(&self) -> String {
        fs::read_to_string(self.folder.path().join("events")).unwrap_or_default()
    }

    fn run(&self, cancel: &Cancel) -> Result<Done<Vec<Value>>> {
        let chunks = ["chunk1", "chunk2", "merge1", "merge2"];
        self.runtime.run(&self.model, 256, cancel, |session, _| {
            assert_eq!(session.tokens("Hello")?, 2);
            chunks
                .iter()
                .map(|prompt| session.generate(&request(prompt, &json!({"type":"string"}))))
                .collect()
        })
    }

    fn stopped(&self) {
        for port in self
            .events()
            .lines()
            .filter_map(|line| line.parse::<u16>().ok())
        {
            assert!(
                TcpListener::bind(("127.0.0.1", port)).is_ok(),
                "still listening on {port}"
            );
        }
    }
}

fn request<'a>(prompt: &'a str, json_schema: &'a Value) -> Request<'a> {
    Request {
        prompt,
        json_schema,
        temperature: 0.,
        top_p: 1.,
        top_k: 1,
        seed: 42,
        output_tokens: 32,
    }
}

fn on_cpu(fallback: Option<Error>) -> Result<Done<Vec<Value>>> {
    Ok(Done {
        value: vec![json!("none"); 4],
        device: Device::Cpu,
        fallback,
    })
}

#[test]
fn the_bundled_server_is_the_pinned_build_and_lists_devices() {
    let runtime = Runtime::bundled().unwrap();
    let output = process::command(&runtime.program)
        .arg("--version")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr) + String::from_utf8_lossy(&output.stdout);
    let (tag, commit) = BUILD.split_once('-').unwrap();
    let build = format!("(build {}, commit {commit})", &tag[1..]);
    assert!(text.contains(&build), "{text}");
    assert!(runtime.device(&Cancel::default()).is_ok());
}

#[test]
fn no_device_or_failed_enumeration_runs_one_offline_cpu_child_for_all_requests() {
    for (scenario, fallback) in [("cpu", None), ("enumerate", Some(Error::Backend))] {
        let f = Fixture::new(scenario);
        assert_eq!(f.run(&Cancel::default()), on_cpu(fallback), "{scenario}");
        assert_eq!(f.events().lines().count(), 6);
        f.stopped();
    }
}

#[test]
fn crash_during_merge_restarts_at_chunk_one_on_cpu() {
    let f = Fixture::new("merge");
    assert_eq!(f.run(&Cancel::default()), on_cpu(Some(Error::Backend)));
    let events = f.events();
    let calls: Vec<_> = events
        .lines()
        .filter(|line| line.parse::<u16>().is_err())
        .collect();
    assert_eq!(calls.len(), 10);
    for (attempt, device) in calls.chunks(5).zip(["Vulkan0", "none"]) {
        assert_eq!(attempt[0], format!("{device} {}", f.model.display()));
        assert_eq!(attempt[1..], ["chunk1", "chunk2", "merge1", "merge2"]);
    }
    f.stopped();
}

#[test]
fn only_backend_failures_retry_and_only_once() {
    for (scenario, error) in [
        ("version", Error::WrongVersion),
        ("malformed", Error::Protocol),
        ("limit", Error::OutputLimit),
        ("cap", Error::OutputLimit),
        ("reject", Error::Rejected),
        ("crash", Error::Backend),
    ] {
        let f = Fixture::new(scenario);
        assert_eq!(f.run(&Cancel::default()), Err(error), "{scenario}");
        assert_eq!(f.events().matches("Vulkan0 ").count(), 1);
        assert_eq!(
            f.events().matches("none ").count(),
            usize::from(scenario == "crash")
        );
        f.stopped();
    }
}

#[test]
fn hung_inference_times_out_and_reaps_both_attempts() {
    let mut f = Fixture::new("hang");
    f.runtime.limits.request = Duration::from_secs(2);
    assert_eq!(f.run(&Cancel::default()), Err(Error::Timeout));
    assert_eq!(f.events().matches("chunk1").count(), 2);
    f.stopped();
}

#[test]
fn cancel_during_shaders_and_quit_during_generation_do_not_retry() {
    for (scenario, marker) in [("shaders", "Vulkan0 "), ("hang", "chunk1")] {
        let f = Fixture::new(scenario);
        let quit = Cancel::default();
        let cancel = quit.child();
        thread::scope(|scope| {
            let worker = scope.spawn(|| f.run(&cancel));
            let start = Instant::now();
            while !f.events().contains(marker) {
                assert!(start.elapsed() < Duration::from_secs(30));
                pause();
            }
            let stopping = Instant::now();
            if scenario == "shaders" {
                cancel.cancel()
            } else {
                quit.cancel()
            }
            assert_eq!(worker.join().unwrap(), Err(Error::Cancelled));
            assert!(stopping.elapsed() < Duration::from_secs(2));
        });
        assert!(!f.events().contains("none "));
        f.stopped();
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the fake child reports only through a file"
)]
fn pause() {
    thread::sleep(Duration::from_millis(10));
}

#[test]
fn a_context_that_llama_cpp_would_round_is_rejected_before_any_child() {
    let f = Fixture::new("cpu");
    let run = f
        .runtime
        .run(&f.model, 300, &Cancel::default(), |_, _| Ok(()));
    assert_eq!(run, Err(Error::InvalidInput));
    assert_eq!(f.events(), "");
}

#[test]
#[ignore = "requires Vulkan and FERMATA_SUMMARY_GGUF pointing to the verified local model"]
fn summary_citations_match_across_devices() {
    use fermata_core::archive::summary::{self, Passage, Row, RowId, Snapshot, Source};
    use fermata_core::summaries::{CONTEXT_TOKENS, generate};
    use std::num::NonZeroUsize;

    let path = PathBuf::from(std::env::var_os("FERMATA_SUMMARY_GGUF").unwrap());
    let runtime = Runtime::bundled().unwrap();
    let cancel = Cancel::default();
    let input = "00000000-0000-0000-0000-000000000001".parse().unwrap();
    let snapshot = Snapshot {
        item: "00000000-0000-0000-0000-000000000002".parse().unwrap(),
        input,
        source: Source::Caption {
            name: "subtitles.ja.srt".into(),
            sha256: "a".repeat(64),
        },
        passages: vec![Passage {
            version: input,
            rows: [
                "明日の配信は午後三時に始まります。",
                "新しいアルバムの発売日は五月十日です。",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, text)| Row {
                id: RowId::Cue(NonZeroUsize::new(i + 1).unwrap()),
                start: i as f64,
                end: (i + 1) as f64,
                text: text.into(),
            })
            .collect(),
        }],
    };
    let run = |device| {
        let server = runtime
            .start(&path, CONTEXT_TOKENS, &cancel, device)
            .unwrap();
        let mut session = Session {
            server,
            context: CONTEXT_TOKENS,
        };
        session.verify().unwrap();
        let record = generate(&snapshot, &mut session).unwrap().record(
            summary::Model {
                id: "test".into(),
                version: 1,
                sha256: "b".repeat(64),
            },
            summary::Runtime {
                tag: BUILD.into(),
                device: match device {
                    Device::Cpu => summary::Device::Cpu,
                    Device::Vulkan => summary::Device::Vulkan,
                },
            },
            jiff::Timestamp::UNIX_EPOCH,
        );
        record
            .claims
            .into_iter()
            .map(|claim| {
                assert!(claim.text.chars().any(|c| ('가'..='힣').contains(&c)));
                claim.evidence
            })
            .collect::<Vec<_>>()
    };
    let cpu = run(Device::Cpu);
    assert_eq!(cpu, run(Device::Vulkan));
    assert_eq!(
        cpu,
        [0..1, 1..2].map(|range| snapshot.passages[0].evidence(range).unwrap())
    );
}
