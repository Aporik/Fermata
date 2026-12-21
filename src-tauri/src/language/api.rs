//! The connection to a service that speaks OpenAI's chat completions, instead of a model on this
//! PC. It holds one address and key, and for each purpose a model name of its own. It lives in
//! app-local data, never in an Archive.
mod address;
mod client;
mod dialect;
#[cfg(test)]
#[path = "api_tests.rs"]
pub(super) mod tests;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD};
use fermata_core::diagnostics::{Event, LanguageApi, RuntimeOutcome};
use fermata_core::import::Cancel;
use fermata_core::language::Error;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

use super::catalog::Purpose;
use crate::asset;
use crate::dpapi;
use crate::media::lock;
use address::Address;
use client::Client;
pub(crate) use client::Session;
use dialect::Dialect;

const FILE: &str = "connection.json";
/// A model can load for minutes before its first answer.
const CHECK: Duration = Duration::from_secs(180);
const REQUEST: Duration = Duration::from_secs(600);
/// Waits of 2 to 32 seconds together outlast a limit per minute.
const RETRIES: u32 = 5;
/// For a few lines of translation, with room for a model that reasons first.
const LINES: Duration = Duration::from_secs(120);
/// The model names a check offers.
const LISTED: usize = 1000;

/// What the person can fix about a connection.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ApiProblem {
    Address,
    /// Plain HTTP to a server outside this PC and its private network.
    Insecure,
    Unreachable,
    Key,
    Model,
    Unpaid,
    Busy,
    Timeout,
    /// The service failed on its own.
    Server,
    /// The model's answers cannot be used.
    Unusable,
}

impl From<Error> for ApiProblem {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound => Self::Address,
            Error::Unreachable => Self::Unreachable,
            Error::KeyRefused => Self::Key,
            Error::UnknownModel => Self::Model,
            Error::Unpaid => Self::Unpaid,
            Error::Busy => Self::Busy,
            Error::Timeout => Self::Timeout,
            Error::Backend => Self::Server,
            Error::Unavailable
            | Error::WrongVersion
            | Error::Cancelled
            | Error::Protocol
            | Error::InvalidInput
            | Error::Rejected
            | Error::OutputLimit => Self::Unusable,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    address: String,
    /// Encrypted for the Windows user, in Base64.
    key: Option<String>,
    /// By [`Purpose::folder`].
    models: BTreeMap<String, Named>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Named {
    name: String,
    dialect: Dialect,
    /// The purpose runs through this connection instead of a local model.
    chosen: bool,
}

impl Saved {
    fn used(&self) -> bool {
        self.models.values().any(|model| model.chosen)
    }
}

#[derive(Default)]
struct State {
    saved: Option<Saved>,
    /// The check under way. A newer wish cancels it, so its result changes nothing.
    checking: Cancel,
    /// Counts the changes of `saved`.
    revision: u64,
}

impl State {
    fn supersede(&mut self) -> Cancel {
        self.checking.cancel();
        self.checking = Cancel::default();
        self.checking.clone()
    }
}

pub(crate) struct Api {
    path: PathBuf,
    state: Mutex<State>,
}

/// What Settings shows of the connection to one purpose. The key never leaves this module.
pub(crate) struct View {
    pub address: String,
    pub keyed: bool,
    /// Some purpose runs through it, so it cannot be forgotten.
    pub used: bool,
    /// `None` until a check for this purpose.
    pub model: Option<String>,
    pub chosen: bool,
}

pub(crate) struct Checked {
    /// The service's own list, empty where it has none.
    pub models: Vec<String>,
    /// The connection to keep.
    pub result: Result<Proven, ApiProblem>,
}

/// A connection that answered.
pub(crate) struct Proven {
    saved: Saved,
    check: Cancel,
}

impl Api {
    pub(crate) fn load(folder: PathBuf) -> Self {
        let path = folder.join(FILE);
        let saved = (fs::read(&path).ok()).and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            path,
            state: Mutex::new(State {
                saved,
                ..State::default()
            }),
        }
    }

