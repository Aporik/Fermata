//! What translates on this PC: one of its local models, or a model behind an API. Only the person
//! switches between them.
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fermata_core::import::Cancel;
use fermata_core::language::Error;

use super::api::{Api, ApiProblem, Session, View};
use super::catalog::TRANSLATION;
use super::models::{Download, Models, Overview};
use crate::asset::Result;
use crate::media::lock;

pub(crate) struct ModelChoice {
    pub(super) local: Models,
    api: Api,
    /// Held while a choice lands in both.
    switch: Mutex<()>,
}

impl ModelChoice {
    /// Keeps its models under `models` and its connection in `api`.
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub(crate) fn start(models: &Path, api: PathBuf) -> Self {
        Self::with(Models::new(models, &TRANSLATION), Api::load(api))
    }

    pub(super) fn with(local: Models, api: Api) -> Self {
        Self {
            local,
            api,
            switch: Mutex::default(),
        }
    }

    /// Can take as long as the device list on the first call.
    pub(crate) fn overview(&self) -> (Overview, Option<View>) {
        (self.local.overview(), self.api.view())
    }

    /// Asks for the local model that runs need. A service needs none.
    pub(crate) fn request(&self) {
        if !self.api.chosen() {
            self.local.request();
        }
    }

    /// Asks for it for the person, also after they removed the last one.
    pub(crate) fn ask(&self) {
        if !self.api.chosen() {
            self.local.ask();
        }
    }

    /// Opens the service, which has to be the choice.
    pub(super) fn open_api(&self, cancel: &Cancel) -> std::result::Result<Session, Error> {
        self.api.open(cancel)
    }

    /// The address, the model's name and the revision of the connection in use, if one is.
    pub(super) fn connection(&self) -> Option<(String, String, u64)> {
        let api = self.api.view().filter(|api| api.chosen)?;
        Some((api.address, api.model?, api.revision))
    }

    pub(crate) fn ready(&self) -> bool {
        self.api.chosen() || self.local.ready()
    }

    /// How the local model's download goes. `None` once the person removed the last model.
    pub(crate) fn download(&self) -> Option<Download> {
        self.local.download()
    }

    /// Fails for a model that is not installed.
    pub(crate) fn choose_local(&self, id: &str) -> Result<()> {
        let _held = lock(&self.switch);
        self.local.choose(id)?;
        self.api.choose(false)?;
        Ok(())
    }

    /// `false` without a checked connection.
    pub(crate) fn choose_api(&self) -> io::Result<bool> {
        let _held = lock(&self.switch);
        self.api.choose(true)
    }

    /// Checks a connection, then keeps and uses it. Returns the service's models and what is
    /// wrong. A failed check leaves everything as it was.
    pub(crate) fn connect(
        &self,
        address: &str,
        key: Option<&str>,
        model: &str,
    ) -> io::Result<(Vec<String>, Option<ApiProblem>)> {
        let checked = self.api.check(address, key, model);
        let problem = match checked.result {
            Ok(proven) => {
                let _held = lock(&self.switch);
                self.api.keep(proven)?;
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

    /// `false` while the connection is the choice.
    pub(crate) fn disconnect(&self) -> io::Result<bool> {
        self.api.forget()
    }
}
