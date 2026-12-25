//! What answers for one purpose on this PC: one of its local models, or a model behind an API.
//! Only the person switches between them.
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use fermata_core::diagnostics::DetectionFailure as Failure;
use fermata_core::import::Cancel;
use fermata_core::language::Error;

use super::Runtime;
use super::api::{Api, ApiProblem, Session, View};
use super::catalog::{Entry, Purpose};
use super::models::{Download, Models, Opened, Overview};
use super::pc::Gpu;
use crate::asset::Result;
use crate::media::lock;

pub(crate) struct ModelChoice {
    purpose: &'static Purpose,
    pub(super) local: Models,
    pub(super) api: Arc<Api>,
    /// Held while a choice lands in both.
    switch: Mutex<()>,
}

/// What one run uses to its end, whatever the person chooses meanwhile.
pub(crate) enum Engine {
    Local { opened: Opened, runtime: Runtime },
    Api(Session),
}

/// The summary models that tell what was said about a song well enough, each with the GPU memory
/// of its own that makes it fast enough, in bytes.
const SONG_TALK: [(&str, u64); 2] = [
    ("gemma-4-E4B-it-qat-q4_0", 8_000_000_000),
    ("gemma-4-12B-it-qat-q4_0", 12_000_000_000),
];

/// What reads the talk after songs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SongTalkTier {
    Api {
        model: String,
    },
    Local {
        id: &'static str,
        /// Video memory in use while it runs, in bytes.
        memory: u64,
    },
}

/// `None` where the model that is here does not suit. `gpu` can take as long as the device list.
fn local_tier(installed: &Entry, gpu: impl FnOnce() -> Gpu) -> Option<SongTalkTier> {
    let (_, needs) = SONG_TALK.iter().find(|(id, _)| *id == installed.id)?;
    matches!(gpu(), Gpu::Vulkan { own } if own >= *needs).then_some(SongTalkTier::Local {
        id: installed.id,
        memory: installed.memory,
    })
}

/// The only summary model on this PC that answers questions well enough.
pub(crate) const RAG_LOCAL_MODEL: &str = "gemma-4-12B-it-qat-q4_0";
/// The GPU memory of its own that makes it fast enough, in bytes.
const RAG_VRAM: u64 = 12_000_000_000;

/// What answers questions about a channel.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RagTier {
    Api {
        model: String,
    },
    Local12b {
        /// Video memory in use while it runs, in bytes.
        memory: u64,
    },
}

/// `None` where the model that is here does not suit. `gpu` can take as long as the device list.
fn local_rag(installed: &Entry, gpu: impl FnOnce() -> Gpu) -> Option<RagTier> {
    if installed.id != RAG_LOCAL_MODEL {
        return None;
    }
    matches!(gpu(), Gpu::Vulkan { own } if own >= RAG_VRAM).then_some(RagTier::Local12b {
        memory: installed.memory,
    })
}

/// Why a run ended without a summary.
#[derive(Debug)]
pub(crate) struct Stopped {
    pub failure: Failure,
    /// What the person can fix when a service was the cause.
    pub problem: Option<ApiProblem>,
}

impl From<Failure> for Stopped {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            problem: None,
        }
    }
}

impl Stopped {
    pub(super) fn by_api(error: Error) -> Self {
        Self {
            failure: Failure::Model,
            problem: Some(error.into()),
        }
    }
}

