//! A whole library: many channels of uneven size with the records that a person's use leaves.

use std::collections::BTreeMap;
use std::fs;
use std::time::Instant;

use fermata_core::archive::music::{Observation, Setlist, Snapshot, SourceKind, UserSong};
use fermata_core::archive::playlist::{Availability, Entry};
use fermata_core::archive::post::{Audience, Run};
use fermata_core::archive::{
    Archive, Channel, ChannelId, Collection, GeneratedTranscript, Item, ItemId, Playlist, Post,
    Published, Segment, SourceId, SpeechModel, Tab, TranscriptSpan,
};
use fermata_core::channels::Airing;
use fermata_core::discovery::Class;
use fermata_core::index::Workspace;
use fermata_core::queue;
use jiff::{SignedDuration, Timestamp};

use crate::text::{self, spread};
use crate::{Result, now, save_with_media, state, workspace};

/// One seeded channel and its items, newest first.
pub struct Seeded {
    pub id: ChannelId,
    pub source: SourceId,
    pub subscribed: bool,
    pub items: Vec<SeededItem>,
}

pub struct SeededItem {
    pub id: ItemId,
    pub video: String,
    pub title: String,
    pub tab: Tab,
    /// Its place among all items, from which every choice about it follows.
    pub serial: u64,
    /// `None` while it airs or is ahead.
    pub at: Option<Timestamp>,
    pub airing: Option<Airing>,
    pub saved: bool,
}

impl SeededItem {
    /// Takes about one in `n` items, others for each `salt`.
    pub fn one_in(&self, n: u64, salt: u64) -> bool {
        spread(self.serial, salt).is_multiple_of(n)
    }

    pub fn is_ended(&self, tab: Tab) -> bool {
        self.tab == tab && self.at.is_some()
    }

    /// A past broadcast with a collected setlist.
    pub fn is_sung(&self) -> bool {
        self.is_ended(Tab::Live) && self.title.contains(text::COMMON_WORD) && self.one_in(2, 10)
    }
}

/// Prints how long each part of the seed took.
pub struct Phases(Instant);

impl Phases {
    pub fn done(&mut self, name: &str) {
        println!("seeded {name}: {:.1} s", self.0.elapsed().as_secs_f64());
        self.0 = Instant::now();
    }
}

pub fn seed(root: &str, workspaces: &str, items: usize, channels: usize) -> Result {
    if channels == 0 || items < channels {
        return Err("give at least one channel, and one item for each".into());
    }
    let started = Instant::now();
    let mut phases = Phases(started);
    fs::create_dir_all(root)?;
    let mut archive = Archive::create(root)?;
    // The rows of these saves go to memory. One rebuild then writes them to the file.
    let mut scratch = Workspace::open(":memory:")?;
    archive.reindex(&mut scratch)?;
    let mut seeded = Vec::new();
    let mut serial = 0;
    for (index, count) in sizes(items, channels).into_iter().enumerate() {
        seeded.push(channel(
            &mut archive,
            &mut scratch,
            index,
            count,
            &mut serial,
        )?);
    }
    phases.done("items");
    let all: Vec<&SeededItem> = seeded.iter().flat_map(|channel| &channel.items).collect();
    user_work(&mut archive, &mut scratch, &all)?;
    followed_playlists(&mut archive, &mut scratch, &all)?;
    posts(&mut archive, &mut scratch, &seeded)?;
    phases.done("user work, collections, playlists and posts");
    setlists(&mut archive, &mut scratch, &all)?;
    transcripts(&mut archive, &mut scratch, &all)?;
    phases.done("setlists and transcripts");
    let mut workspace = workspace(archive.id(), workspaces)?;
    archive.reindex(&mut workspace)?;
    phases.done("index");
    state::seed(&mut archive, workspace, &seeded, &mut phases)?;
    println!("seed: {:.1} s", started.elapsed().as_secs_f64());
    Ok(())
}

