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
        local_tier(self.local.installed()?, || self.local.overview().pc.gpu)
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
mod tests {
    use super::super::catalog::SUMMARY;
    use super::*;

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
