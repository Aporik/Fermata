use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::Instant;

use serde_json::json;

use super::*;

struct Fixture {
    folder: tempfile::TempDir,
    runtime: Runtime,
    model: PathBuf,
}

impl Fixture {
    fn new(scenario: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let script = folder.path().join(format!("{scenario}.mjs"));
        fs::write(&script, include_str!("fake.mjs")).unwrap();
        let model = folder.path().join("test model.gguf");
        fs::write(&model, []).unwrap();
        let runtime = Runtime {
            program: process::bundled(&crate::tools::bundled_folder(), "deno").unwrap(),
            fake: Some(script),
            timeout: Duration::from_secs(10),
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

    fn run(&self, cancel: &Cancel) -> Result<(Device, Vec<String>)> {
        let snapshot = ["chunk1", "chunk2", "merge1", "merge2"];
        self.runtime
            .run(&self.model, 128, cancel, &snapshot, |input, session| {
                assert_eq!(session.tokens("Hello")?, 2);
                input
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

fn request<'a>(prompt: &'a str, json_schema: &'a serde_json::Value) -> Request<'a> {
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

#[test]
fn no_device_or_failed_enumeration_runs_one_offline_cpu_child_for_all_requests() {
    for scenario in ["cpu", "enumerate"] {
        let f = Fixture::new(scenario);
        assert_eq!(
            f.run(&Cancel::default()),
            Ok((Device::Cpu, vec!["none".into(); 4])),
            "{scenario}"
        );
        assert_eq!(f.events().lines().count(), 6);
        f.stopped();
    }
}

#[test]
fn crash_during_merge_restarts_at_chunk_one_on_cpu() {
    let f = Fixture::new("merge");
    assert_eq!(
        f.run(&Cancel::default()),
        Ok((Device::Cpu, vec!["none".into(); 4]))
    );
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
    f.runtime.timeout = Duration::from_secs(2);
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
                assert!(start.elapsed() < Duration::from_secs(5));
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
