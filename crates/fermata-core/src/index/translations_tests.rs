use super::*;
use crate::translation::{Glossary, Message, Model};
use crate::youtube::chat::playback::ChatRun;

fn open() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
    (dir, workspace)
}

fn key(line: &str) -> Key {
    let run = ChatRun::Text { text: line.into() };
    let message = Message::chat(&[run], &Glossary::default()).unwrap();
    let source = message.sources().next().unwrap();
    source.key(&Model::File("a".into()))
}

#[test]
fn answers_are_kept_and_a_rejected_one_is_known() {
    let (_dir, mut w) = open();
    let (good, bad, new) = (key("いい"), key("だめ"), key("まだ"));
    w.save_translations(&[(good, Some("좋아".into())), (bad, None)])
        .unwrap();
    let found = w.translations(&[good, bad, new]).unwrap();
    assert_eq!(
        found,
        HashMap::from([(good, Some("좋아".into())), (bad, None)])
    );
    w.save_translations(&[(good, Some("좋다".into()))]).unwrap();
    assert_eq!(
        w.translations(&[good]).unwrap()[&good].as_deref(),
        Some("좋다")
    );
}

#[test]
fn a_full_table_drops_its_oldest_tenth() {
    let (_dir, mut w) = open();
    let keys: Vec<Key> = (0..21).map(|n| key(&format!("いち{n}"))).collect();
    let rows: Vec<_> = keys.iter().map(|key| (*key, Some("하나".into()))).collect();
    let mut kept = |rows: &[(Key, Option<String>)]| {
        w.save_translations_within(rows, 20).unwrap();
        let found = w.translations(&keys).unwrap();
        keys.iter()
            .map(|key| found.contains_key(key))
            .collect::<Vec<_>>()
    };
    assert!(kept(&rows[..20])[..20].iter().all(|kept| *kept));
    // Saving a known answer again takes no room.
    assert!(kept(&rows[..1])[..20].iter().all(|kept| *kept));
    let last = kept(&rows[20..]);
    assert_eq!(last.iter().position(|kept| *kept), Some(3));
    assert!(last[3..].iter().all(|kept| *kept));
}

#[test]
fn a_save_reads_only_the_ends_of_a_table_with_room() {
    let (_dir, mut w) = open();
    let rows: Vec<_> = (0..1000)
        .map(|n| (key(&format!("いち{n}")), None))
        .collect();
    w.save_translations(&rows).unwrap();
    let mut statement = w.db.prepare(DROP_OLDEST).unwrap();
    // The table is nearly full, so its oldest rows are already in the range that would go.
    let (most, kept) = (1001, 900);
    assert_eq!(statement.execute([most, kept]).unwrap(), 0);
    let steps = statement.get_status(rusqlite::StatementStatus::VmStep);
    assert!(steps < 100, "{steps}");
}

#[test]
fn a_hosts_names_are_kept_even_when_there_are_none() {
    let (_dir, mut w) = open();
    let name = Name {
        written: "水野".into(),
        hangul: "미즈노".into(),
    };
    let (some, none) = (key("いち"), key("に。"));
    w.save_host_names(some, std::slice::from_ref(&name))
        .unwrap();
    w.save_host_names(none, &[]).unwrap();
    assert_eq!(w.host_names(some).unwrap(), Some(vec![name]));
    assert_eq!(w.host_names(none).unwrap(), Some(vec![]));
    assert_eq!(w.host_names(key("さん")).unwrap(), None);
}

#[test]
fn a_workspace_without_the_table_gains_it_and_keeps_its_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.db");
    let mut w = Workspace::open(&path).unwrap();
    w.set_setting("theme", "dark").unwrap();
    w.db.execute_batch("DROP TABLE translations; PRAGMA user_version=22;")
        .unwrap();
    drop(w);
    let mut w = Workspace::open(&path).unwrap();
    w.save_translations(&[(key("いい"), None)]).unwrap();
    assert_eq!(w.setting("theme").unwrap().as_deref(), Some("dark"));
}
