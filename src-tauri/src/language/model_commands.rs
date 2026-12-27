//! What Settings reads and changes of the models of each purpose and of the API connection.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use super::api::ApiProblem;
use super::choice::ModelChoice;
use super::models::{Download, Presence};
use super::translator::Translator;
use crate::media::{error, run_blocking};

/// What models are for. Each purpose has its own choice on this PC.
#[derive(Clone, Copy, PartialEq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ModelPurpose {
    Summary,
    Translation,
}

/// The models that can do one purpose's work on this PC, in no Archive.
#[derive(Serialize, Type)]
pub struct LanguageModels {
    models: Vec<LanguageModel>,
    /// The installed model that runs use. Null while the API is chosen or none is installed.
    selected: Option<String>,
    /// The last connection that answered.
    api: Option<ApiConnection>,
}

#[derive(Serialize, Type)]
pub struct ApiConnection {
    address: String,
    /// A key is saved. The page never sees it.
    keyed: bool,
    /// Something runs through it, so it cannot be deleted.
    used: bool,
    /// Null until a check for this purpose.
    model: Option<String>,
    /// This purpose runs through it.
    selected: bool,
}

#[derive(Serialize, Type)]
pub struct LanguageModel {
    id: String,
    name: String,
    /// The size of the download in bytes.
    // Export a JS number, as every model is far below 2^53 bytes.
    #[specta(type = u32)]
    size: u64,
    /// Video memory in use while it runs on a GPU, in bytes.
    #[specta(type = u32)]
    memory: u64,
    recommended: bool,
    state: ModelState,
    /// The GPU's own memory it needs and this PC lacks, in bytes. Null where it runs.
    #[specta(type = Option<u32>)]
    lacks: Option<u64>,
}

#[derive(Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ModelState {
    Absent,
    Downloading {
        retrying: bool,
        /// Null before the transfer and while the file is checked.
        percent: Option<u8>,
    },
    Installed,
}

impl From<Presence> for ModelState {
    fn from(presence: Presence) -> Self {
        match presence {
            Presence::Absent => Self::Absent,
            Presence::Downloading(Download { retrying, percent }) => {
                Self::Downloading { retrying, percent }
            }
            Presence::Installed => Self::Installed,
        }
    }
}

fn models(choice: &ModelChoice) -> LanguageModels {
    let (overview, api) = choice.overview();
    let local = api.as_ref().is_none_or(|api| !api.chosen);
    LanguageModels {
        models: (overview.models.into_iter())
            .map(|(entry, presence)| LanguageModel {
                id: entry.id.into(),
                name: entry.name.into(),
                size: entry.pin.size,
                memory: entry.memory,
                recommended: entry == overview.recommended,
                state: presence.into(),
                lacks: entry.lacks(overview.pc),
            })
            .collect(),
        selected: (overview.installed)
            .filter(|_| local)
            .map(|entry| entry.id.into()),
        api: api.map(|api| ApiConnection {
            address: api.address,
            keyed: api.keyed,
            used: api.used,
            model: api.model,
            selected: api.chosen,
        }),
    }
}

/// Both purposes' models, which share one connection.
pub struct Choices {
    summary: Arc<ModelChoice>,
    translator: Arc<Translator>,
}

impl Choices {
    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub(crate) fn new(summary: Arc<ModelChoice>, translator: Arc<Translator>) -> Self {
        Self {
            summary,
            translator,
        }
    }

    /// Reads or changes one purpose's choice, which the translator then follows.
    async fn with<T: Send + 'static>(
        &self,
        purpose: ModelPurpose,
        act: impl FnOnce(&ModelChoice) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (summary, translator) = (self.summary.clone(), self.translator.clone());
        let act = move || {
            let result = act(match purpose {
                ModelPurpose::Summary => &summary,
                ModelPurpose::Translation => translator.choice(),
            });
            translator.follow();
            result
        };
        run_blocking(act).await?
    }
}

