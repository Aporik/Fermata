use jiff::{SignedDuration, Timestamp};
use tempfile::TempDir;

use super::*;
use crate::archive::music::{
    Correction, Observation, Setlist, Snapshot, SongKind, SourceKind, UserSong,
};
use crate::archive::{Archive, Channel, Item, SourceId};
use crate::index::AudioResult;
use crate::music::detection::{Analysis, Range};
use crate::music::fixture::{Db, Link};
use crate::music::{Entity, Installed, Layers, UserSongs, text_key};

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

struct Fixture {
    archive: Archive,
    workspace: Workspace,
    installed: Installed,
    /// Last, because Windows cannot delete files that the fields above hold open.
    _songs: TempDir,
    _dir: TempDir,
}

fn now() -> Timestamp {
    Timestamp::from_second(NOW).unwrap()
}

fn days_ago(days: i64) -> Timestamp {
    now() - SignedDuration::from_secs(days * DAY)
}

impl Fixture {
    fn new() -> Self {
        let mut db = Db::new();
        let kumo = db.artist("Kumo", &[]);
        let sora = db.work("Sora", &[]);
        db.simple("Sora", (kumo, "Kumo"), &[Link::of(sora)]);
        Self::with(db)
    }

    fn with(db: Db) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive::create(dir.path().join("archive")).unwrap();
        let workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let (songs, installed) = db.install();
        Self {
            archive,
            workspace,
            installed,
            _songs: songs,
            _dir: dir,
        }
    }

    fn channel(&mut self, name: &str) -> ChannelId {
        let channel = Channel::new(name, vec![SourceId::youtube(format!("UC-{name}"))]);
        let _ = (self.archive)
            .create_channel(&channel, &mut self.workspace)
            .unwrap();
        channel.id()
    }

    /// A broadcast `days` ago with one pinned comment, and the comment's hash.
    fn broadcast(
        &mut self,
        channel: ChannelId,
        video: &str,
        days: i64,
        text: &str,
    ) -> (ItemId, String) {
        self.dated(channel, video, Some(days), text)
    }

    /// A broadcast `days` ago, if dated.
    fn dated(
        &mut self,
        channel: ChannelId,
        video: &str,
        days: Option<i64>,
        text: &str,
    ) -> (ItemId, String) {
        let mut item = Item::new(video, Some(SourceId::youtube(video)));
        item.published = days.map(|days| Published::Exact { at: days_ago(days) });
        item.duration = Some(3600);
        let _ = (self.archive)
            .create_item(channel, &item, None, &[], &mut self.workspace)
            .unwrap();
        let snapshot = Snapshot {
            kind: SourceKind::Comment,
            id: format!("c-{video}"),
            text: text.into(),
            stamps: Vec::new(),
            author_handle: None,
            author_channel_id: None,
            observed: now(),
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

    fn user_song(&mut self, title: &str) -> SongLink {
        let song = UserSong::new(title.into(), "Kumo".into(), now());
        let _ = (self.archive)
            .create_user_song(&song, &mut self.workspace)
            .unwrap();
        SongLink {
            kind: SongKind::User,
            id: song.id().to_string(),
            title: song.title,
            artist: song.artist,
            recording: None,
        }
    }

    fn refresh(&mut self) {
        let songs = self.workspace.music().unwrap().songs;
        let users = UserSongs::new(songs.values());
        let layers = Layers(vec![&self.installed, &users]);
        let stamp = format!("test {}", users.stamp());
        self.workspace.refresh_song_lines(&layers, &stamp).unwrap();
    }

    fn page(&self, key: &str) -> Option<SongPage> {
        song_page(&self.workspace, &self.installed, key, now(), Offset::UTC).unwrap()
    }

    fn key(&self, title: &str) -> String {
        let lines = self.workspace.song_lines().unwrap();
        (lines.values().flatten())
            .flat_map(|line| &line.songs)
            .find(|song| song.title == title)
            .unwrap()
            .key
            .clone()
    }
}

fn starts(page: &SongPage) -> Vec<(String, Vec<Option<f64>>)> {
    (page.streams.iter())
        .map(|stream| {
            let starts = stream.performances.iter().map(|p| p.start).collect();
            (stream.item.title.clone(), starts)
        })
        .collect()
}

#[test]
fn a_song_page_counts_visible_lines_by_stream_newest_first() {
    let mut f = Fixture::new();
    let creator = f.channel("Creator");
    let guest = f.channel("Guest");
    f.broadcast(
        creator,
        "old",
        45,
        "0:10 Sora / Kumo\n3:00 Ame / Kumo\n6:00 Sora / Kumo",
    );
    let (new, hash) = f.broadcast(
        creator,
        "new",
        2,
        "0:10 Sora / Kumo\n3:00 雑談\n6:00 Kaze / Fuu\n9:00 Sora / Kumo",
    );
    f.broadcast(
        guest,
        "guest",
        20,
        "1:00 Sora / Kumo\n4:00 Niji / Kumo\n7:00 Ame / Kumo",
    );
    // An undated broadcast goes last and never counts as the first one.
    f.dated(
        creator,
        "undated",
        None,
        "0:30 Sora / Kumo\n3:00 Ame / Kumo\n5:00 Kaze / Fuu",
    );

    let mut edit = Setlist::new(new);
    edit.corrections.push(Correction {
        snapshot: hash,
        line: 4,
        start: None,
        non_song: None,
        removed: true,
        links: None,
    });
    let _ = f
        .archive
        .save_setlist(edit, now(), &mut f.workspace)
        .unwrap();
    f.refresh();

    let sora = f.key("Sora");
    assert!(sora.starts_with("work:"));
    let page = f.page(&sora).unwrap();
    assert_eq!(
        (page.title.as_str(), page.artist.as_deref()),
        ("Sora", Some("Kumo"))
    );
    assert_eq!(page.length, Some(200.0));
    assert_eq!(page.count, 5);
    assert_eq!(
        starts(&page),
        [
            ("new".to_owned(), vec![None]),
            ("guest".to_owned(), vec![None]),
            ("old".to_owned(), vec![None, None]),
            ("undated".to_owned(), vec![None]),
        ]
    );
    // Comment times play the online video at its own seconds, which only an embed places.
    let play = &page.streams[0].performances[0].play;
    assert_eq!(*play, Some(Play::Online));
    let remotes: Vec<Vec<_>> = (page.streams.iter())
        .map(|stream| stream.performances.iter().map(|p| p.remote).collect())
        .collect();
    assert_eq!(
        remotes,
        [
            vec![Some(10.0)],
            vec![Some(60.0)],
            vec![Some(10.0), Some(360.0)],
            vec![Some(30.0)],
        ]
    );
    assert_eq!(page.first, f.find("old"));
    let channels: Vec<_> = (page.channels.iter())
        .map(|c| (c.channel.name.as_str(), c.count))
        .collect();
    assert_eq!(channels, [("Creator", 4), ("Guest", 1)]);
    assert_eq!((page.trend.recent, page.trend.previous), (2, 2));
    assert_eq!(page.trend.days.len(), 30);
    assert_eq!(page.trend.days[29 - 2], 1);
    assert_eq!(page.trend.days[29 - 20], 1);

    // An unlinked song has a page by its normalized title and artist, without a length.
    let ame = f.key("Ame");
    assert_eq!(ame, text_key("ａｍｅ", Some("KUMO")));
    let page = f.page(&ame).unwrap();
    assert_eq!((page.count, page.length), (3, None));
    assert!(f.page("text:missing\u{1f}").is_none());
}

#[test]
fn a_medley_counts_once_per_song_and_shares_its_line() {
    let mut f = Fixture::new();
    let creator = f.channel("Creator");
    let (item, hash) = f.broadcast(
        creator,
        "medley",
        3,
        "0:10 Hoshi / Kumo\n3:00 Tsuki / Kumo\n6:00 Hoshi / Kumo",
    );
    let hoshi = f.user_song("Hoshi");
    let tsuki = f.user_song("Tsuki");
    let mut edit = Setlist::new(item);
    edit.corrections.push(Correction {
        snapshot: hash.clone(),
        line: 1,
        start: None,
        non_song: None,
        removed: false,
        links: Some(vec![hoshi.clone(), tsuki.clone()]),
    });
    // A song linked twice on one line counts once.
    edit.corrections.push(Correction {
        snapshot: hash,
        line: 3,
        start: None,
        non_song: None,
        removed: false,
        links: Some(vec![hoshi.clone(), hoshi.clone()]),
    });
    let _ = f
        .archive
        .save_setlist(edit, now(), &mut f.workspace)
        .unwrap();
    f.refresh();
    let hoshi = f.page(&link_key(&hoshi)).unwrap();
    assert_eq!(hoshi.count, 2);
    let tsuki = f.page(&link_key(&tsuki)).unwrap();
    assert_eq!(tsuki.count, 2);
    let medley = &tsuki.streams[0].performances[0];
    let titles: Vec<_> = medley.songs.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Hoshi", "Tsuki"]);
    assert_eq!(medley.key, hoshi.streams[0].performances[0].key);
}

#[test]
fn statistics_rank_songs_and_take_singing_from_analysis_alone() {
    let mut f = Fixture::new();
    let creator = f.channel("Creator");
    let guest = f.channel("Guest");
    f.channel("Quiet");
    f.broadcast(
        creator,
        "a",
        50,
        "0:10 Sora / Kumo\n3:00 Ame / Kumo\n6:00 Kaze / Fuu",
    );
    f.broadcast(
        creator,
        "b",
        5,
        "0:10 Kaze / Fuu\n3:00 Kaze / Fuu\n6:00 Sora / Kumo",
    );
    f.broadcast(
        guest,
        "c",
        1,
        "0:10 Sora / Kumo\n3:00 Niji / Fuu\n6:00 Ame / Kumo",
    );
    f.refresh();
    let analyzed = |spans: &[(f64, f64)], duration: f64| AudioResult {
        model_version: 2,
        audio: Analysis {
            duration,
            spans: (spans.iter())
                .map(|&(start, end)| Range { start, end })
                .collect(),
        },
    };
    let remote = |video: &str| AudioInput::Remote {
        video: video.into(),
        duration: Some(3600),
    };
    (f.workspace)
        .save_audio(
            &remote("a"),
            &analyzed(&[(0.0, 600.0), (1000.0, 1300.0)], 3600.0),
        )
        .unwrap();
    // Another cut of the video describes other seconds.
    (f.workspace)
        .save_audio(&remote("b"), &analyzed(&[(0.0, 3000.0)], 3000.0))
        .unwrap();

    let insights = insights(&f.workspace, now(), Offset::UTC).unwrap();
    let ranks: Vec<_> = (insights.songs.iter())
        .map(|s| (s.title.as_str(), s.count, s.channels))
        .collect();
    assert_eq!(
        ranks,
        [
            ("Sora", 3, 2),
            ("Kaze", 3, 1),
            ("Ame", 2, 2),
            ("Niji", 1, 1)
        ]
    );
    let only = insights.songs[1].only.as_ref().map(|c| c.name.as_str());
    assert_eq!(only, Some("Creator"));
    assert!(insights.songs[0].only.is_none());
    let trending: Vec<_> = (insights.trending.iter())
        .map(|s| (s.title.as_str(), s.recent, s.previous))
        .collect();
    assert_eq!(
        trending,
        [
            ("Sora", 2, 1),
            ("Kaze", 2, 1),
            ("Niji", 1, 0),
            ("Ame", 1, 1)
        ]
    );
    let artists: Vec<_> = (insights.artists.iter())
        .map(|a| (a.name.as_str(), a.count, a.songs))
        .collect();
    assert_eq!(artists, [("Kumo", 5, 2), ("Fuu", 4, 2)]);
    let channels: Vec<_> = (insights.channels.iter())
        .map(|c| {
            (
                c.channel.name.as_str(),
                c.items,
                c.sung,
                c.performances,
                c.songs,
                c.singing,
                c.analyzed,
            )
        })
        .collect();
    assert_eq!(
        channels,
        [
            ("Creator", 2, 2, 6, 3, 900.0, 3600.0),
            ("Guest", 1, 1, 3, 3, 0.0, 0.0)
        ]
    );

    let stats = channel_stats(&f.workspace, guest, now(), Offset::UTC)
        .unwrap()
        .unwrap();
    let ranks: Vec<_> = stats
        .songs
        .iter()
        .map(|s| (s.title.as_str(), s.count))
        .collect();
    assert_eq!(ranks, [("Ame", 1), ("Niji", 1), ("Sora", 1)]);
    assert!(stats.songs.iter().all(|s| s.channels == 1));
    assert_eq!(stats.singing.performances, 3);
    assert!(
        channel_stats(
            &f.workspace,
            Channel::new("Elsewhere", Vec::new()).id(),
            now(),
            Offset::UTC
        )
        .unwrap()
        .is_none()
    );
}

impl Fixture {
    fn find(&self, title: &str) -> ItemId {
        let items = self.workspace.items().unwrap();
        (items.values())
            .find(|entry| entry.record.title == title)
            .unwrap()
            .record
            .id()
    }
}

/// Times page reads on a large generated Archive. Run with
/// `cargo test -p fermata-core --release --lib stats::tests::timing -- --ignored --nocapture`.
#[test]
#[ignore = "generates thousands of items"]
fn timing() {
    use std::time::Instant;
    const CHANNELS: usize = 12;
    const ITEMS: usize = 4000;
    const SONGS: usize = 1500;
    const LINES: usize = 18;
    let mut f = Fixture::new();
    let channels: Vec<ChannelId> = (0..CHANNELS).map(|n| f.channel(&format!("c{n}"))).collect();
    let started = Instant::now();
    for n in 0..ITEMS {
        let text: String = (0..LINES)
            .map(|line| {
                let song = (n * 7 + line * 131 + n / 50) % SONGS;
                format!(
                    "{}:{:02}:00 Song {song} / Artist {}\n",
                    line / 3,
                    (line % 3) * 20,
                    song % 300
                )
            })
            .collect();
        let video = format!("v{n}");
        f.broadcast(channels[n % CHANNELS], &video, (n % 900) as i64, &text);
        let input = AudioInput::Remote {
            video,
            duration: Some(3600),
        };
        let result = AudioResult {
            model_version: 2,
            audio: Analysis {
                duration: 3600.0,
                spans: (0..LINES)
                    .map(|line| Range {
                        start: line as f64 * 200.0,
                        end: line as f64 * 200.0 + 150.0,
                    })
                    .collect(),
            },
        };
        f.workspace.save_audio(&input, &result).unwrap();
    }
    eprintln!("generate {ITEMS} items: {:?}", started.elapsed());
    let time = |name: &str, run: &mut dyn FnMut()| {
        let started = Instant::now();
        run();
        eprintln!("{name}: {:?}", started.elapsed());
    };
    time("first refresh", &mut || f.refresh());
    time("unchanged refresh", &mut || f.refresh());
    let key = f.key("Song 7");
    time("song page", &mut || {
        let page = f.page(&key).unwrap();
        assert!(page.count > 10);
    });
    time("insights", &mut || {
        let found = insights(&f.workspace, now(), Offset::UTC).unwrap();
        assert_eq!(found.songs.len(), SONGS);
    });
    time("channel stats", &mut || {
        let found = channel_stats(&f.workspace, channels[0], now(), Offset::UTC).unwrap();
        assert!(found.unwrap().singing.analyzed > 0.0);
    });
}

/// Every file under `root` with its bytes.
fn files(root: &std::path::Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.insert(path.clone(), std::fs::read(path).unwrap());
            }
        }
    }
    found
}

