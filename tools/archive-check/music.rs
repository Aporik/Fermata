use super::*;
use archive::music::{Observation, Setlist, Snapshot, SourceKind, UserSong};

pub(super) const STEPS: &[Step] = &[
    Step::RevisionWritten,
    Step::RevisionPublished,
    Step::RecordWritten,
    Step::RecordPublished,
];

fn seen(text: &str) -> Observation {
    Observation::Seen {
        snapshot: Snapshot {
            kind: SourceKind::Comment,
            id: "comment".into(),
            text: text.into(),
            stamps: vec![],
            author_handle: None,
            author_channel_id: None,
            observed: Timestamp::UNIX_EPOCH,
        },
        pinned: false,
        uploader: false,
    }
}

pub(super) fn save(a: &mut Archive, w: &mut Workspace, path: &Path, op: &str) -> Result {
    let item = *a.catalog().items.keys().next().ok_or("missing item")?;
    match op {
        "sources" => indexed(a.save_setlist_sources(item, [seen("second")], w)?),
        "setlist" => {
            let mut edit = a.catalog().music.setlists[&item].clone();
            edit.singing = Some(false);
            indexed(a.save_setlist(edit, Timestamp::from_second(600)?, w)?)
        }
        "song" => {
            let song = serde_json::from_slice(&fs::read(path.with_extension("song"))?)?;
            indexed(a.create_user_song(&song, w)?)
        }
        _ => Err("unknown music operation".into()),
    }
}

pub(super) fn check() -> Result {
    let mut kills = 0;
    for op in ["sources", "setlist", "song"] {
        for &step in STEPS {
            if op != "setlist" && matches!(step, Step::RevisionWritten | Step::RevisionPublished) {
                continue;
            }
            let temp = tempfile::tempdir()?;
            let root = temp.path().join("archive");
            let path = temp.path().join("workspace.db");
            let mut a = Archive::create(&root)?;
            let mut w = Workspace::open(&path)?;
            let channel = Channel::new("Publisher", vec![]);
            indexed(a.create_channel(&channel, &mut w)?)?;
            let item = Item::new("Broadcast", None);
            indexed(a.create_item(channel.id(), &item, None, &[], &mut w)?)?;
            let id = item.id();
            indexed(a.save_setlist_sources(id, [seen("first")], &mut w)?)?;
            let mut edit = Setlist::new(id);
            edit.singing = Some(true);
            indexed(a.save_setlist(edit, Timestamp::UNIX_EPOCH, &mut w)?)?;
            let dir = root.join(&a.catalog().items[&id].folder);
            let old = fs::read(dir.join("setlist.json"))?;
            let song = UserSong::new("Song".into(), "Artist".into(), Timestamp::UNIX_EPOCH);
            fs::write(path.with_extension("song"), serde_json::to_vec(&song)?)?;
            drop((a, w));

            kill_at("music-write", &root, &path, op, step)?;
            kills += 1;
            let mut a = Archive::open(&root)?;
            let mut w = Workspace::open(&path)?;
            a.reindex(&mut w)?;
            for retry in [false, true] {
                if retry {
                    save(&mut a, &mut w, &path, op)?;
                    drop(a);
                    a = Archive::open(&root)?;
                }
                let committed = retry || step == Step::RecordPublished;
                let music = &a.catalog().music;
                assert!(a.catalog().problems.is_empty());
                assert_eq!(&w.music()?, music);
                let sources = &music.sources[&id];
                let updated = committed && op == "sources";
                assert_eq!(sources.snapshots().len(), if updated { 2 } else { 1 });
                assert_eq!(
                    sources.snapshots()[&sources.sources()[0].latest].text,
                    if updated { "second" } else { "first" }
                );
                let edited = committed && op == "setlist";
                assert_eq!(music.setlists[&id].singing, Some(!edited));
                assert_eq!(music.setlists[&id].revision(), if edited { 2 } else { 1 });
                if edited {
                    assert_eq!(fs::read(dir.join("history/setlist/000001.json"))?, old);
                    assert!(!dir.join("history/setlist/000002.json").exists());
                }
                assert_eq!(
                    music.songs.get(&song.id()),
                    (committed && op == "song").then_some(&song)
                );
            }
        }
    }
    println!("music: {kills} interrupted saves retried");
    Ok(())
}
