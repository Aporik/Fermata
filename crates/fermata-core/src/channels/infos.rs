//! Reads what `info.json` files tell of tags, tabs and audiences into the Workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::sync::{Mutex, MutexGuard};

use serde::Deserialize;

use super::Listed;
use crate::archive::{Archive, AttachmentKind, ChannelId, Tab};
use crate::index::{self, Info, Workspace};

/// Reads the newest `info.json` of each item that can be a broadcast, whose category suggests a tag
/// and whose tab the file helps to tell, once a file, and keeps what it tells in the Workspace. The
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
                let upload = matches!(
                    listed.get(&entry.owner)?.tab(&entry.record),
                    Some(Tab::Videos | Tab::Shorts)
                );
                let wanted = entry.record.live.is_some() || !upload;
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

/// Damaged JSON tells nothing.
fn parse(info: &[u8]) -> Info {
    #[derive(Deserialize)]
    struct Json {
        categories: Option<Vec<String>>,
        availability: Option<String>,
    }
    let Ok(json) = serde_json::from_slice::<Json>(info) else {
        return Info::default();
    };
    Info {
        gaming: (json.categories.iter().flatten()).any(|category| category == "Gaming"),
        tab: Tab::said(info),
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
