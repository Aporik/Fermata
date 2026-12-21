//! What writes summaries on this PC: one of the local models, or a model behind an API. Only the
//! person switches between them.
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use fermata_core::diagnostics::DetectionFailure as Failure;
use fermata_core::import::Cancel;
use fermata_core::language::Error;
use fermata_core::summaries;

use super::Runtime;
use super::api::{Api, ApiProblem, Session, View};
use super::catalog::SUMMARY;
use super::models::{Download, Models, Opened, Overview};
use crate::asset::Result;
use crate::media::lock;

pub(crate) struct SummaryModel {
    local: Models,
    api: Arc<Api>,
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

impl SummaryModel {
    /// Continues what an earlier launch left unfinished.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub(crate) fn start(models: &Path, api: Arc<Api>) -> Self {
        Self::with(Models::new(models, &SUMMARY), api)
    }

    pub(super) fn with(local: Models, api: Arc<Api>) -> Self {
        if api.chosen(&SUMMARY) {
            local.rest();
        }
        local.resume();
        Self {
            local,
            api,
            switch: Mutex::default(),
        }
    }

    /// Can take as long as the device list on the first call.
    pub(crate) fn overview(&self) -> (Overview, Option<View>) {
        (self.local.current(), self.api.view(&SUMMARY))
    }

    /// Asks for the local model that runs need. A service needs none.
    pub(crate) fn request(&self) {
        self.local.request();
    }

    pub(crate) fn ready(&self) -> bool {
        self.api.chosen(&SUMMARY) || self.local.ready()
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
        if let Err(error) = self.api.choose(&SUMMARY, false) {
            self.local.rest();
            return Err(error.into());
        }
        Ok(())
    }

    /// `false` without a checked connection.
    pub(crate) fn choose_api(&self) -> io::Result<bool> {
        let _held = lock(&self.switch);
        let chosen = self.api.choose(&SUMMARY, true)?;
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
        let probe = summaries::probe();
        let checked = self.api.check(&SUMMARY, address, key, model, &probe);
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

    /// `false` while summaries run through the connection.
    pub(crate) fn disconnect(&self) -> io::Result<bool> {
        self.api.forget()
    }

    /// Open after taking the input snapshot. A local file's hold lasts through both attempts.
    pub(crate) fn open(&self, cancel: &Cancel) -> std::result::Result<Engine, Stopped> {
        if self.api.chosen(&SUMMARY) {
            let session = self.api.open(&SUMMARY, cancel);
            return session.map(Engine::Api).map_err(Stopped::by_api);
        }
        let opened = (self.local.open(cancel))
            .map_err(|_| Failure::Package)?
            .ok_or(Failure::Package)?;
        let runtime = Runtime::bundled().map_err(|_| Failure::Tool)?;
        Ok(Engine::Local { opened, runtime })
    }
}