#[test]
fn merged_and_redirected_links_count_as_their_targets_without_rewriting_the_archive() {
    let mut db = Db::new();
    let kumo = db.artist("Kumo", &[]);
    let sora = db.work("Sora", &[]);
    let sora_recording = db.simple("Sora", (kumo, "Kumo"), &[Link::of(sora)]);
    db.simple("Ame", (kumo, "Kumo"), &[]);
    let niji = db.recording(
        "Niji",
        "Kumo",
        &[crate::music::fixture::Credit {
            artist: kumo,
            credited_as: None,
        }],
        Some(180_000),
        &[],
    );
    let [
        old_kumo,
        old_sora,
        older_sora,
        old_recording,
        old_niji,
        moved,
        gone,
        absent,
    ] = std::array::from_fn(|_| uuid::Uuid::new_v4());
    db.redirect(Entity::Artist, old_kumo, kumo);
    db.redirect(Entity::Work, old_sora, sora);
    // The build flattens chains, but a stale one still ends at the current Work.
    db.redirect(Entity::Work, older_sora, old_sora);
    db.redirect(Entity::Recording, old_recording, sora_recording);
    db.redirect(Entity::Recording, old_niji, niji);
    // A target the catalog does not hold keeps the stored names.
    db.redirect(Entity::Work, moved, absent);
    let mut f = Fixture::with(db);
    let creator = f.channel("Creator");
    let (old, hash) = f.broadcast(
        creator,
        "old",
        45,
        "0:10 Sora / Kumo\n3:00 Ame / Kumo\n6:00 Sora / Kumo\n9:00 Niji / Kumo\n\
         12:00 Moved / Lost\n15:00 Gone / Lost",
    );
    let (new, _) = f.broadcast(creator, "new", 2, "0:10 Sora / Kumo\n3:00 Ame / Kumo");
    let linked = |kind, id: String, title: &str, artist: &str, recording| SongLink {
        kind,
        id,
        title: title.into(),
        artist: artist.into(),
        recording,
    };
    let links = [
        linked(
            SongKind::Work,
            old_sora.to_string(),
            "Sora (old)",
            "Kumo (old)",
            Some(old_recording),
        ),
        linked(
            SongKind::ArtistTitle,
            format!("{old_kumo}:ame"),
            "Ame",
            "Kumo",
            None,
        ),
        linked(SongKind::Work, older_sora.to_string(), "Sora", "Kumo", None),
        linked(
            SongKind::ArtistTitle,
            format!("{old_kumo}:niji"),
            "Niji",
            "Kumo",
            Some(old_niji),
        ),
        linked(SongKind::Work, moved.to_string(), "Moved", "Lost", None),
        linked(SongKind::Work, gone.to_string(), "Gone", "Lost", None),
    ];
    let mut edit = Setlist::new(old);
    for (line, link) in links.into_iter().enumerate() {
        edit.corrections.push(Correction {
            snapshot: hash.clone(),
            line: line + 1,
            start: None,
            non_song: None,
            removed: false,
            links: Some(vec![link]),
        });
    }
    let _ = (f.archive)
        .save_setlist(edit, now(), &mut f.workspace)
        .unwrap();
    let before = files(f.archive.root());
    f.refresh();

    let lines = f.workspace.song_lines().unwrap();
    let shown = |item: ItemId| -> Vec<(String, String, Option<String>)> {
        (lines[&item].iter())
            .map(|line| {
                let song = &line.songs[0];
                (song.key.clone(), song.title.clone(), song.artist.clone())
            })
            .collect()
    };
    let song = |key: String, title: &str, artist: &str| (key, title.into(), Some(artist.into()));
    let ame = format!("artist_title:{kumo}:ame");
    assert_eq!(
        shown(old),
        [
            song(format!("work:{sora}"), "Sora", "Kumo"),
            song(ame.clone(), "Ame", "Kumo"),
            song(format!("work:{sora}"), "Sora", "Kumo"),
            song(format!("artist_title:{kumo}:niji"), "Niji", "Kumo"),
            song(format!("work:{absent}"), "Moved", "Lost"),
            song(format!("work:{gone}"), "Gone", "Lost"),
        ]
    );
    assert_eq!(
        shown(new),
        [
            song(format!("work:{sora}"), "Sora", "Kumo"),
            song(ame.clone(), "Ame", "Kumo"),
        ]
    );
    // The later broadcast sings nothing new.
    assert!(f.workspace.first_performances(new).unwrap().is_empty());
    let page = f.page(&format!("work:{sora}")).unwrap();
    assert_eq!((page.count, page.length), (3, Some(200.0)));
    assert_eq!(f.page(&ame).unwrap().count, 2);
    // A redirected recording still gives the original length.
    let niji_page = f.page(&format!("artist_title:{kumo}:niji")).unwrap();
    assert_eq!(niji_page.length, Some(180.0));
    assert!(f.page(&format!("work:{old_sora}")).is_none());
    let ranks = insights(&f.workspace, now(), Offset::UTC).unwrap();
    let counts: Vec<(&str, u32)> = (ranks.songs.iter())
        .map(|rank| (rank.title.as_str(), rank.count))
        .collect();
    assert_eq!(
        counts,
        [
            ("Sora", 3),
            ("Ame", 2),
            ("Gone", 1),
            ("Moved", 1),
            ("Niji", 1)
        ]
    );
    // Reading resolves links on the fly and leaves every Archive file as it was.
    assert_eq!(files(f.archive.root()), before);
}
