use std::cell::RefCell;
use std::time::{Duration, Instant};

use fermata_core::archive::music::{
    Correction, Observation, Setlist, Snapshot, SongKind, SourceKind,
};
use fermata_core::archive::{self, Archive, Channel, Item, ItemId, SourceId};
use fermata_core::index::Workspace;
use fermata_core::music::Paced;
use jiff::Timestamp;

use super::*;
use crate::media::lock;

const KAZE: &str = "6f0a3c49-27c1-4f0e-9a8e-0d6d1c2b7a10";
const KUMO: &str = "2b1c0d4e-5a6f-4b7c-8d9e-0f1a2b3c4d5e";

/// Answers `Kaze / Kumo` with one Work-less studio recording and everything else with nothing,
/// or fails every request while `down`.
#[derive(Default)]
struct Fake {
    down: bool,
    calls: RefCell<Vec<(String, Instant)>>,
}

impl Fake {
    fn urls(&self) -> Vec<String> {
        self.calls
            .borrow()
            .iter()
            .map(|(url, _)| url.clone())
            .collect()
    }
}

fn recording() -> serde_json::Value {
    serde_json::json!({
        "id": KAZE,
        "title": "Kaze",
        "length": 201_000,
        "artist-credit": [{
            "name": "Kumo",
            "joinphrase": "",
            "artist": {"id": KUMO, "name": "Kumo", "sort-name": "Kumo"},
        }],
        "relations": [],
    })
}

impl Transport for Fake {
    fn get(&self, url: &str) -> Result<String, LookupError> {
        self.calls
            .borrow_mut()
            .push((url.to_owned(), Instant::now()));
        if self.down {
            return Err(LookupError::Http(ureq::Error::StatusCode(503)));
        }
        let body = if url.contains(KAZE) {
            recording()
        } else if url.contains("Kaze") {
            serde_json::json!({"recordings": [recording()]})
        } else {
            serde_json::json!({"recordings": []})
        };
        Ok(body.to_string())
    }
}

/// A Library over a disposable Archive with one broadcast whose pinned comment lists two songs
/// no local layer knows, a talk and a song the person unlinked. The folder comes first, so a
/// destructuring `let` drops it last, after the Library closes its files.
fn library() -> (tempfile::TempDir, Library, SongDb, ItemId) {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut workspace = Workspace::open(dir.path().join("index.db")).unwrap();
    let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
    let _: archive::Saved = archive.create_channel(&channel, &mut workspace).unwrap();
    let item = Item::new("【歌枠】Night", Some(SourceId::youtube("video")));
    let _: archive::Saved = archive
        .create_item(channel.id(), &item, None, &[], &mut workspace)
        .unwrap();
    let snapshot = Snapshot {
        kind: SourceKind::Comment,
        id: "c1".into(),
        text: "0:10 Kaze / Kumo\n3:00 MC\n6:00 Nothing / Nobody\n9:00 Unlinked / Band".into(),
        stamps: Vec::new(),
        author_handle: Some("@listener".into()),
        author_channel_id: None,
        observed: Timestamp::from_second(0).unwrap(),
    };
    let hash = snapshot.hash();
    let seen = Observation::Seen {
        snapshot,
        pinned: true,
        uploader: false,
    };
    let _: archive::Saved = archive
        .save_setlist_sources(item.id(), [seen], &mut workspace)
        .unwrap();
    let mut setlist = Setlist::new(item.id());
    setlist.corrections.push(Correction {
        snapshot: hash,
        line: 4,
        start: None,
        non_song: None,
        removed: false,
        links: Some(Vec::new()),
    });
    let _: archive::Saved = archive
        .save_setlist(setlist, Timestamp::from_second(1).unwrap(), &mut workspace)
        .unwrap();
    drop(workspace);
    let library = Library::new(archive, &dir.path().join("workspaces")).unwrap();
    let db = SongDb::new(dir.path().join("music"));
    (dir, library, db, item.id())
}

fn kaze_kinds(library: &Library, item: ItemId) -> Vec<SongKind> {
    let lines = lock(&library.workspace).song_lines().unwrap();
    (lines[&item].iter())
        .filter(|line| line.raw.contains("Kaze"))
        .flat_map(|line| line.links.iter().map(|link| link.kind))
        .collect()
}

fn setlist_revision(library: &Library, item: ItemId) -> u64 {
    let archive = lock(&library.archive);
    let setlists = &archive.catalog().music.setlists;
    setlists.get(&item).map_or(0, |setlist| setlist.revision())
}

#[test]
fn a_pass_links_missed_lines_through_the_cache_and_reuses_it() {
    let (_dir, library, db, item) = library();
    let revision = setlist_revision(&library, item);
    let fake = Fake::default();
    assert!(matches!(
        pass(&library, &db, &fake, &|| true),
        Ok(Pass::Looked)
    ));
    // A search and a lookup for `Kaze`, then a search for `Nothing`. The talk and the line the
    // person unlinked never go out.
    let urls = fake.urls();
    assert_eq!(urls.len(), 3);
    assert!(urls[0].contains("Kaze") && urls[1].contains(KAZE) && urls[2].contains("Nothing"));
    assert!(
        !urls
            .iter()
            .any(|url| url.contains("Unlinked") || url.contains("MC"))
    );
    // The lines link from the cache at once, without a new Archive record.
    assert_eq!(kaze_kinds(&library, item), [SongKind::ArtistTitle]);
    assert_eq!(setlist_revision(&library, item), revision);

    // Hits and misses stay cached, so the next pass sends nothing.
    assert!(matches!(
        pass(&library, &db, &fake, &|| true),
        Ok(Pass::Idle)
    ));
    assert_eq!(fake.calls.borrow().len(), 3);
}