impl ModelChoice {
    /// Continues what an earlier launch left unfinished, where the purpose always needs it.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub(crate) fn start(models: &Path, purpose: &'static Purpose, api: Arc<Api>) -> Self {
        Self::with(purpose, Models::new(models, purpose), api)
    }

    pub(super) fn with(purpose: &'static Purpose, local: Models, api: Arc<Api>) -> Self {
        if api.chosen(purpose) {
            local.rest();
        }
        if purpose.resumes {
            local.resume();
        }
        Self {
            purpose,
            local,
            api,
            switch: Mutex::default(),
        }
    }

    /// Can take as long as the device list on the first call.
    pub(crate) fn overview(&self) -> (Overview<'_>, Option<View>) {
        let local = if self.purpose.resumes {
            self.local.current()
        } else {
            self.local.overview()
        };
        (local, self.api.view(self.purpose))
    }

    /// Asks for the local model that runs need. A service needs none.
    pub(crate) fn request(&self) {
        self.local.request();
    }

    /// Translates through the service, which has to be the choice.
    pub(super) fn open_for_lines(&self, cancel: &Cancel) -> std::result::Result<Session, Error> {
        self.api.open_for_lines(self.purpose, cancel)
    }

    /// The address, the model's name and the revision of the connection in use, if one is.
    pub(super) fn connection(&self) -> Option<(String, String, u64)> {
        let api = self.api.view(self.purpose).filter(|api| api.chosen)?;
        Some((api.address, api.model?, api.revision))
    }

    pub(super) fn through_api(&self) -> bool {
        self.api.chosen(self.purpose)
    }

    /// What can read the talk after songs now, if anything can. Never asks for a download.
    pub(crate) fn song_talk(&self) -> Option<SongTalkTier> {
        if self.through_api() {
            let (_, model, _) = self.connection()?;
            return Some(SongTalkTier::Api { model });
        }
        local_tier(self.local.installed()?, || self.local.pc().gpu)
    }

    /// What can answer questions about a channel now, if anything can. Never asks for a download.
    pub(crate) fn rag(&self) -> Option<RagTier> {
        if self.through_api() {
            let (_, model, _) = self.connection()?;
            return Some(RagTier::Api { model });
        }
        local_rag(self.local.installed()?, || self.local.pc().gpu)
    }

    pub(crate) fn ready(&self) -> bool {
        self.through_api() || self.local.ready()
    }

    pub(crate) fn ready_or_request(&self) -> bool {
        self.request();
        self.ready()
    }

    /// How the local model's download goes.
    pub(crate) fn download(&self) -> Download {
        self.local.download()
    }

    pub(crate) fn choose_local(&self, id: &str) -> Result<()> {
        let _held = lock(&self.switch);
        self.local.choose(id)?;
        if let Err(error) = self.api.choose(self.purpose, false) {
            self.local.rest();
            return Err(error.into());
        }
        Ok(())
    }

    /// `false` without a checked connection.
    pub(crate) fn choose_api(&self) -> io::Result<bool> {
        let _held = lock(&self.switch);
        let chosen = self.api.choose(self.purpose, true)?;
        if chosen {
            self.local.rest();
        }
        Ok(chosen)
    }

    /// Checks a connection, then keeps and uses it. Returns the service's models and what is
    /// wrong. A failed check leaves everything as it was.
    pub(crate) fn connect(
        &self,
        address: &str,
        key: Option<&str>,
        model: &str,
    ) -> io::Result<(Vec<String>, Option<ApiProblem>)> {
        let probe = (self.purpose.probe)();
        let checked = (self.api).check(self.purpose, address, key, model, &probe);
        let problem = match checked.result {
            Ok(proven) => {
                let _held = lock(&self.switch);
                if self.api.keep(proven)? {
                    self.local.rest();
                }
                None
            }
            Err(problem) => Some(problem),
        };
        Ok((checked.models, problem))
    }

    /// The person gave up on a check, whose result then counts for nothing.
    pub(crate) fn stop_check(&self) {
        self.api.stop();
    }

    /// `false` while anything runs through the connection.
    pub(crate) fn disconnect(&self) -> io::Result<bool> {
        self.api.forget()
    }

    /// Open after taking the input snapshot. A local file's hold lasts through both attempts.
    pub(crate) fn open(&self, cancel: &Cancel) -> std::result::Result<Engine, Stopped> {
        if self.through_api() {
            let session = self.api.open(self.purpose, cancel);
            return session.map(Engine::Api).map_err(Stopped::by_api);
        }
        let opened = (self.local.open(cancel))
            .map_err(|_| Failure::Package)?
            .ok_or(Failure::Package)?;
        let runtime = Runtime::bundled().map_err(|_| Failure::Tool)?;
        Ok(Engine::Local { opened, runtime })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::api::tests::{Server, said};
    use super::super::catalog::{Recommend, SUMMARY};
    use super::super::pc::Pc;
    use super::*;
    use crate::asset::hub::{Hub, Pin};

    /// What a check of summaries accepts.
    const PROVEN: &str = r#"{"sentences":[],"keywords":[]}"#;

    /// Summaries with the model `id` installed on a PC with `gpu`, or on one that must not be asked
    /// for its GPU.
    pub(crate) fn installed(id: &str, gpu: Option<Gpu>) -> (tempfile::TempDir, ModelChoice) {
        let real = SUMMARY.find(id).unwrap();
        let entry = Entry {
            id: real.id,
            version: 1,
            name: real.name,
            pin: Pin {
                repository: "maker/repository",
                revision: "0123",
                file: "model.gguf",
                size: 5,
                sha256: "",
            },
            memory: real.memory,
            translator: None,
            gpu_only: None,
            recommend: Recommend::Always,
        };
        let purpose: &'static Purpose = Box::leak(Box::new(Purpose {
            folder: SUMMARY.folder,
            asset: SUMMARY.asset,
            resumes: false,
            probe: SUMMARY.probe,
            models: vec![entry].leak(),
        }));
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(purpose.folder).join(format!("{id}-1"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("model.gguf"), b"model").unwrap();
        let hub = Hub::local("http://127.0.0.1:9".into());
        let probe = move || Pc {
            gpu: gpu.expect("the GPU does not matter"),
            ram: 0,
        };
        let local = Models::with(dir.path(), purpose, hub, |_, _| Ok(()), probe);
        let api = Arc::new(Api::load(dir.path().join("api")));
        (dir, ModelChoice::with(purpose, local, api))
    }

    /// Summaries through a service whose model `m` passes the check, then answers with `answer`.
    pub(crate) fn through_api(answer: &'static str) -> (tempfile::TempDir, ModelChoice) {
        let (dir, choice) = installed("gemma-4-E2B-it-qat-q4_0", None);
        let server = Server::chat(&["m"], move |body| {
            let checks = body.to_string().contains("Reply with exactly");
            said(if checks { PROVEN } else { answer })
        });
        let (_, problem) = choice.connect(&server.root, None, "m").unwrap();
        assert_eq!(problem, None);
        (dir, choice)
    }

    #[test]
    fn only_an_api_or_the_largest_model_on_a_roomy_gpu_answers_questions() {
        const GB: u64 = 1_000_000_000;
        let vulkan = |own| Some(Gpu::Vulkan { own });
        let tier = |id, gpu| installed(id, gpu).1.rag();
        // The GPU of a PC with another model is never asked for.
        assert_eq!(tier("gemma-4-E2B-it-qat-q4_0", None), None);
        assert_eq!(tier("gemma-4-E4B-it-qat-q4_0", None), None);
        assert_eq!(tier("gemma-4-E2B-it-qat-q4_0", vulkan(96 * GB)), None);
        assert_eq!(tier("gemma-4-E4B-it-qat-q4_0", vulkan(96 * GB)), None);
        let memory = 9 * GB;
        for own in [12 * GB, 96 * GB] {
            let suits = tier(RAG_LOCAL_MODEL, vulkan(own));
            assert_eq!(suits, Some(RagTier::Local12b { memory }));
        }
        for gpu in [vulkan(12 * GB - 1), Some(Gpu::None), Some(Gpu::Unknown)] {
            assert_eq!(tier(RAG_LOCAL_MODEL, gpu), None);
        }

        let (_dir, choice) = through_api("{}");
        let model = "m".to_owned();
        assert_eq!(choice.rag(), Some(RagTier::Api { model }));
        choice.choose_local("gemma-4-E2B-it-qat-q4_0").unwrap();
        assert_eq!(choice.rag(), None);
    }

    #[test]
    fn only_a_capable_model_on_a_roomy_gpu_reads_the_talk_after_songs() {
        const GB: u64 = 1_000_000_000;
        let suits = |id: &str, gpu| {
            let entry = SUMMARY.find(id).unwrap();
            let tier = local_tier(entry, || gpu);
            match tier {
                Some(SongTalkTier::Local { id, memory }) => {
                    assert_eq!((id, memory), (entry.id, entry.memory));
                    true
                }
                other => {
                    assert_eq!(other, None);
                    false
                }
            }
        };
        let vulkan = |own| Gpu::Vulkan { own };
        let [small, medium, large] =
            ["E2B", "E4B", "12B"].map(|size| format!("gemma-4-{size}-it-qat-q4_0"));
        assert!(!suits(&small, vulkan(96 * GB)));
        assert!(suits(&medium, vulkan(8 * GB)) && !suits(&medium, vulkan(8 * GB - 1)));
        assert!(suits(&large, vulkan(12 * GB)) && !suits(&large, vulkan(12 * GB - 1)));
        for gpu in [Gpu::None, Gpu::Unknown] {
            assert!(!suits(&medium, gpu) && !suits(&large, gpu));
        }
    }
}
