//! The person's notes, tags, favorites, clips, and collections, which live in the Archive.
//! Reads answer from the catalog, so they work while the Archive is disconnected. Edits need it.

#[cfg(test)]
mod tests;

use std::sync::Arc;

use fermata_core::archive::{
    self, Archive, Clip, ClipId, Collection, CollectionId, ItemId, UserWork, VersionId,
};
use fermata_core::library::fold;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::media::{Library, Opened, lock};

/// An item's notes, tags, favorite mark, and clips. Empty before the person's first edit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UserWorkDto {
    /// Plain text.
    notes: String,
    /// In the person's order.
    tags: Vec<String>,
    favorite: bool,
    /// In the order they were made.
    clips: Vec<ClipDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipDto {
    id: ClipId,
    name: String,
    /// The version the clip was made on.
    version: VersionId,
    /// Seconds on the item's clock: broadcast time on a live item, otherwise the time of
    /// `version`.
    start: f64,
    end: f64,
}

/// A clip to save. Without `id`, a new clip.
#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipInput {
    id: Option<ClipId>,
    name: String,
    version: VersionId,
    start: f64,
    end: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionDto {
    id: CollectionId,
    name: String,
    /// In the person's order. May name an item the Archive no longer holds.
    items: Vec<ItemId>,
}

impl From<&UserWork> for UserWorkDto {
    fn from(work: &UserWork) -> Self {
        Self {
            notes: work.notes.clone(),
            tags: work.tags().to_vec(),
            favorite: work.favorite,
            clips: (work.clips().iter())
                .map(|clip| ClipDto {
                    id: clip.id(),
                    name: clip.name.clone(),
                    version: clip.version,
                    start: clip.start,
                    end: clip.end,
                })
                .collect(),
        }
    }
}

impl From<&Collection> for CollectionDto {
    fn from(collection: &Collection) -> Self {
        Self {
            id: collection.id(),
            name: collection.name.clone(),
            items: collection.items.clone(),
        }
    }
}

fn user_work_of(archive: &Archive, item: ItemId) -> Result<UserWorkDto, String> {
    if !archive.catalog().items.contains_key(&item) {
        return Err(archive::Error::UnknownItem(item).to_string());
    }
    Ok(archive
        .catalog()
        .user_work
        .get(&item)
        .map(UserWorkDto::from)
        .unwrap_or_default())
}

/// Edits the item's user work now and returns it as saved.
fn edit_user_work(
    library: &Library,
    item: ItemId,
    edit: impl FnOnce(&mut UserWork),
) -> Result<UserWorkDto, String> {
    let mut archive = lock(&library.archive);
    let _: archive::Saved = archive
        .edit_user_work(item, Timestamp::now(), &mut lock(&library.workspace), edit)
        .map_err(|error| error.to_string())?;
    user_work_of(&archive, item)
}

fn save_clip(library: &Library, item: ItemId, input: ClipInput) -> Result<UserWorkDto, String> {
    let mut found = true;
    let saved = edit_user_work(library, item, |work| match input.id {
        Some(id) => match work.clip_mut(id) {
            Some(clip) => {
                clip.name = input.name;
                clip.version = input.version;
                clip.start = input.start;
                clip.end = input.end;
            }
            None => found = false,
        },
        None => work.add_clip(Clip::new(input.name, input.version, input.start, input.end)),
    })?;
    if found {
        Ok(saved)
    } else {
        Err("the clip is no longer in the item".to_owned())
    }
}

/// Sorted by name, ignoring case, width, and kana script.
fn collections_of(archive: &Archive) -> Vec<CollectionDto> {
    let mut collections: Vec<_> = archive.catalog().collections.values().collect();
    collections.sort_by_cached_key(|collection| (fold(&collection.name), collection.id()));
    collections.into_iter().map(CollectionDto::from).collect()
}

fn create_collection_in(
    library: &Library,
    name: String,
    items: Vec<ItemId>,
) -> Result<CollectionDto, String> {
    let collection = Collection::new(name, items);
    let _: archive::Saved = lock(&library.archive)
        .create_collection(&collection, &mut lock(&library.workspace))
        .map_err(|error| error.to_string())?;
    Ok(CollectionDto::from(&collection))
}

fn update_collection_in(
    library: &Library,
    id: CollectionId,
    name: String,
    items: Vec<ItemId>,
) -> Result<CollectionDto, String> {
    let mut archive = lock(&library.archive);
    let _: archive::Saved = archive
        .edit_collection(id, &mut lock(&library.workspace), |collection| {
            collection.name = name;
            collection.items = items;
        })
        .map_err(|error| error.to_string())?;
    let saved = &archive.catalog().collections[&id];
    Ok(CollectionDto::from(saved))
}

