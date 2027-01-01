use std::fs;

use rusqlite::types::Value;

use super::infos::Info;
use super::*;
use crate::archive::music::{Setlist, UserSong};
use crate::archive::post::Audience;
use crate::archive::{
    Archive, Attachment, AttachmentKind, Channel, Collection, Item, Playlist, Post,
};

const START: Timestamp = Timestamp::UNIX_EPOCH;

/// An Archive whose saves go to one Workspace, so that another one falls behind.
struct Fixture {
    archive: Archive,
    saves: Workspace,
    /// Last, because Windows cannot delete files that the fields above hold open.
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            archive: Archive::create(dir.path().join("archive")).unwrap(),
            saves: Workspace::open(dir.path().join("saves.db")).unwrap(),
            dir,
        }
    }

    fn reindexed(&mut self, name: &str) -> Workspace {
        let mut workspace = Workspace::open(self.dir.path().join(name)).unwrap();
        self.archive.reindex(&mut workspace).unwrap();
        workspace
    }

    fn channel(&mut self, name: &str) -> ChannelId {
        let channel = Channel::new(name, vec![SourceId::youtube(name)]);
        let _ = (self.archive.create_channel(&channel, &mut self.saves)).unwrap();
        channel.id()
    }

    /// An item with user work, a setlist and captions.
    fn item(&mut self, owner: ChannelId, title: &str) -> ItemId {
        let (archive, saves) = (&mut self.archive, &mut self.saves);
        let item = Item::new(title, None);
        let id = item.id();
        let captions = Attachment {
            file: "subtitles.srt".into(),
            kind: AttachmentKind::Subtitles(None),
            chat: None,
        };
        let captions = archive.stage_attachment(captions).unwrap();
        let cue = format!("1\n00:00:01,000 --> 00:00:02,000\n{title}\n");
        fs::write(captions.path(), cue).unwrap();
        let _ = (archive.create_item(owner, &item, None, &[captions], saves)).unwrap();
        let _ =
            (archive.edit_user_work(id, START, saves, |work| work.notes = title.into())).unwrap();
        let mut setlist = Setlist::new(id);
        setlist.singing = Some(true);
        let _ = archive.save_setlist(setlist, START, saves).unwrap();
        id
    }

    fn save_post(&mut self, owner: ChannelId, post: &Post) {
        let _ = (self.archive.save_post(owner, post, &[], &mut self.saves)).unwrap();
    }

    fn post(&mut self, owner: ChannelId, source: &str) -> Post {
        let post = Post::new(SourceId::youtube(source), Audience::Public, START);
        self.save_post(owner, &post);
        post
    }

    fn playlist(&mut self, name: &str) -> Playlist {
        let playlist = Playlist::new(SourceId::youtube(name), name);
        let _ = (self.archive.save_playlist(&playlist, &mut self.saves)).unwrap();
        playlist
    }

    fn collection(&mut self, name: &str) -> CollectionId {
        let collection = Collection::new(name, vec![], START);
        let _ = (self.archive.create_collection(&collection, &mut self.saves)).unwrap();
        collection.id()
    }

    fn song(&mut self, title: &str) -> UserSong {
        let song = UserSong::new(title.into(), "Artist".into(), START);
        let _ = (self.archive.create_user_song(&song, &mut self.saves)).unwrap();
        song
    }
}