    pub(crate) fn view(&self, purpose: &Purpose) -> Option<View> {
        let state = lock(&self.state);
        let saved = state.saved.as_ref()?;
        let model = saved.models.get(purpose.folder);
        Some(View {
            address: saved.address.clone(),
            keyed: saved.key.is_some(),
            used: saved.used(),
            model: model.map(|model| model.name.clone()),
            chosen: model.is_some_and(|model| model.chosen),
        })
    }

    pub(crate) fn chosen(&self, purpose: &Purpose) -> bool {
        self.view(purpose).is_some_and(|view| view.chosen)
    }

    /// Whether the purpose now runs as asked. The connection has to be checked first.
    pub(crate) fn choose(&self, purpose: &Purpose, chosen: bool) -> io::Result<bool> {
        let mut state = lock(&self.state);
        state.supersede();
        let mut saved = state.saved.clone();
        let Some(model) = (saved.as_mut()).and_then(|saved| saved.models.get_mut(purpose.folder))
        else {
            return Ok(!chosen);
        };
        if model.chosen != chosen {
            model.chosen = chosen;
            self.write(&mut state, saved)?;
        }
        Ok(true)
    }

    /// Deletes the address and the key. Refuses while something runs through them.
    pub(crate) fn forget(&self) -> io::Result<bool> {
        let mut state = lock(&self.state);
        if state.saved.as_ref().is_some_and(Saved::used) {
            return Ok(false);
        }
        state.supersede();
        self.write(&mut state, None)?;
        Ok(true)
    }

    /// Stops the check under way without a result.
    pub(crate) fn stop(&self) {
        lock(&self.state).supersede();
    }

    fn write(&self, state: &mut State, saved: Option<Saved>) -> io::Result<()> {
        match &saved {
            Some(saved) => {
                fs::create_dir_all(self.path.parent().expect("a file in a folder"))?;
                asset::replace(&self.path, &serde_json::to_string_pretty(saved)?)?;
            }
            None => match fs::remove_file(&self.path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            },
        }
        state.saved = saved;
        state.revision += 1;
        Ok(())
    }

    /// Another number once the saved connection changed.
    pub(crate) fn revision(&self) -> u64 {
        lock(&self.state).revision
    }

    /// Asks the service for its models and one short answer, and learns what it accepts. Without
    /// a new key the saved one goes along, but only to the server it was entered for. Changes
    /// nothing until [`Api::keep`].
    pub(crate) fn check(
        &self,
        purpose: &Purpose,
        address: &str,
        key: Option<&str>,
        model: &str,
        probe: &(String, Value),
    ) -> Checked {
        let check = lock(&self.state).supersede();
        let failed = |problem| Checked {
            models: Vec::new(),
            result: Err(problem),
        };
        let address = match Address::parse(address) {
            Ok(address) => address,
            Err(problem) => return failed(problem),
        };
        let earlier = lock(&self.state).saved.clone();
        let same = |saved: &&Saved| {
            Address::parse(&saved.address).is_ok_and(|saved| saved.same_server(&address))
        };
        let (key, sealed) = match key.map(str::trim).filter(|key| !key.is_empty()) {
            Some(key) => match seal(key) {
                Some(sealed) => (Some(key.to_owned()), Some(sealed)),
                None => return failed(ApiProblem::Key),
            },
            None => match (earlier.as_ref().filter(same)).and_then(|saved| saved.key.clone()) {
                Some(sealed) => match open(&sealed) {
                    Some(key) => (Some(key), Some(sealed)),
                    None => return failed(ApiProblem::Key),
                },
                None => (None, None),
            },
        };
        let start = Instant::now();
        let mut client = Client::new(address.clone(), key, check.clone(), CHECK, 0);
        let (models, result) = meet(&mut client, model.trim(), probe);
        crate::diagnostics::emit(Event::LanguageApi(LanguageApi {
            check: true,
            requests: client.requests,
            duration_ms: start.elapsed().as_millis() as u64,
            outcome: RuntimeOutcome::of(&result),
        }));
        let result = result.map_err(ApiProblem::from).map(|(name, dialect)| {
            // Another purpose stays chosen on a new server and fails there until its own check,
            // since only the person sends it back to a local model.
            let mut models = earlier.map(|saved| saved.models).unwrap_or_default();
            let named = Named {
                name,
                dialect,
                chosen: true,
            };
            models.insert(purpose.folder.into(), named);
            Proven {
                saved: Saved {
                    address: address.to_string(),
                    key: sealed,
                    models,
                },
                check,
            }
        });
        Checked { models, result }
    }

