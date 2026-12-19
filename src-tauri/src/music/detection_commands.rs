use super::*;

fn error(e: impl ToString) -> String {
    e.to_string()
}

fn target(
    library: &Library,
    item: ItemId,
    version: Option<VersionId>,
) -> Result<AudioInput, String> {
    let archive = lock(&library.archive);
    let entry = archive.catalog().items.get(&item).ok_or("missing item")?;
    let record = &entry.record;
    if let Some(id) = version {
        if !library.connected()
            || entry.missing.contains(&id)
            || !record.versions().iter().any(|v| v.id == id)
        {
            return Err("missing media".into());
        }
        Ok(AudioInput::Local(id))
    } else {
        if record.live == Some(Live::Provisional) {
            return Err("broadcast has not settled".into());
        }
        let source = record
            .source()
            .filter(|s| s.provider == Provider::Youtube)
            .ok_or("missing video")?;
        Ok(AudioInput::Remote {
            video: source.id.clone(),
            duration: record.duration,
        })
    }
}

#[tauri::command]
#[specta::specta]
pub async fn analyze_singing(
    item: ItemId,
    version: Option<VersionId>,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    blocking(opened, move |library| {
        let input = target(&library, item, version)?;
        if version.is_none()
            && lock(&library.workspace)
                .discovery(item)
                .map_err(error)?
                .is_some_and(|d| d.broadcast.is_some())
        {
            return Err("broadcast has not ended".into());
        }
        library.detection.enqueue(&library, item, input, true)
    })
    .await
}

#[derive(Serialize, Type)]
pub struct SingingInput {
    version: Option<VersionId>,
    primary: bool,
    available: bool,
    result: Option<AudioResult>,
}

/// Results remain readable offline, even if no runtime or media is installed.
#[tauri::command]
#[specta::specta]
pub async fn singing_inputs(
    item: ItemId,
    opened: State<'_, Opened>,
) -> Result<Vec<SingingInput>, String> {
    blocking(opened, move |library| {
        let archive = lock(&library.archive);
        let entry = archive.catalog().items.get(&item).ok_or("missing item")?;
        let record = &entry.record;
        let workspace = lock(&library.workspace);
        let mut inputs = Vec::new();
        for version in record.versions() {
            inputs.push(SingingInput {
                version: Some(version.id),
                primary: record.representative().is_some_and(|r| r.id == version.id),
                available: library.connected() && !entry.missing.contains(&version.id),
                result: workspace
                    .audio_result(&AudioInput::Local(version.id), None)
                    .map_err(error)?,
            });
        }
        if let Some(source) = record.source().filter(|s| s.provider == Provider::Youtube) {
            let input = AudioInput::Remote {
                video: source.id.clone(),
                duration: record.duration,
            };
            let available = record.live != Some(Live::Provisional)
                && !workspace
                    .discovery(item)
                    .map_err(error)?
                    .is_some_and(|d| d.broadcast.is_some());
            inputs.push(SingingInput {
                version: None,
                primary: false,
                available,
                result: workspace.audio_result(&input, None).map_err(error)?,
            });
        }
        Ok(inputs)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn singing_jobs(opened: State<'_, Opened>) -> Result<Vec<SingingJob>, String> {
    blocking(opened, |library| {
        Ok(lock(&library.detection.jobs)
            .iter()
            .map(|j| j.status.clone())
            .collect())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_singing(item: ItemId, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        let mut jobs = lock(&library.detection.jobs);
        if let Some(job) = jobs.iter_mut().find(|j| j.status.item == item) {
            job.cancel.cancel();
            if matches!(job.status.stage, SingingStage::Queued) {
                job.status.stage = SingingStage::Cancelled;
            }
        }
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn automatic_detection(opened: State<'_, Opened>) -> Result<bool, String> {
    blocking(opened, |l| {
        lock(&l.workspace).automatic_detection().map_err(error)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_automatic_detection(on: bool, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |l| {
        lock(&l.workspace)
            .set_setting("automatic_detection", if on { "on" } else { "off" })
            .map_err(error)
    })
    .await
}
