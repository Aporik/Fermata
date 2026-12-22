//! What Settings reads and changes of the models of each purpose and of the API connection.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use super::api::ApiProblem;
use super::choice::ModelChoice;
use super::translator::Translator;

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
    /// The person's choice, else the recommended one. Null while the API is chosen.
    selected: Option<String>,
    download: Option<ModelDownload>,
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
    /// Its file is here, so choosing it downloads nothing.
    installed: bool,
    /// The GPU's own memory it needs and this PC lacks, in bytes. Null where it runs.
    #[specta(type = Option<u32>)]
    lacks: Option<u64>,
}

/// The selected model is on its way.
#[derive(Serialize, Type)]
pub struct ModelDownload {
    retrying: bool,
    /// Null before the transfer and while the file is checked.
    percent: Option<u8>,
}

fn models(choice: &ModelChoice) -> LanguageModels {
    let (overview, api) = choice.overview();
    let local = api.as_ref().is_none_or(|api| !api.chosen);
    LanguageModels {
        models: (overview.models.iter())
            .map(|entry| LanguageModel {
                id: entry.id.into(),
                name: entry.name.into(),
                size: entry.pin.size,
                memory: entry.memory,
                recommended: entry == overview.recommended,
                installed: overview.installed.contains(&entry),
                lacks: entry.lacks(overview.pc),
            })
            .collect(),
        selected: local.then(|| overview.wanted.id.into()),
        download: overview.download.map(|download| ModelDownload {
            retrying: download.retrying,
            percent: download.percent,
        }),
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
        (tauri::async_runtime::spawn_blocking(act).await).map_err(|error| error.to_string())?
    }
}

fn error(error: impl ToString) -> String {
    error.to_string()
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

/// Uses the model on this PC from now on.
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