fn delete_collection_in(library: &Library, id: CollectionId) -> Result<(), String> {
    let _: archive::Saved = lock(&library.archive)
        .delete_collection(id, &mut lock(&library.workspace))
        .map_err(|error| error.to_string())?;
    Ok(())
}

async fn blocking<T: Send + 'static>(
    opened: State<'_, Opened>,
    work: impl FnOnce(Arc<Library>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let library = opened.inner().clone()?;
    tauri::async_runtime::spawn_blocking(move || work(library))
        .await
        .map_err(|error| error.to_string())?
}

/// The item's notes, tags, favorite mark, and clips.
#[tauri::command]
#[specta::specta]
pub async fn item_user_work(
    item: ItemId,
    opened: State<'_, Opened>,
) -> Result<UserWorkDto, String> {
    blocking(opened, move |library| {
        user_work_of(&lock(&library.archive), item)
    })
    .await
}

/// Replaces the item's notes and returns its user work as saved.
#[tauri::command]
#[specta::specta]
pub async fn set_item_notes(
    item: ItemId,
    notes: String,
    opened: State<'_, Opened>,
) -> Result<UserWorkDto, String> {
    blocking(opened, move |library| {
        edit_user_work(&library, item, |work| work.notes = notes)
    })
    .await
}

/// Replaces the item's tags, keeping each once, trimmed, in the given order.
#[tauri::command]
#[specta::specta]
pub async fn set_item_tags(
    item: ItemId,
    tags: Vec<String>,
    opened: State<'_, Opened>,
) -> Result<UserWorkDto, String> {
    blocking(opened, move |library| {
        edit_user_work(&library, item, |work| work.set_tags(tags))
    })
    .await
}

/// Marks the item a favorite, or clears the mark.
#[tauri::command]
#[specta::specta]
pub async fn set_item_favorite(
    item: ItemId,
    favorite: bool,
    opened: State<'_, Opened>,
) -> Result<UserWorkDto, String> {
    blocking(opened, move |library| {
        edit_user_work(&library, item, |work| work.favorite = favorite)
    })
    .await
}

/// Adds a clip, or replaces the one with the same ID. A clip that is new or moves to another
/// version must name a version the item lists.
#[tauri::command]
#[specta::specta]
pub async fn save_item_clip(
    item: ItemId,
    clip: ClipInput,
    opened: State<'_, Opened>,
) -> Result<UserWorkDto, String> {
    blocking(opened, move |library| save_clip(&library, item, clip)).await
}

/// Deletes a clip. One already gone is not an error.
#[tauri::command]
#[specta::specta]
pub async fn delete_item_clip(
    item: ItemId,
    clip: ClipId,
    opened: State<'_, Opened>,
) -> Result<UserWorkDto, String> {
    blocking(opened, move |library| {
        edit_user_work(&library, item, |work| {
            work.remove_clip(clip);
        })
    })
    .await
}

/// Every collection, sorted by name.
#[tauri::command]
#[specta::specta]
pub async fn list_collections(opened: State<'_, Opened>) -> Result<Vec<CollectionDto>, String> {
    blocking(opened, move |library| {
        Ok(collections_of(&lock(&library.archive)))
    })
    .await
}

/// Saves a new collection. Each item may appear once.
#[tauri::command]
#[specta::specta]
pub async fn create_collection(
    name: String,
    items: Vec<ItemId>,
    opened: State<'_, Opened>,
) -> Result<CollectionDto, String> {
    blocking(opened, move |library| {
        create_collection_in(&library, name, items)
    })
    .await
}

/// Replaces a collection's name and items, in order. Each item may appear once.
#[tauri::command]
#[specta::specta]
pub async fn update_collection(
    collection: CollectionId,
    name: String,
    items: Vec<ItemId>,
    opened: State<'_, Opened>,
) -> Result<CollectionDto, String> {
    blocking(opened, move |library| {
        update_collection_in(&library, collection, name, items)
    })
    .await
}

/// Deletes a collection, as the person asks. Its items stay.
#[tauri::command]
#[specta::specta]
pub async fn delete_collection(
    collection: CollectionId,
    opened: State<'_, Opened>,
) -> Result<(), String> {
    blocking(opened, move |library| {
        delete_collection_in(&library, collection)
    })
    .await
}
