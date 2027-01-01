use std::fs;
use std::net::TcpListener;
use std::thread;
use std::time::Instant;

use fermata_core::translation::{Answer, Request, Writer};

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
        // Generous for Deno's start under a parallel test load.
        let long = Duration::from_secs(60);
        let program = Program {
            path: process::bundled(&crate::tools::bundled_folder(), "deno").unwrap(),
            detect: long,
            fake: Some(script),
        };
        let runtime = Runtime {
            limits: Limits {
                start: long,
                request: long,
            },
            ..Runtime::translator(program)
        };
        Self {
            folder,
            runtime,
            model,
        }
    }

    pub(super) fn hurry(&mut self, request: Duration) {
        self.runtime.limits.request = request;
    }

    /// Answers the first line of the `line-held` scenario, which waits for this.
    pub(super) fn release(&self) {
        fs::write(self.folder.path().join("release"), []).unwrap();
    }

    pub(super) fn events(&self) -> String {
        fs::read_to_string(self.folder.path().join("events")).unwrap_or_default()
    }

    /// Starts a server on the GPU and has it answer one line.
    fn answer(&self, cancel: &Cancel) -> Result<Answer> {
        let mut session = self
            .runtime
            .load(&self.model, 256, cancel, Device::Vulkan)?;
        session.write(&Request {
            prompt: "line".into(),
            output_tokens: 32,
            temperature: 0.0,
            top_k: 1,
            top_p: 1.0,
            min_p: 0.0,
            seed: 0,
        })
    }

    /// Whether every server that listened is gone.
    pub(super) fn ended(&self) -> bool {
        (self.events().lines())
            .filter_map(|line| line.parse::<u16>().ok())
            .all(|port| TcpListener::bind(("127.0.0.1", port)).is_ok())
    }
}

#[test]
fn the_bundled_server_is_the_pinned_build_and_lists_devices() {
    let program = Program::bundled().unwrap();
    let output = process::command(&program.path)
        .arg("--version")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr) + String::from_utf8_lossy(&output.stdout);
    let (tag, commit) = BUILD.split_once('-').unwrap();
    let build = format!("(build {}, commit {commit})", &tag[1..]);
    assert!(text.contains(&build), "{text}");
    assert!(program.device(&Cancel::default()).is_ok());
}

#[test]
fn a_failed_device_list_differs_from_one_without_vulkan() {
    for (scenario, listed) in [
        (
            "gpu",
            Ok(Some(child::Card {
                name: "Test (TM)".into(),
                free: 8000 << 20,
            })),
        ),
        ("cpu", Ok(None)),
        ("enumerate", Err(Error::Backend)),
    ] {
        let f = Fixture::new(scenario);
        assert_eq!(f.runtime.program.vulkan(&Cancel::default()), listed);
        let gpu = pc::Gpu::read(Some(&f.runtime.program));
        assert_eq!(
            gpu,
            match listed {
                // Windows knows no adapter of this name.
                Ok(Some(_)) => pc::Gpu::Vulkan { own: 0 },
                Ok(None) => pc::Gpu::None,
                Err(_) => pc::Gpu::Unknown,
            }
        );
    }
}

#[test]
fn a_server_that_cannot_answer_says_why_and_ends() {
    for (scenario, error) in [
        ("version", Error::WrongVersion),
        ("short-context", Error::InvalidInput),
        ("crash", Error::Backend),
        ("line-dead", Error::Backend),
        ("line-malformed", Error::Protocol),
        ("line-hang", Error::Timeout),
    ] {
        let mut f = Fixture::new(scenario);
        if scenario == "line-hang" {
            f.hurry(Duration::from_secs(1));
        }
        assert_eq!(f.answer(&Cancel::default()), Err(error), "{scenario}");
        assert!(f.ended(), "{scenario}");
    }
}

#[test]
fn a_cancel_ends_a_start_or_a_request_at_once() {
    for (scenario, marker) in [("shaders", "Vulkan0 "), ("line-hang", "line Vulkan0")] {
        let f = Fixture::new(scenario);
        let cancel = Cancel::default();
        thread::scope(|scope| {
            let worker = scope.spawn(|| f.answer(&cancel));
            let start = Instant::now();
            while !f.events().contains(marker) {
                assert!(start.elapsed() < Duration::from_secs(30));
                pause();
            }
            let stopping = Instant::now();
            cancel.cancel();
            assert_eq!(worker.join().unwrap(), Err(Error::Cancelled));
            assert!(stopping.elapsed() < Duration::from_secs(2));
        });
        assert!(f.ended(), "{scenario}");
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the fake child reports only through a file"
)]
fn pause() {
    thread::sleep(Duration::from_millis(10));
}