/// Splits `items` over `channels` by rank, so that the tenth channel has about a tenth of the
/// first. The first has 5,000 or more unless that is over half of all. Each has at least one.
fn sizes(items: usize, channels: usize) -> Vec<usize> {
    let harmonic = |ranks: usize| (1..=ranks).map(|rank| 1.0 / rank as f64).sum::<f64>();
    let share = |rest: usize, total: f64, rank: usize| (rest as f64 / total / rank as f64) as usize;
    let first = share(items, harmonic(channels), 1).max(5000.min(items / 2));
    let rest = items - first;
    let total = harmonic(channels) - 1.0;
    let mut spare = items - channels;
    let mut take = |share: usize| {
        let more = share.saturating_sub(1).min(spare);
        spare -= more;
        1 + more
    };
    let mut sizes = vec![take(first)];
    sizes.extend((2..=channels).map(|rank| take(share(rest, total, rank))));
    // Rounding leaves a few items.
    sizes[0] += spare;
    sizes
}

fn channel(
    archive: &mut Archive,
    workspace: &mut Workspace,
    index: usize,
    count: usize,
    serial: &mut u64,
) -> Result<Seeded> {
    let source = SourceId::youtube(format!("UC{index:022}"));
    let name = format!("벤치 채널 {index:03}");
    let channel = Channel::new(&name, vec![source.clone()]);
    let _saved = archive.create_channel(&channel, workspace)?;
    let mut items = Vec::with_capacity(count);
    for place in 0..count {
        let number = *serial;
        *serial += 1;
        // Half videos, a third broadcasts, the rest Shorts. Half of each is saved.
        let tab = [
            Tab::Videos,
            Tab::Live,
            Tab::Videos,
            Tab::Live,
            Tab::Videos,
            Tab::Shorts,
        ][place % 6];
        let saved = place / 6 % 2 == 0;
        // Both are broadcasts without media in subscribed channels.
        let airing = match place {
            7 if index.is_multiple_of(5) => Some(Airing::Live),
            9 if index.is_multiple_of(4) => Some(Airing::Upcoming),
            _ => None,
        };
        let video = format!("bench{number:06}");
        let title = text::title(tab, number, &name);
        let mut item = Item::new(&title, Some(SourceId::youtube(&video)));
        item.description = Some("영상 설명 한 줄이에요. https://example.com/link\n".repeat(30));
        // A channel uploads once a day, each at its own hour.
        let hours = 24 * i64::try_from(place)? + 1 + i64::try_from(index % 24)?;
        let at = (airing.is_none()).then(|| now() - SignedDuration::from_hours(hours));
        item.published = at.map(|at| Published::Exact { at });
        item.duration = at.map(|_| if tab == Tab::Shorts { 45 } else { 5400 });
        item.discovered = Some(at.unwrap_or(now()));
        let url = format!("https://i.ytimg.com/vi/{video}/hq720.jpg");
        item.thumbnails.push(url);
        if saved {
            let at = now() - SignedDuration::from_mins(i64::try_from(number * 7)?);
            save_with_media(archive, workspace, channel.id(), &item, b"no image", at)?;
        } else {
            let _saved = archive.create_item(channel.id(), &item, None, &[], workspace)?;
        }
        items.push(SeededItem {
            id: item.id(),
            video,
            title,
            tab,
            serial: number,
            at,
            airing,
            saved,
        });
    }
    let _saved = archive.update_channel(channel.id(), workspace, |channel| {
        for tab in [Tab::Videos, Tab::Live, Tab::Shorts] {
            let listed = items.iter().filter(|item| item.tab == tab);
            let videos = listed.map(|item| item.video.clone()).collect();
            channel.set_order(source.clone(), tab, videos);
        }
    })?;
    Ok(Seeded {
        id: channel.id(),
        source,
        subscribed: index % 10 != 9,
        items,
    })
}

