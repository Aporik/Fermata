use super::*;
use tempfile::TempDir;

pub(super) fn open(dir: &TempDir) -> Arc<Library> {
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

pub(super) fn registered(library: &Library) -> ChannelSummaryDto {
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