#[test]
fn nothing_goes_out_while_the_pass_is_not_allowed() {
    let (_dir, library, db, item) = library();
    let fake = Fake::default();
    assert!(matches!(
        pass(&library, &db, &fake, &|| false),
        Ok(Pass::Idle)
    ));
    assert!(fake.calls.borrow().is_empty());
    assert!(kaze_kinds(&library, item).is_empty());
    // It did not count as answered.
    assert!(matches!(
        pass(&library, &db, &fake, &|| true),
        Ok(Pass::Looked)
    ));
}

#[test]
fn an_idle_pass_ends_when_a_line_or_a_cached_answer_changes() {
    let (_dir, library, db, item) = library();
    let fake = Fake::default();
    let run = || pass(&library, &db, &fake, &|| true).unwrap();
    assert!(matches!(run(), Pass::Looked));
    assert!(lock(&library.answered).is_none());
    assert!(matches!(run(), Pass::Idle));
    assert!(lock(&library.answered).is_some());
    assert!(matches!(run(), Pass::Idle));
    assert_eq!(fake.calls.borrow().len(), 3);

    // The line the person unlinked goes back to the catalog.
    let mut archive = lock(&library.archive);
    let mut setlist = archive.catalog().music.setlists[&item].clone();
    setlist.corrections[0].line = 2;
    let _: archive::Saved = archive
        .save_setlist(setlist, Timestamp::now(), &mut lock(&library.workspace))
        .unwrap();
    drop(archive);
    assert!(matches!(run(), Pass::Looked));
    assert_eq!(fake.calls.borrow().len(), 4);
    assert!(matches!(run(), Pass::Idle));

    let cache = rusqlite::Connection::open(db.cache_path()).unwrap();
    cache
        .execute("DELETE FROM query WHERE found = '[]'", [])
        .unwrap();
    assert!(matches!(run(), Pass::Looked));
    assert_eq!(fake.calls.borrow().len(), 6);
}

#[test]
fn cached_answers_are_read_again_only_after_the_file_changed() {
    let (_dir, library, db, item) = library();
    // The background thread and the watch page hold one each.
    let other = SongDb::new(db.cache_path().parent().unwrap().into());
    let layer = |db: &SongDb| db.answers().map(|(layer, _)| layer);
    assert!(layer(&db).is_none());
    assert!(!db.cache_path().exists());
    let _cache = db.cache().unwrap();
    let empty = layer(&db).unwrap();
    let seen = layer(&other).unwrap();
    assert!(Arc::ptr_eq(&empty, &layer(&db).unwrap()));

    assert!(matches!(
        pass(&library, &db, &Fake::default(), &|| true),
        Ok(Pass::Looked)
    ));
    let known = layer(&db).unwrap();
    assert!(!Arc::ptr_eq(&empty, &known));
    assert!(!Arc::ptr_eq(&seen, &layer(&other).unwrap()));
    assert!(Arc::ptr_eq(&known, &layer(&db).unwrap()));
    assert_eq!(kaze_kinds(&library, item), [SongKind::ArtistTitle]);
}

#[test]
fn a_file_damaged_while_its_answers_are_kept_starts_over() {
    let (_dir, _library, db, _) = library();
    drop(db.cache().unwrap());
    let kept = db.answers().unwrap().0;
    std::fs::write(db.cache_path(), [b'x'; 8192]).unwrap();
    drop(db.cache().unwrap());
    let read = db.answers().unwrap().0;
    assert!(!Arc::ptr_eq(&kept, &read));
}

#[test]
fn the_first_failed_request_stops_the_pass_and_the_next_one_resumes() {
    let (_dir, library, db, item) = library();
    let down = Fake {
        down: true,
        ..Fake::default()
    };
    assert!(matches!(
        pass(&library, &db, &down, &|| true),
        Ok(Pass::Stopped(LookupError::Http(_)))
    ));
    assert_eq!(down.calls.borrow().len(), 1);
    let fake = Fake::default();
    assert!(matches!(
        pass(&library, &db, &fake, &|| true),
        Ok(Pass::Looked)
    ));
    assert!(fake.urls()[0].contains("Kaze"));
    assert_eq!(kaze_kinds(&library, item), [SongKind::ArtistTitle]);
}

#[test]
fn requests_wait_their_turn_on_the_app_wide_pacer() {
    let (_dir, library, db, _) = library();
    let fake = Fake::default();
    assert!(matches!(
        pass(&library, &db, &Paced::new(&fake), &|| true),
        Ok(Pass::Looked)
    ));
    let calls = fake.calls.borrow();
    assert_eq!(calls.len(), 3);
    for pair in calls.windows(2) {
        assert!(pair[1].1 - pair[0].1 >= Duration::from_secs(1));
    }
}