/// Tags one item in ten, writes notes on one in twenty, hides one in fifty, and collects some.
fn user_work(archive: &mut Archive, workspace: &mut Workspace, all: &[&SeededItem]) -> Result {
    for item in all {
        let (tagged, noted, hidden) = (
            item.one_in(10, 20),
            item.one_in(20, 21),
            item.at.is_some() && item.one_in(50, 22),
        );
        if tagged || noted || hidden {
            let _saved = archive.edit_user_work(item.id, now(), workspace, |work| {
                if tagged {
                    work.set_tag(&text::tag(spread(item.serial, 23) % 40), true);
                    work.set_tag(&text::tag(spread(item.serial, 24) % 40), true);
                }
                if noted {
                    work.notes = "나중에 다시 볼 부분을 적은 메모예요.\n".repeat(5);
                }
                work.hidden = hidden;
            })?;
        }
    }
    for number in 0..20 {
        let items = (all.iter())
            .filter(|item| item.one_in(40 + number * 40, 30 + number))
            .map(|item| item.id)
            .take(500)
            .collect();
        let collection = Collection::new(format!("벤치 모음 {number}"), items, now());
        let _saved = archive.create_collection(&collection, workspace)?;
    }
    Ok(())
}

/// 30 followed playlists of up to 200 videos, half of them items of the library.
fn followed_playlists(
    archive: &mut Archive,
    workspace: &mut Workspace,
    all: &[&SeededItem],
) -> Result {
    for number in 0..30_u64 {
        let source = SourceId::youtube(format!("PLbench{number:03}"));
        let mut playlist = Playlist::new(source, format!("벤치 재생목록 {number}"));
        let mut entries = Vec::new();
        for place in 0..20 + number * 180 / 29 {
            let known = &all[(spread(place, 40 + number) % all.len() as u64) as usize];
            let (video, title) = if place % 2 == 0 {
                (known.video.clone(), known.title.clone())
            } else {
                let title = format!("다른 채널의 영상 {place}");
                (format!("other{number:02}{place:04}"), title)
            };
            let entry = Entry {
                video,
                title: Some(title),
                uploader: None,
                availability: Availability::Available,
            };
            entries.push((u32::try_from(place)?, entry));
        }
        playlist.complete_read(entries, now())?;
        let _saved = archive.save_playlist(&playlist, workspace)?;
    }
    Ok(())
}

/// Ten community posts in each subscribed channel, which the library search reads too.
fn posts(archive: &mut Archive, workspace: &mut Workspace, channels: &[Seeded]) -> Result {
    for (index, channel) in channels.iter().enumerate().filter(|(_, c)| c.subscribed) {
        for number in 0..10 {
            let source = SourceId::youtube(format!("Ugbench{index:04}{number:02}"));
            let at = now() - SignedDuration::from_hours(100 * number);
            let mut post = Post::new(source, Audience::Public, at);
            post.published = Some(Published::Exact { at });
            post.body.push(Run {
                text: "다음 방송 일정과 새 소식을 알려 드려요. ".repeat(5),
                bold: false,
                italic: false,
                link: None,
            });
            let _saved = archive.save_post(channel.id, &post, &[], workspace)?;
        }
    }
    Ok(())
}