    /// Saves a checked connection and runs its purpose through it. `false` when something else
    /// changed meanwhile, which is the newer wish.
    pub(crate) fn keep(&self, proven: Proven) -> io::Result<bool> {
        let mut state = lock(&self.state);
        if proven.check.is_cancelled() {
            return Ok(false);
        }
        self.write(&mut state, Some(proven.saved))?;
        Ok(true)
    }

    /// The connection of one run, as it is now.
    pub(crate) fn open(&self, purpose: &Purpose, cancel: &Cancel) -> Result<Session, Error> {
        self.session(purpose, cancel, REQUEST, RETRIES)
    }

    /// The connection for one translation request, as it is now. The caller waits between tries,
    /// since what it wants changes meanwhile.
    pub(crate) fn open_for_lines(
        &self,
        purpose: &Purpose,
        cancel: &Cancel,
    ) -> Result<Session, Error> {
        self.session(purpose, cancel, LINES, 0)
    }

    fn session(
        &self,
        purpose: &Purpose,
        cancel: &Cancel,
        timeout: Duration,
        retries: u32,
    ) -> Result<Session, Error> {
        let saved = lock(&self.state).saved.clone().ok_or(Error::Unavailable)?;
        let model = (saved.models.get(purpose.folder)).ok_or(Error::Unavailable)?;
        let address = Address::parse(&saved.address).map_err(|_| Error::NotFound)?;
        let key = match &saved.key {
            Some(sealed) => Some(open(sealed).ok_or(Error::KeyRefused)?),
            None => None,
        };
        let client = Client::new(address, key, cancel.clone(), timeout, retries);
        Ok(Session::new(client, model.name.clone(), model.dialect))
    }
}

/// `None` for a key that no header can hold.
fn seal(key: &str) -> Option<String> {
    if key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let sealed = dpapi::protect(key.as_bytes(), dpapi::API_KEY).ok()?;
    Some(STANDARD.encode(sealed))
}

/// `None` when another Windows user or PC sealed it.
fn open(sealed: &str) -> Option<String> {
    let sealed = STANDARD.decode(sealed).ok()?;
    String::from_utf8(dpapi::unprotect(&sealed, dpapi::API_KEY).ok()?).ok()
}

/// The service's models, and the name and dialect of the one that answered. Without a name, the
/// only model there is.
fn meet(
    client: &mut Client,
    model: &str,
    probe: &(String, Value),
) -> (Vec<String>, Result<(String, Dialect), Error>) {
    let (models, refused) = match client.send("models", None, Ok) {
        Ok(reply) => (listed(&reply), None),
        // Whatever follows would fail the same way.
        Err(refusal)
            if matches!(
                refusal.error,
                Error::Unreachable | Error::Timeout | Error::Cancelled
            ) =>
        {
            return (Vec::new(), Err(refusal.error));
        }
        // Some services list no models, or not to every key.
        Err(refusal) => (Vec::new(), Some(refusal.error)),
    };
    let name = match (model, &models[..]) {
        ("", [only]) => only.clone(),
        ("", _) => {
            let refused = refused.filter(|error| *error == Error::KeyRefused);
            return (models, Err(refused.unwrap_or(Error::UnknownModel)));
        }
        (name, _) => name.to_owned(),
    };
    let result = client::learn(client, &name, probe).map(|dialect| (name, dialect));
    (models, result)
}

fn listed(reply: &[u8]) -> Vec<String> {
    let reply: Value = serde_json::from_slice(reply).unwrap_or_default();
    let mut names: Vec<_> = (reply["data"].as_array().into_iter().flatten())
        .filter_map(|model| model["id"].as_str())
        .filter(|name| !name.trim().is_empty() && name.len() <= 200)
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names.truncate(LISTED);
    names
}
