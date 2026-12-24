use std::sync::atomic::{AtomicUsize, Ordering};

use fermata_core::youtube::account::{Answer, Innertube};
use serde_json::Value;
use tempfile::TempDir;

use super::*;

/// A signed-in member whose members-only playlist has two pages, three videos in all.
#[derive(Default)]
pub(crate) struct Member {
    pub requests: AtomicUsize,
}

impl Innertube for Member {
    fn signed_in(&self) -> bool {
        true
    }

    fn browse(&self, body: Value) -> Answer {
        self.requests.fetch_add(1, Ordering::Relaxed);
        Answer::Http(
            200,
            if body.get("continuation").is_some() {
                include_str!(
                    "../../../crates/fermata-core/src/youtube/catalog/fixtures/members-2.json"
                )
            } else {
                include_str!(
                    "../../../crates/fermata-core/src/youtube/catalog/fixtures/members-lockup.json"
                )
            }
            .into(),
        )
    }
}

pub(crate) const MEMBERS_ONLY: [&str; 3] = ["mem-recent1", "mem-older2", "mem-oldest3"];

pub(crate) fn open(dir: &TempDir) -> Arc<Library> {
    let root = dir.path().join("archive");
    std::fs::create_dir_all(&root).unwrap();
    Arc::new(
        Library::open_at(
            &root,
            Some(root.as_os_str()),
            &dir.path().join("workspaces"),
        )
        .unwrap(),
    )
}

/// Runs `sql` on the Workspace beside its open connection, as to add a trigger that refuses a write.
pub(crate) fn on_workspace(dir: &TempDir, sql: &str) {
    let file = std::fs::read_dir(dir.path().join("workspaces"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|kind| kind == "sqlite"));
    rusqlite::Connection::open(file.unwrap())
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

pub(crate) fn registered(library: &Library) -> ChannelSummary {
    change(library, |a, w| {
        channels::register_youtube_channel(
            a,
            w,
            SourceId::youtube("UC0123456789abcdefghij_-"),
            "Example",
            channels::now(),
        )
    })
    .unwrap()
}

#[test]
fn custom_name_and_linked_sources_survive_reindex() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let summary = registered(&library);
    let id = summary.id;
    let other = SourceId::youtube("UC0123456789abcdefghij_2");
    change(&library, |a, w| {
        channels::rename_channel(a, w, id, "Custom")?;
        Ok(id)
    })
    .unwrap();
    let link = |a: &mut Archive, w: &mut Workspace| {
        channels::link_youtube_source(a, w, id, other.clone(), channels::now())?;
        Ok(id)
    };
    change(&library, link).unwrap();
    assert!(change(&library, link).is_err());
    drop(library);
    let library = open(&dir);
    let channel = detail(&library, id).unwrap();
    assert_eq!(channel.name, "Custom");
    assert_eq!(channel.sources, [summary.sources[0].clone(), other]);
    assert!(channel.subscribed);
    assert_eq!(lock(&library.archive).catalog().channels.len(), 1);
}

#[test]
fn registering_and_linking_keep_what_youtube_calls_each_source() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&dir);
    let linked = |id: &str, name: Option<&str>, handle: Option<&str>| LinkedSourceDto {
        source: SourceId::youtube(id),
        name: name.map(str::to_owned),
        handle: handle.map(str::to_owned),
    };
    let (first, second) = ("UC0123456789abcdefghij_1", "UC0123456789abcdefghij_2");
    let named = |id: &str| {
        let name = lock(&library.workspace).source_name(&SourceId::youtube(id));
        name.unwrap().map(|known| (known.name, known.handle))
    };
    let creator = Some(("Creator".to_owned(), Some("@creator".to_owned())));

    let found = linked(first, Some("Creator"), Some("@creator"));
    let id = register(&library, "Mine", found).unwrap().id;
    assert_eq!(named(first), creator);
    assert_eq!(detail(&library, id).unwrap().name, "Mine");

    link(&library, id, linked(second, Some("Second"), None)).unwrap();
    assert_eq!(named(second), Some(("Second".to_owned(), None)));

    // A kept channel registers again without a lookup.
    lock(&library.workspace).unsubscribe(id).unwrap();
    register(&library, "Mine", linked(first, None, None)).unwrap();
    assert_eq!(named(first), creator);
}

#[test]
fn avatar_data_urls_handle_padding_and_binary_bytes() {
    assert_eq!(
        avatar_data_url(b"f", "image/png"),
        "data:image/png;base64,Zg=="
    );
    assert_eq!(
        avatar_data_url(b"fo", "image/png"),
        "data:image/png;base64,Zm8="
    );
    assert_eq!(
        avatar_data_url(&[255, 216, 255], "image/jpeg"),
        "data:image/jpeg;base64,/9j/"
    );
}