/// Chapters and two comments with songs on half of the singing broadcasts. The person added a
/// third of the songs, so the rest match no catalog, and tagged one of these broadcasts in ten.
fn setlists(archive: &mut Archive, workspace: &mut Workspace, all: &[&SeededItem]) -> Result {
    for number in (0..text::SONGS).step_by(3) {
        let (title, artist) = text::song(number);
        let song = UserSong::new(title, artist, now());
        let _saved = archive.create_user_song(&song, workspace)?;
    }
    for item in all.iter().filter(|item| item.is_sung()) {
        let list = text::setlist(item.serial);
        let greeting = "오늘도 좋은 노래 고마워요. 다음 방송도 기대할게요.\n".repeat(20);
        let sources = [
            (SourceKind::Chapters, "chapters".to_owned(), list.clone()),
            (
                SourceKind::Comment,
                format!("comment-{}-1", item.video),
                format!("{list}{greeting}"),
            ),
            (
                SourceKind::Comment,
                format!("comment-{}-2", item.video),
                format!("{greeting}{list}"),
            ),
        ];
        let observations = sources.map(|(kind, id, text)| Observation::Seen {
            snapshot: Snapshot {
                kind,
                id,
                text,
                stamps: Vec::new(),
                author_handle: (kind == SourceKind::Comment).then(|| "@bench-viewer".into()),
                author_channel_id: None,
                observed: now(),
            },
            pinned: false,
            uploader: kind == SourceKind::Chapters,
        });
        let _saved = archive.save_setlist_sources(item.id, observations, workspace)?;
        if item.one_in(10, 11) {
            let mut setlist = Setlist::new(item.id);
            setlist.singing = Some(true);
            let _saved = archive.save_setlist(setlist, now(), workspace)?;
        }
    }
    Ok(())
}

/// Transcripts of 400 segments on one saved broadcast in five.
fn transcripts(archive: &mut Archive, workspace: &mut Workspace, all: &[&SeededItem]) -> Result {
    let model = SpeechModel {
        name: "bench".into(),
        version: 1,
    };
    for item in (all.iter()).filter(|item| item.saved && item.is_ended(Tab::Live)) {
        if !item.one_in(5, 12) {
            continue;
        }
        let version = archive.catalog().items[&item.id].record.versions()[0].id;
        let mut transcript =
            GeneratedTranscript::new(item.id, model.clone(), version, now(), now());
        transcript.segments = (0..400_u32)
            .map(|index| {
                let start = f64::from(index * 13);
                let span = TranscriptSpan::new(start, start + 12.0, None);
                Segment::new(span, text::speech(item.serial, u64::from(index)))
            })
            .collect();
        let _saved = archive.save_generated_transcript(&transcript, workspace)?;
    }
    Ok(())
}

/// What the finished library holds, as `name: count` lines.
pub fn describe(archive: &Archive, workspace: &Workspace) -> Result {
    let catalog = archive.catalog();
    let mut sizes = BTreeMap::<ChannelId, usize>::new();
    for entry in catalog.items.values() {
        *sizes.entry(entry.owner).or_default() += 1;
    }
    let saved = (catalog.items.values()).filter(|entry| !entry.record.versions().is_empty());
    let discoveries = (catalog.items.keys())
        .filter_map(|id| workspace.discovery(*id).transpose())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let classed = |class| (discoveries.iter().filter(|found| found.class == class)).count();
    let lines = workspace.song_lines()?;
    let transcripts = (catalog.items.keys())
        .map(|id| workspace.has_generated_transcript(*id))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (name, count) in [
        ("items", catalog.items.len()),
        ("channels", catalog.channels.len()),
        (
            "largest channel",
            sizes.values().copied().max().unwrap_or(0),
        ),
        ("subscriptions", workspace.subscribed_channels()?.len()),
        ("items with media", saved.count()),
        ("baseline discoveries", classed(Class::Baseline)),
        ("new discoveries", classed(Class::New)),
        ("items with user work", catalog.user_work.len()),
        ("collections", catalog.collections.len()),
        ("playlists", catalog.playlists.len()),
        ("posts", catalog.posts.len()),
        ("items with setlist sources", catalog.music.sources.len()),
        ("song lines", lines.values().map(Vec::len).sum()),
        ("setlist checks", workspace.setlist_checks()?.len()),
        (
            "transcripts",
            transcripts.into_iter().filter(|has| *has).count(),
        ),
        ("open jobs", queue::open_jobs(workspace)?.len()),
        ("unreadable records", catalog.problems.len()),
    ] {
        println!("{name}: {count}");
    }
    Ok(())
}