/// Every row of `table`, whatever order they were written in.
fn rows(workspace: &Workspace, table: &str) -> Vec<String> {
    let select = format!("SELECT * FROM {table}");
    let mut statement = workspace.db.prepare(&select).unwrap();
    let columns = statement.column_count();
    let mut rows = statement
        .query_map([], |row| {
            let values = (0..columns).map(|column| row.get::<_, Value>(column));
            Ok(format!(
                "{:?}",
                values.collect::<rusqlite::Result<Vec<_>>>()?
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    rows.sort();
    rows
}

#[test]
fn a_rebuild_leaves_what_a_new_workspace_holds() {
    let mut f = Fixture::new();
    let [kept, gone, damaged] = ["Kept", "Gone", "Damaged"].map(|name| f.channel(name));
    let [same, changed, deleted, unreadable, bare] =
        ["Same", "Changed", "Deleted", "Unreadable", "Bare"].map(|title| f.item(kept, title));
    let [moved, lost] = ["Moved", "Lost"].map(|title| f.item(gone, title));
    let unowned = f.item(damaged, "Unowned");
    let mut post = f.post(kept, "changed");
    let deleted_post = f.post(kept, "deleted").id();
    f.post(gone, "lost");
    let mut playlist = f.playlist("Changed");
    let deleted_playlist = f.playlist("Deleted").id();
    let [mix, deleted_mix] = ["Mix", "Deleted"].map(|name| f.collection(name));
    f.song("Kept");
    let deleted_song = f.song("Deleted").id();

    let mut workspace = f.reindexed("workspace.db");
    let sources = ["Kept", "Gone", "Damaged"].map(SourceId::youtube);
    let named = SourceName {
        name: "Name".into(),
        handle: None,
    };
    let listed = [ChannelPlaylist {
        id: "PLfake".into(),
        name: "Playlist".into(),
        thumbnail: None,
        videos: None,
    }];
    for source in &sources {
        workspace.name_source(source, &named).unwrap();
        (workspace.set_channel_playlists(source, &listed, START)).unwrap();
    }
    let seen = Seen {
        members: Some(true),
        ..Seen::default()
    };
    for id in [
        same, changed, deleted, unreadable, bare, moved, lost, unowned,
    ] {
        workspace.note_marks(id, seen).unwrap();
        (workspace.save_info(id, "info.json", Info::default())).unwrap();
    }
    // Rows that no build could read.
    workspace
        .db
        .execute_batch(&format!(
            "UPDATE items SET record = 'damaged' WHERE id = '{same}';
             UPDATE channels SET record = 'damaged' WHERE id = '{kept}';
             INSERT INTO channels VALUES ('damaged', '', '');
             INSERT INTO items VALUES ('damaged', 'damaged', '', '', '');
             INSERT INTO user_work VALUES ('damaged', '');
             INSERT INTO collections VALUES ('damaged', '');
             INSERT INTO posts VALUES ('damaged', '', '', '', '', '');
             INSERT INTO playlists VALUES ('damaged', '', '');
             INSERT INTO music VALUES ('song', '{same}', '');"
        ))
        .unwrap();

    let added = f.channel("Added");
    let new = f.item(added, "New");
    f.post(added, "new");
    f.playlist("New");
    f.collection("New");
    f.song("New");
    post.published = Some(crate::archive::Published::Exact { at: START });
    f.save_post(kept, &post);
    playlist.name = "Renamed".into();
    let (archive, saves) = (&mut f.archive, &mut f.saves);
    let _ = archive.save_playlist(&playlist, saves).unwrap();
    let _ = (archive.update_channel(kept, saves, |channel| channel.name = "Other".into())).unwrap();
    // Too long for the page that held the row.
    let _ = (archive.update_item(changed, None, &[], saves, |item| {
        item.description = Some("long ".repeat(5_000));
    }))
    .unwrap();
    let _ = (archive.edit_user_work(changed, START, saves, |work| work.notes.clear())).unwrap();
    let _ = (archive.edit_collection(mix, saves, |mix| mix.name = "Other".into())).unwrap();

    let catalog = f.archive.catalog();
    let root = f.archive.root();
    let channel = |id| root.join(&catalog.channels[&id].folder);
    let item = |id| root.join(&catalog.items[&id].folder);
    fs::rename(item(moved), item(new).with_file_name("moved")).unwrap();
    fs::remove_dir_all(channel(gone)).unwrap();
    fs::remove_dir_all(item(deleted)).unwrap();
    fs::remove_dir_all(root.join(&catalog.posts[&deleted_post].folder)).unwrap();
    fs::remove_dir_all(root.join(&catalog.playlists[&deleted_playlist].folder)).unwrap();
    fs::remove_file(root.join(format!("collections/{deleted_mix}.json"))).unwrap();
    fs::remove_file(root.join(format!("songs/{deleted_song}.json"))).unwrap();
    for record in ["user.json", "setlist.json", "subtitles.srt"] {
        fs::remove_file(item(bare).join(record)).unwrap();
    }
    fs::write(item(unreadable).join("item.json"), "{").unwrap();
    fs::write(channel(damaged).join("channel.json"), "{").unwrap();

    f.archive.rescan().unwrap();
    let survivors = BTreeSet::from([same, changed, bare, moved]);
    let items = f.archive.catalog().items.keys().copied();
    assert_eq!(
        items.collect::<BTreeSet<_>>(),
        &survivors | &BTreeSet::from([new])
    );
    f.archive.reindex(&mut workspace).unwrap();
    let expected = f.reindexed("new.db");
    for (table, count) in [
        ("channels", 2),
        ("items", 5),
        ("user_work", 4),
        ("collections", 2),
        ("posts", 2),
        ("playlists", 2),
        ("music", 6),
        ("captions", 4),
    ] {
        let rebuilt = rows(&workspace, table);
        assert_eq!(rebuilt.len(), count, "{table}");
        assert_eq!(rebuilt, rows(&expected, table), "{table}");
    }
    for table in ["marks", "infos"] {
        let items =
            (workspace.read_rows(&format!("SELECT item AS key FROM {table}"), None, |row| {
                Ok(row.get::<_, String>(0)?.parse::<ItemId>()?)
            }))
            .unwrap();
        assert_eq!(survivors, items, "{table}");
    }
    let names = sources
        .each_ref()
        .map(|source| workspace.source_name(source).unwrap());
    assert_eq!(names, [Some(named), None, None]);
    let lists = sources.map(|source| workspace.channel_playlists(&source).unwrap());
    assert_eq!(lists, [Some((listed.to_vec(), START)), None, None]);
}

#[test]
fn a_rebuild_of_an_unchanged_archive_writes_nothing() {
    let mut f = Fixture::new();
    let channel = f.channel("Channel");
    f.item(channel, "Video");
    f.post(channel, "post");
    f.playlist("Playlist");
    f.collection("Collection");
    f.song("Song");
    let mut workspace = f.reindexed("workspace.db");
    let other = Connection::open(f.dir.path().join("workspace.db")).unwrap();
    // Moves when another connection changes the file.
    let version = || -> i64 {
        other
            .pragma_query_value(None, "data_version", |row| row.get(0))
            .unwrap()
    };
    let before = version();
    f.archive.rescan().unwrap();
    f.archive.reindex(&mut workspace).unwrap();
    assert_eq!(version(), before);
    let _ = (f.archive)
        .update_channel(channel, &mut f.saves, |channel| {
            channel.name = "Other".into()
        })
        .unwrap();
    f.archive.reindex(&mut workspace).unwrap();
    assert_ne!(version(), before);
}