#[tauri::command]
#[specta::specta]
pub async fn language_models(
    purpose: ModelPurpose,
    choices: State<'_, Choices>,
) -> Result<LanguageModels, String> {
    // The first call lists the PC's devices.
    choices.with(purpose, |choice| Ok(models(choice))).await
}

/// Downloads the model, or tries again now.
#[tauri::command]
#[specta::specta]
pub async fn download_language_model(
    purpose: ModelPurpose,
    id: String,
    choices: State<'_, Choices>,
) -> Result<(), String> {
    let fetch = move |choice: &ModelChoice| choice.local.fetch(&id).map_err(error);
    choices.with(purpose, fetch).await
}

/// Cancels the model's download. One that has finished by then stays installed.
#[tauri::command]
#[specta::specta]
pub async fn cancel_language_model(
    purpose: ModelPurpose,
    id: String,
    choices: State<'_, Choices>,
) -> Result<(), String> {
    let cancel = move |choice: &ModelChoice| choice.local.cancel(&id).map_err(error);
    choices.with(purpose, cancel).await
}

/// Deletes the model's file.
#[tauri::command]
#[specta::specta]
pub async fn remove_language_model(
    purpose: ModelPurpose,
    id: String,
    choices: State<'_, Choices>,
) -> Result<(), String> {
    let remove = move |choice: &ModelChoice| choice.local.remove(&id).map_err(error);
    choices.with(purpose, remove).await
}

/// Uses the model, which has to be installed, from now on.
#[tauri::command]
#[specta::specta]
pub async fn choose_language_model(
    purpose: ModelPurpose,
    id: String,
    choices: State<'_, Choices>,
) -> Result<(), String> {
    let choose = move |choice: &ModelChoice| choice.choose_local(&id).map_err(error);
    choices.with(purpose, choose).await
}

/// Works through the saved connection from now on. It has to be checked for the purpose first.
#[tauri::command]
#[specta::specta]
pub async fn choose_language_api(
    purpose: ModelPurpose,
    choices: State<'_, Choices>,
) -> Result<(), String> {
    let choose = |choice: &ModelChoice| match choice.choose_api().map_err(error)? {
        true => Ok(()),
        false => Err("no connection".into()),
    };
    choices.with(purpose, choose).await
}

#[derive(Serialize, Type)]
pub struct ApiCheck {
    /// Null once the connection is saved and in use.
    problem: Option<ApiProblem>,
    /// The names the service lists, empty where it lists none.
    models: Vec<String>,
}

/// Checks a connection, then saves it and works through it. A null key means the saved one,
/// which goes only to the server it was entered for.
#[tauri::command]
#[specta::specta]
pub async fn connect_language_api(
    purpose: ModelPurpose,
    address: String,
    key: Option<String>,
    name: String,
    choices: State<'_, Choices>,
) -> Result<ApiCheck, String> {
    let connect = move |choice: &ModelChoice| {
        let (models, problem) = (choice.connect(&address, key.as_deref(), &name)).map_err(error)?;
        Ok(ApiCheck { problem, models })
    };
    choices.with(purpose, connect).await
}

/// Stops a check under way, which then changes nothing.
#[tauri::command]
#[specta::specta]
pub async fn stop_api_check(choices: State<'_, Choices>) -> Result<(), String> {
    let stop = |choice: &ModelChoice| {
        choice.stop_check();
        Ok(())
    };
    choices.with(ModelPurpose::Summary, stop).await
}

/// Deletes the saved address and key, which nothing may be using.
#[tauri::command]
#[specta::specta]
pub async fn forget_api(choices: State<'_, Choices>) -> Result<(), String> {
    let forget = |choice: &ModelChoice| match choice.disconnect().map_err(error)? {
        true => Ok(()),
        false => Err("the connection is in use".into()),
    };
    choices.with(ModelPurpose::Summary, forget).await
}
