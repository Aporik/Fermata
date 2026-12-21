//! Reads what `info.json` files tell of tags, tabs and audiences into the Workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::sync::{Mutex, MutexGuard};

use serde::Deserialize;

use super::Listed;
use crate::archive::{Archive, AttachmentKind, ChannelId, Tab};
use crate::index::{self, Info, Workspace};

/// Reads the newest `info.json` of each broadcast, whose category suggests a tag, and of each item
/// whose record does not tell its tab, once a file, and keeps what it tells in the Workspace. The
/// files of other items, often several MB, are left alone. Holds neither lock while it reads a
/// file. A file that cannot be read now waits for the next call. Returns the channels whose items
/// it read.
pub fn read_infos(
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    stopping: impl Fn() -> bool,
) -> index::Result<BTreeSet<ChannelId>> {
    let unread: Vec<_> = {
        let archive = lock(archive);
        let read = lock(workspace).info_files()?;
        let catalog = archive.catalog();
        let listed: BTreeMap<_, _> = (catalog.channels.iter())
            .map(|(id, channel)| (id, Listed::index(&channel.record)))
            .collect();
        (catalog.items.iter())
            .filter_map(|(&id, entry)| {
                let info = (entry.record.attachments().iter().rev())
                    .find(|attachment| attachment.kind == AttachmentKind::Info)?;
                let recorded = listed.get(&entry.owner)?.recorded(&entry.record, None);
                let wanted = matches!(recorded, None | Some(Tab::Live));
                (wanted && read.get(&id) != Some(&info.file)).then(|| {
                    let path = archive.root().join(&entry.folder).join(&info.file);
                    (entry.owner, id, info.file.clone(), path)
                })
            })
            .collect()
    };
    let mut changed = BTreeSet::new();
    for (owner, id, file, path) in unread {
        if stopping() {
            break;
        }
        if let Ok(bytes) = fs::read(path) {
            let info = parse(&bytes);
            lock(workspace).save_info(id, &file, info)?;
            changed.insert(owner);
        }
    }
    Ok(changed)
}

/// Damaged JSON tells nothing. Files of older yt-dlp versions have no `media_type`.
fn parse(info: &[u8]) -> Info {
    #[derive(Deserialize)]
    struct Json {
        categories: Option<Vec<String>>,
        live_status: Option<String>,
        media_type: Option<String>,
        webpage_url: Option<String>,
        original_url: Option<String>,
        availability: Option<String>,
    }
    let Ok(json) = serde_json::from_slice::<Json>(info) else {
        return Info::default();
    };
    let live = matches!(
        json.live_status.as_deref(),
        Some("is_live" | "was_live" | "post_live")
    );
    let short = [&json.webpage_url, &json.original_url]
        .into_iter()
        .flatten()
        .any(|url| url.contains("youtube.com/shorts/"));
    Info {
        gaming: (json.categories.iter().flatten()).any(|category| category == "Gaming"),
        tab: match json.media_type.as_deref() {
            _ if live => Some(Tab::Live),
            Some("livestream") => Some(Tab::Live),
            Some("short") => Some(Tab::Shorts),
            _ if short => Some(Tab::Shorts),
            Some("video") => Some(Tab::Videos),
            _ => None,
        },
        members: json.availability.as_deref() == Some("subscriber_only"),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Attachment, Channel, Item};

    #[test]
    fn info_tells_a_broadcast_and_a_short() {
        for (info, tab) in [
            (
                r#"{"live_status":"was_live","media_type":"video"}"#,
                Some(Tab::Live),
            ),
            (
                r#"{"live_status":"not_live","media_type":"livestream"}"#,
                Some(Tab::Live),
            ),
            (r#"{"media_type":"short"}"#, Some(Tab::Shorts)),
            (
                r#"{"webpage_url":"https://www.youtube.com/shorts/aaaaaaaaaaa"}"#,
                Some(Tab::Shorts),
            ),
            (r#"{"media_type":"video"}"#, Some(Tab::Videos)),
            (
                r#"{"webpage_url":"https://www.youtube.com/watch?v=aaaaaaaaaaa"}"#,
                None,
            ),
            ("not json", None),
        ] {
            assert_eq!(parse(info.as_bytes()).tab, tab, "{info}");
        }
    }

    #[test]
    fn info_tells_a_video_for_members() {
        assert!(parse(br#"{"availability":"subscriber_only"}"#).members);
        assert!(!parse(br#"{"availability":"public"}"#).members);
        assert!(!parse(b"{}").members);
    }

    #[test]
    fn an_unlisted_item_takes_the_tab_of_its_saved_info() {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("ws")).unwrap();
        let channel = Channel::new("Imported", vec![]);
        let id = channel.id();
        let _saved = archive.create_channel(&channel, &mut workspace).unwrap();
        for info in [Some(r#"{"live_status":"was_live"}"#), None] {
            let attachments: Vec<_> = (info.iter())
                .map(|info| {
                    let attachment = Attachment {
                        file: "info.json".into(),
                        kind: AttachmentKind::Info,
                        chat: None,
                    };
                    let staged = archive.stage_attachment(attachment).unwrap();
                    fs::write(staged.path(), info).unwrap();
                    staged
                })
                .collect();
            let item = Item::new(if info.is_some() { "stream" } else { "file" }, None);
            let _saved = archive
                .create_item(id, &item, None, &attachments, &mut workspace)
                .unwrap();
        }
        let (archive, workspace) = (Mutex::new(archive), Mutex::new(workspace));
        let read = || read_infos(&archive, &workspace, || false).unwrap();
        assert_eq!(read(), BTreeSet::from([id]));
        assert!(read().is_empty());
        let detail = super::super::channel_detail(&lock(&archive), &lock(&workspace), id).unwrap();
        for item in detail.items {
            let expected = if item.title == "stream" {
                Tab::Live
            } else {
                Tab::Videos
            };
            assert_eq!(item.tab, expected, "{}", item.title);
        }
    }
}
