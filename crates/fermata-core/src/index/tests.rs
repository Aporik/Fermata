use super::*;
use crate::archive::{Archive, Channel, Item, Saved};

impl Workspace {
    pub(crate) fn fail_fast_when_blocked(&self) {
        self.db.busy_timeout(Duration::ZERO).unwrap();
    }
}

#[test]
fn a_workspace_indexes_one_archive_and_keeps_settings_apart() {
    let dir = tempfile::tempdir().unwrap();
    let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let mut first = Archive::create(dir.path().join("first")).unwrap();
    let mut second = Archive::create(dir.path().join("second")).unwrap();
    let channel = Channel::new("Creator", vec![]);
    let item = Item::new("Video", None);
    for result in [
        first.create_channel(&channel, &mut workspace),
        first.create_item(channel.id(), &item, None, &[], &mut workspace),
    ] {
        assert!(matches!(result, Ok(Saved::Indexed)));
    }
    workspace.set_setting("theme", "dark").unwrap();

    assert!(matches!(
        second.reindex(&mut workspace),
        Err(Error::DifferentArchive)
    ));
    assert!(matches!(
        second.create_channel(&Channel::new("Other", vec![]), &mut workspace),
        Ok(Saved::IndexStale(Error::DifferentArchive))
    ));
    drop((first, second, workspace));

    let workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    assert_eq!(workspace.items().unwrap()[&item.id()].record, item);
    assert_eq!(workspace.channels().unwrap()[&channel.id()].record, channel);
    assert_eq!(workspace.setting("theme").unwrap().as_deref(), Some("dark"));
    assert_eq!(workspace.setting("absent").unwrap(), None);
}

#[test]
fn a_newer_workspace_is_left_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let newer = Connection::open(&path).unwrap();
    newer.pragma_update(None, "user_version", 2).unwrap();
    assert!(matches!(
        Workspace::open(&path),
        Err(Error::UnsupportedSchema(2))
    ));
    let tables: i64 = newer
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .unwrap();
    assert_eq!(tables, 0);
}
