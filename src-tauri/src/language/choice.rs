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
use super::catalog::Purpose;
use super::models::{Download, Models, Opened, Overview};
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
