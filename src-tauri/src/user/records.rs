//! The person's screenshots, clips, and notes across every item, as `내 기록` lists them.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use fermata_core::MediaKind;
use fermata_core::archive::{Clip, ItemId, Provider, VersionId};
use fermata_core::library::{self, LibraryItem, MediaState};
use jiff::Timestamp;
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, State};

use crate::media::screenshots::{self, Size};
use crate::media::{Library, Opened, blocking, lock};

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordsDto {
    /// Each item a record names, once. One the Archive no longer holds is left out.
    items: Vec<LibraryItem>,
    /// Newest first.
    screenshots: Vec<ScreenshotDto>,
    /// Items with a clip or a note, last edited first.
    pub(crate) work: Vec<ItemRecordsDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotDto {
    id: String,
    /// The PNG's name as saved.
    file: String,
    item: ItemId,
    /// The version that played alone, which `seconds` then count in. Else they count on the
    /// item's clock.
    version: Option<VersionId>,
    seconds: f64,
    /// The PNG's size. `None` where it is not where it was saved.
    picture: Option<Size>,
    /// When the PNG was written, in UTC. `None` where it is not where it was saved.
    #[specta(type = Option<String>)]
    taken: Option<Timestamp>,
    /// The moment still plays, from saved media or online.
    playable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ItemRecordsDto {
    item: ItemId,
    /// When the person last changed them, in UTC.
    #[specta(type = String)]
    edited: Timestamp,
    /// The item has a picture, so its clips export with one.
    video: bool,
    /// Plain text.
    notes: String,
    /// In the order they were made.
    pub(crate) clips: Vec<Clip>,
}

/// The person's screenshots, clips, and notes across every item.
#[tauri::command]
#[specta::specta]
pub async fn my_records(opened: State<'_, Opened>, app: AppHandle) -> Result<RecordsDto, String> {
    let folder = screenshots::folder(&app)?;
    blocking(opened, move |library| records(&library, &folder)).await
}

pub(crate) fn records(library: &Library, folder: &Path) -> Result<RecordsDto, String> {
    // Read under both locks, so a save or promotion lands wholly before or after the list.
    let (taken, work, listed, items) = {
        let archive = lock(&library.archive);
        let workspace = lock(&library.workspace);
        let catalog = archive.catalog();
        let taken = workspace.screenshots().map_err(|error| error.to_string())?;
        let mut work: Vec<_> = (catalog.user_work.values())
            .filter(|work| !work.clips().is_empty() || !work.notes.trim().is_empty())
            .collect();
        work.sort_by_key(|work| (Reverse(work.edited()), work.item()));
        let work: Vec<_> = (work.into_iter())
            .map(|work| {
                let entry = catalog.items.get(&work.item());
                let shown = entry.and_then(|entry| entry.record.representative());
                ItemRecordsDto {
                    item: work.item(),
                    edited: work.edited(),
                    video: shown.is_some_and(|version| version.kind == MediaKind::Video),
                    notes: work.notes.clone(),
                    clips: work.clips().to_vec(),
                }
            })
            .collect();
        // The versions that played alone and still can.
        let listed: HashSet<VersionId> = (taken.iter())
            .filter_map(|shot| {
                let version = shot.moment.version?;
                let entry = catalog.items.get(&shot.moment.item)?;
                let mut versions = entry.record.versions().iter();
                (versions.any(|one| one.id == version) && !entry.missing.contains(&version))
                    .then_some(version)
            })
            .collect();
        let named: BTreeSet<ItemId> = (taken.iter().map(|shot| shot.moment.item))
            .chain(work.iter().map(|records| records.item))
            .collect();
        let named: Vec<_> = named.into_iter().collect();
        let items = library::items(&workspace, &named).map_err(|error| error.to_string())?;
        (taken, work, listed, items)
    };
    let playing: HashSet<ItemId> = (items.iter())
        .filter(|item| match item.media {
            MediaState::Saved => true,
            MediaState::MetadataOnly => {
                (item.source.as_ref()).is_some_and(|source| source.provider == Provider::Youtube)
            }
            MediaState::FileMissing => false,
        })
        .map(|item| item.id)
        .collect();

    let pictures = screenshots::pictures(library, folder, &taken);
    let screenshots = taken
        .into_iter()
        .map(|shot| {
            let picture = pictures.get(&shot.id);
            ScreenshotDto {
                picture: picture.map(|picture| picture.size),
                taken: picture.map(|picture| picture.taken),
                playable: match shot.moment.version {
                    Some(version) => listed.contains(&version),
                    None => playing.contains(&shot.moment.item),
                },
                id: shot.id,
                file: shot.file,
                item: shot.moment.item,
                version: shot.moment.version,
                seconds: shot.moment.seconds,
            }
        })
        .collect();
    Ok(RecordsDto {
        items,
        screenshots,
        work,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use fermata_core::archive::{Item, Origin, SourceId};
    use fermata_core::index::Moment;

    use super::*;
    use crate::channels::tests::{open, registered};

    /// Adds an item with a version for each of `payloads`. The first is its representative.
    fn item(library: &Library, title: &str, payloads: &[&[u8]]) -> (ItemId, Vec<VersionId>) {
        sourced(library, title, None, payloads)
    }

    fn sourced(
        library: &Library,
        title: &str,
        source: Option<SourceId>,
        payloads: &[&[u8]],
    ) -> (ItemId, Vec<VersionId>) {
        let known = (lock(&library.archive).catalog().channels.keys())
            .next()
            .copied();
        let channel = known.unwrap_or_else(|| registered(library).id);
        let item = Item::new(title, source);
        let mut archive = lock(&library.archive);
        let workspace = &mut lock(&library.workspace);
        let _saved = archive
            .create_item(channel, &item, None, &[], workspace)
            .unwrap();
        let mut versions = Vec::new();
        for payload in payloads {
            let media = archive
                .stage_media(MediaKind::Video, Origin::Download)
                .unwrap();
            fs::write(media.path(), payload).unwrap();
            versions.push(media.version().id);
            let _saved = archive
                .update_item(item.id(), Some(&media), &[], workspace, |_| {})
                .unwrap();
        }
        (item.id(), versions)
    }

    fn write(library: &Library, item: ItemId, notes: &str, clip: Option<Clip>) {
        let _saved = lock(&library.archive)
            .edit_user_work(
                item,
                Timestamp::now(),
                &mut lock(&library.workspace),
                |work| {
                    work.notes = notes.into();
                    if let Some(clip) = clip {
                        work.add_clip(clip);
                    }
                },
            )
            .unwrap();
    }

    fn shoot(library: &Library, folder: &Path, moment: Moment, picture: &[u8]) {
        let png = [
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x09",
            picture,
        ]
        .concat();
        assert_eq!(screenshots::save(library, folder, moment, &png), Ok(true));
    }

    fn on_item(item: ItemId, seconds: f64) -> Moment {
        Moment {
            item,
            version: None,
            seconds,
        }
    }

    #[test]
    fn screenshots_of_items_with_one_title_keep_their_own_item_through_a_name_collision() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        let (first, _) = item(&library, "Same", &[b"one"]);
        let (second, _) = item(&library, "Same", &[b"two"]);
        shoot(&library, &folder, on_item(first, 62.2), b"first");
        shoot(&library, &folder, on_item(second, 62.9), b"second");

        let found = records(&library, &folder).unwrap();
        let shown: Vec<_> = (found.screenshots.iter())
            .map(|one| (one.file.as_str(), one.item, one.seconds, one.playable))
            .collect();
        assert_eq!(
            shown,
            [
                ("Same 0-01-02 (2).png", second, 62.9, true),
                ("Same 0-01-02.png", first, 62.2, true),
            ]
        );
        assert_eq!(found.items.len(), 2);
        let (bytes, _) = screenshots::image(&library, &folder, &found.screenshots[1].id).unwrap();
        assert!(bytes.ends_with(b"first"));
        // The save names only what the Workspace links.
        assert!(screenshots::image(&library, &folder, "../Same 0-01-02.png").is_none());
    }

    #[test]
    fn a_missing_png_keeps_its_moment_and_never_shows_a_later_picture() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        let (first, _) = item(&library, "Same", &[b"one"]);
        let (second, _) = item(&library, "Same", &[b"two"]);
        shoot(&library, &folder, on_item(first, 5.0), b"first");
        fs::remove_file(folder.join("Same 0-00-05.png")).unwrap();
        let found = records(&library, &folder).unwrap();
        assert_eq!(found.screenshots[0].picture, None);
        assert_eq!(found.screenshots[0].taken, None);
        assert!(found.screenshots[0].playable);

        // The freed name goes to another item's picture.
        shoot(&library, &folder, on_item(second, 5.0), b"second");
        let found = records(&library, &folder).unwrap();
        let shown: Vec<_> = (found.screenshots.iter())
            .map(|one| (one.item, one.picture.is_some(), one.playable))
            .collect();
        assert_eq!(shown, [(second, true, true), (first, false, true)]);
    }

    #[test]
    fn a_screenshot_of_an_unsaved_item_plays_only_from_youtube() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        let youtube = SourceId::youtube("abcDEF_-123");
        for (source, seconds) in [(None, 1.0), (Some(youtube), 2.0)] {
            let item = sourced(&library, "Video", source, &[]).0;
            shoot(&library, &folder, on_item(item, seconds), b"frame");
        }
        let found = records(&library, &folder).unwrap();
        let shown: Vec<_> = (found.screenshots.iter())
            .map(|one| (one.seconds, one.playable))
            .collect();
        assert_eq!(shown, [(2.0, true), (1.0, false)]);
    }

    #[test]
    fn a_version_playing_alone_plays_only_while_the_item_lists_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        let (item, versions) = item(&library, "Video", &[b"shown", b"alone"]);
        let gone = "00000000-0000-4000-8000-000000000001".parse().unwrap();
        for version in [versions[1], gone] {
            let alone = Moment {
                version: Some(version),
                ..on_item(item, 3.5)
            };
            shoot(&library, &folder, alone, b"frame");
        }
        let shown = |found: RecordsDto| -> Vec<_> {
            (found.screenshots.iter())
                .map(|one| (one.version, one.seconds, one.playable))
                .collect()
        };
        assert_eq!(
            shown(records(&library, &folder).unwrap()),
            [(Some(gone), 3.5, false), (Some(versions[1]), 3.5, true)]
        );

        // Found missing at the next scan, it stays listed.
        let file = {
            let archive = lock(&library.archive);
            let entry = &archive.catalog().items[&item];
            let version = &entry.record.versions()[1];
            (archive.root().join(&entry.folder)).join(version.file_name())
        };
        drop(library);
        fs::remove_file(file).unwrap();
        let library = open(&dir);
        let found = shown(records(&library, &folder).unwrap());
        assert_eq!(found[1], (Some(versions[1]), 3.5, false));
    }

    #[test]
    fn a_copied_archive_lists_only_its_clips_and_notes_in_a_fresh_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let library = open(&dir);
        let folder = dir.path().join("pictures");
        let (clipped, versions) = item(&library, "Clipped", &[b"one"]);
        let (noted, _) = item(&library, "Noted", &[]);
        let (untouched, _) = item(&library, "Blank note", &[b"three"]);
        let clip = Clip::new("Song", versions[0], 1.0, 2.0, Timestamp::now());
        write(&library, clipped, "", Some(clip.clone()));
        write(&library, noted, "0:42 opening\n1:02:10 last song", None);
        write(&library, untouched, " \n", None);
        shoot(&library, &folder, on_item(clipped, 1.5), b"frame");
        let before = records(&library, &folder).unwrap();
        assert_eq!(before.screenshots.len(), 1);
        assert!(before.work[0].edited >= before.work[1].edited);
        // Last edited first.
        assert_eq!(
            before.work,
            [
                ItemRecordsDto {
                    item: noted,
                    edited: before.work[0].edited,
                    video: false,
                    notes: "0:42 opening\n1:02:10 last song".into(),
                    clips: vec![],
                },
                ItemRecordsDto {
                    item: clipped,
                    edited: before.work[1].edited,
                    video: true,
                    notes: String::new(),
                    clips: vec![clip],
                },
            ]
        );

        let root = lock(&library.archive).root().to_owned();
        drop(library);
        let copy = dir.path().join("copy");
        copy_folder(&root, &copy);
        let archive = fermata_core::archive::Archive::open(&copy).unwrap();
        let library = Library::new(archive, &dir.path().join("fresh")).unwrap();
        let after = records(&library, &folder).unwrap();
        assert_eq!(after.screenshots, []);
        assert_eq!((after.items, after.work), (before.items, before.work));
    }

    fn copy_folder(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_folder(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
}
