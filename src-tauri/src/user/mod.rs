//! The person's notes, tags, clips, and collections, which live in the Archive.
//! Reads answer from the catalog, so they work while the Archive is disconnected. Edits need it.

pub mod records;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use fermata_core::archive::{
    self, Archive, Clip, ClipId, Collection, CollectionId, ItemId, UserWork, VersionId,
};
use fermata_core::channels::kind_of;
use fermata_core::index::Workspace;
use fermata_core::library::fold;
use fermata_core::tags::{SINGING, Tags, offered};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::media::{Library, Opened, blocking, lock};

/// An item's notes, tags, and clips. Empty before the person's first edit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UserWorkDto {
    /// Plain text.
    notes: String,
    /// Built-in tags by their keys, then the person's own in their order. Without `singing`,
    /// which the setlist holds.
    tags: Vec<String>,
    /// Keys of the built-in tags for what the item is, on or off. `singing` is one of a
    /// broadcast's.
    offered: Vec<String>,
    /// In the order they were made.
    clips: Vec<Clip>,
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

/// When the person added each item of a collection, in UTC. Lacks the items that an earlier build
/// added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct Added(#[specta(type = BTreeMap<ItemId, String>)] BTreeMap<ItemId, Timestamp>);

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CollectionDto {
    id: CollectionId,
    name: String,
    /// In the person's order. May name an item the Archive no longer holds.
    items: Vec<ItemId>,
    added: Added,
}

impl From<&Collection> for CollectionDto {
    fn from(collection: &Collection) -> Self {
        Self {
            id: collection.id(),
            name: collection.name.clone(),
            items: collection.items().to_vec(),
            added: Added(collection.added().clone()),
        }
    }
}

fn user_work_of(
    archive: &Archive,
    workspace: &Workspace,
    item: ItemId,
) -> Result<UserWorkDto, String> {
    let catalog = archive.catalog();
    let entry =
        (catalog.items.get(&item)).ok_or_else(|| archive::Error::UnknownItem(item).to_string())?;
    let error = |error: fermata_core::index::Error| error.to_string();
    let kind = kind_of(archive, workspace, entry).map_err(error)?;
    let mut tags = Tags::of_archive(archive, workspace)
        .map_err(error)?
        .of(&entry.record, kind);
    tags.retain(|tag| tag != SINGING);
    let work = catalog.user_work.get(&item);
    Ok(UserWorkDto {
        notes: work.map(|work| work.notes.clone()).unwrap_or_default(),
        tags,
        offered: (offered(kind).iter()).map(ToString::to_string).collect(),
        clips: work.map_or_else(Vec::new, |work| work.clips().to_vec()),
    })
}

/// Edits the item's user work now and returns it as saved.
fn edit_user_work(
    library: &Library,
    item: ItemId,
    edit: impl FnOnce(&mut UserWork),
) -> Result<UserWorkDto, String> {
    let mut archive = lock(&library.archive);
    let mut workspace = lock(&library.workspace);
    let _: archive::Saved = archive
        .edit_user_work(item, Timestamp::now(), &mut workspace, edit)
        .map_err(|error| error.to_string())?;
    user_work_of(&archive, &workspace, item)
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
    let collection = Collection::new(name, items, Timestamp::now());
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
    added: Added,
) -> Result<CollectionDto, String> {
    let mut archive = lock(&library.archive);
    let _: archive::Saved = archive
        .edit_collection(id, &mut lock(&library.workspace), |collection| {
            collection.name = name;
            collection.set_items(items, added.0);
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

/// The item's notes, tags, and clips.
#[tauri::command]
#[specta::specta]
pub async fn item_user_work(
    item: ItemId,
    opened: State<'_, Opened>,
) -> Result<UserWorkDto, String> {
    blocking(opened, move |library| {
        user_work_of(&lock(&library.archive), &lock(&library.workspace), item)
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

/// Puts a tag on the item or takes it off, a built-in one by its key. Leaves out `singing`, which
/// the setlist holds.
#[tauri::command]
#[specta::specta]
pub async fn set_item_tag(
    item: ItemId,
    tag: String,
    on: bool,
    opened: State<'_, Opened>,
) -> Result<UserWorkDto, String> {
    blocking(opened, move |library| {
        edit_user_work(&library, item, |work| work.set_tag(&tag, on))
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

/// Replaces a collection's name, its items in order, and when each was added. Each item may appear
/// once, and one whose time is unknown has none.
#[tauri::command]
#[specta::specta]
pub async fn update_collection(
    collection: CollectionId,
    name: String,
    items: Vec<ItemId>,
    added: Added,
    opened: State<'_, Opened>,
) -> Result<CollectionDto, String> {
    blocking(opened, move |library| {
        update_collection_in(&library, collection, name, items, added)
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
