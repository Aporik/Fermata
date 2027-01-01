//! What Settings reads and changes of the translation models and of the API connection.
use std::sync::Arc;

use serde::Serialize;
use specta::Type;
use tauri::State;

use super::api::ApiProblem;
use super::choice::ModelChoice;
use super::models::{Download, Presence};
use super::translator::Translator;
use crate::media::{error, run_blocking};

/// The models that can translate on this PC, in no Archive.
#[derive(Serialize, Type)]
pub struct LanguageModels {
    models: Vec<LanguageModel>,
    /// The installed model in use. Null while the API is chosen or none is installed.
    selected: Option<String>,
    /// The last connection that answered.
    api: Option<ApiConnection>,
}

#[derive(Serialize, Type)]
pub struct ApiConnection {
    address: String,
    /// A key is saved. The page never sees it.
    keyed: bool,
    model: Option<String>,
    /// It translates, so it cannot be deleted.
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
                lacks: entry.lacks(overview.gpu),
            })
            .collect(),
        selected: (overview.installed)
            .filter(|_| local)
            .map(|entry| entry.id.into()),
        api: api.map(|api| ApiConnection {
            address: api.address,
            keyed: api.keyed,
            model: api.model,
            selected: api.chosen,
        }),
    }
}

/// Reads or changes the choice, which the translator then follows.
async fn with<T: Send + 'static>(
    translator: State<'_, Arc<Translator>>,
    act: impl FnOnce(&ModelChoice) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let translator = translator.inner().clone();
    let act = move || {
        let result = act(translator.choice());
        translator.follow();
        result
    };
    run_blocking(act).await?
}

#[tauri::command]
#[specta::specta]
pub async fn language_models(
    translator: State<'_, Arc<Translator>>,
) -> Result<LanguageModels, String> {
    // The first call lists the PC's devices.
    with(translator, |choice| Ok(models(choice))).await
}

/// Downloads the model, or tries again now.
#[tauri::command]
#[specta::specta]
pub async fn download_language_model(
    id: String,
    translator: State<'_, Arc<Translator>>,
) -> Result<(), String> {
    let fetch = move |choice: &ModelChoice| choice.local.fetch(&id).map_err(error);
    with(translator, fetch).await
}

/// Cancels the model's download. One that has finished by then stays installed.
#[tauri::command]
#[specta::specta]
pub async fn cancel_language_model(
    id: String,
    translator: State<'_, Arc<Translator>>,
) -> Result<(), String> {
    let cancel = move |choice: &ModelChoice| choice.local.cancel(&id).map_err(error);
    with(translator, cancel).await
}

/// Deletes the model's file.
#[tauri::command]
#[specta::specta]
pub async fn remove_language_model(
    id: String,
    translator: State<'_, Arc<Translator>>,
) -> Result<(), String> {
    let remove = move |choice: &ModelChoice| choice.local.remove(&id).map_err(error);
    with(translator, remove).await
}

/// Uses the model, which has to be installed, from now on.
#[tauri::command]
#[specta::specta]
pub async fn choose_language_model(
    id: String,
    translator: State<'_, Arc<Translator>>,
) -> Result<(), String> {
    let choose = move |choice: &ModelChoice| choice.choose_local(&id).map_err(error);
    with(translator, choose).await
}

/// Works through the saved connection from now on. It has to be checked first.
#[tauri::command]
#[specta::specta]
pub async fn choose_language_api(translator: State<'_, Arc<Translator>>) -> Result<(), String> {
    let choose = |choice: &ModelChoice| match choice.choose_api().map_err(error)? {
        true => Ok(()),
        false => Err("no connection".into()),
    };
    with(translator, choose).await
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
    address: String,
    key: Option<String>,
    name: String,
    translator: State<'_, Arc<Translator>>,
) -> Result<ApiCheck, String> {
    let connect = move |choice: &ModelChoice| {
        let (models, problem) = (choice.connect(&address, key.as_deref(), &name)).map_err(error)?;
        Ok(ApiCheck { problem, models })
    };
    with(translator, connect).await
}

/// Stops a check under way, which then changes nothing.
#[tauri::command]
#[specta::specta]
pub async fn stop_api_check(translator: State<'_, Arc<Translator>>) -> Result<(), String> {
    let stop = |choice: &ModelChoice| {
        choice.stop_check();
        Ok(())
    };
    with(translator, stop).await
}

/// Deletes the saved address and key, which must not be in use.
#[tauri::command]
#[specta::specta]
pub async fn forget_api(translator: State<'_, Arc<Translator>>) -> Result<(), String> {
    let forget = |choice: &ModelChoice| match choice.disconnect().map_err(error)? {
        true => Ok(()),
        false => Err("the connection is in use".into()),
    };
    with(translator, forget).await
}
