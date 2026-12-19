use jiff::Timestamp;
use tempfile::TempDir;

use super::*;
use crate::archive::music::{Correction, Observation, Setlist, Snapshot, SourceKind, UserSong};
use crate::archive::{Archive, Channel, ChannelId, Item, Published, SourceId};
use crate::library::search_songs;
use crate::music::UserSongs;
use crate::music::stats::Play;

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    channel: ChannelId,
    /// Last, because Windows cannot delete files that the fields above hold open.
    _dir: TempDir,
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let channel = Channel::new("Creator", vec![SourceId::youtube("UC-creator")]);
        let _ = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            archive,
            workspace,
            channel: channel.id(),
            _dir: dir,
        }
    }

    /// A broadcast that started at `second`, with one comment.
    fn broadcast(&mut self, video: &str, second: i64, text: &str) -> (ItemId, String) {
        let mut item = Item::new(video, Some(SourceId::youtube(video)));
        item.published = Some(Published::Exact { at: at(second) });
        let _ = (self.archive)
            .create_item(self.channel, &item, None, &[], &mut self.workspace)
            .unwrap();
        let snapshot = Snapshot {
            kind: SourceKind::Comment,
            id: format!("c-{video}"),
            text: text.into(),
            stamps: Vec::new(),
            author_handle: None,
            author_channel_id: None,
            observed: at(second + 3600),
        };
        let hash = snapshot.hash();
        let seen = Observation::Seen {
            snapshot,
            pinned: true,
            uploader: false,
        };
        let _ = (self.archive)
            .save_setlist_sources(item.id(), [seen], &mut self.workspace)
            .unwrap();
        (item.id(), hash)
    }

    fn refresh(&mut self, stamp: &str) {
        let songs = self.workspace.music().unwrap().songs;
        let users = UserSongs::new(songs.values());
        self.workspace.refresh_song_lines(&users, stamp).unwrap();
    }

    fn titles(&self, query: &str) -> Vec<String> {
        let found = search_songs(&self.workspace, query).unwrap();
        (found.lines.into_iter())
            .map(|hit| format!("{}:{}", hit.item.title, hit.songs[0].title))
            .collect()
    }
}

fn firsts(f: &Fixture, item: ItemId) -> Vec<u32> {
    let mut lines: Vec<u32> = (f.workspace.first_performances(item).unwrap().into_iter())
        .map(|key| match key {
            RowKey::Line { line, .. } => line,
            RowKey::Authored { .. } => 0,
        })
        .collect();
    lines.sort_unstable();
    lines
}

#[test]
fn song_lines_follow_corrections_and_catalog_changes_and_mark_first_performances() {
    let mut f = Fixture::new();
    let (older, _) = f.broadcast(
        "older",
        1000,
        "0:10 Sora / Kumo\n3:00 Ame / Kumo\n6:00 Sora / Kumo",
    );
    let (newer, hash) = f.broadcast(
        "newer",
        5000,
        "0:10 Sora / Kumo\n3:00 雑談\n6:00 Kaze / Fuu\n9:00 Hidden / Kumo",
    );
    f.refresh("none");
    assert_eq!(f.titles("sora"), ["newer:Sora", "older:Sora", "older:Sora"]);
    // Comment times place only on the online video's seconds, where the hits play.
    let found = search_songs(&f.workspace, "sora").unwrap();
    let times: Vec<_> = (found.lines.iter())
        .map(|hit| (hit.start, hit.remote, hit.play))
        .collect();
    let online = |at| (None, Some(at), Some(Play::Online));
    assert_eq!(times, [online(10.0), online(10.0), online(360.0)]);
    assert!(f.titles("雑談").is_empty());
    assert!(f.titles("").is_empty());
    assert_eq!(firsts(&f, older), [1, 2]);
    assert_eq!(firsts(&f, newer), [3, 4]);

    let mut edit = Setlist::new(newer);
    edit.corrections.push(Correction {
        snapshot: hash.clone(),
        line: 4,
        start: None,
        non_song: None,
        removed: true,
        links: None,
    });
    let _ = (f.archive)
        .save_setlist(edit, at(9000), &mut f.workspace)
        .unwrap();
    // A new user song links the older broadcast's `Ame` once the catalog stamp changes.
    let song = UserSong::new("Ame".into(), "Kumo".into(), at(9001));
    let _ = f.archive.create_user_song(&song, &mut f.workspace).unwrap();
    f.refresh("none");
    assert!(f.titles("hidden").is_empty());
    assert_eq!(f.titles("ame kumo"), ["older:Ame"]);
    let lines = f.workspace.song_lines().unwrap();
    assert!(lines[&older][1].songs[0].key.starts_with("text:"));
    f.refresh("user songs");
    let lines = f.workspace.song_lines().unwrap();
    assert!(lines[&older][1].songs[0].key.starts_with("user:"));
    assert_eq!(lines[&newer].len(), 2);
}
