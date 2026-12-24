//! Fills a disposable Archive with items and times what the app reads and writes on it.
//!
//! - `seed <archive> <workspaces> <images> [count]` creates one large channel for `page.mjs`.
//!   `<images>` holds the JPEG files that items share as thumbnails, half of them saved in the
//!   Archive and half in the Workspace's cache, so nothing asks YouTube.
//! - `seed-many <archive> <workspaces> [items] [channels]` creates a whole library, 30,000 items
//!   in 100 channels by default, with the Workspace state that the timed reads depend on. The
//!   same arguments give the same library except for the random IDs of its records. Thumbnails
//!   are not images, so the app shows none.
//! - `time <archive> <workspaces> [rounds]` times each read in 10 rounds by default.
//! - `write <archive> <workspaces> [rounds]` times what a channel scan, playback and a tag edit
//!   save. Each round adds 30 videos to the largest channel, so run `time` first.
//!
//! `mise run check:scale -- <command>` runs a release build. `time` and `write` print one
//! `name: median, slowest` line per operation, with the size of what it gave where that matters.
//! Compare two builds on one seeded Archive in alternating runs, since the disk cache and other
//! programs move single timings.

mod page;
mod scale;
mod state;
mod text;
mod time;
mod write;
mod youtube;

use std::env::args;
use std::error::Error;
use std::fs;
use std::path::Path;

use fermata_core::MediaKind;
use fermata_core::archive::{
    Archive, ArchiveId, Attachment, AttachmentKind, ChannelId, Download, Item, Origin,
};
use fermata_core::index::Workspace;
use fermata_core::music::UserSongs;
use jiff::Timestamp;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "usage: channel-check seed <archive> <workspaces> <images> [count] \
    | seed-many <archive> <workspaces> [items] [channels] \
    | time <archive> <workspaces> [rounds] \
    | write <archive> <workspaces> [rounds]";

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["seed", root, workspaces, images] => page::seed(root, workspaces, images, 960),
        ["seed", root, workspaces, images, count] => {
            page::seed(root, workspaces, images, count.parse()?)
        }
        ["seed-many", root, workspaces] => scale::seed(root, workspaces, 30_000, 100),
        ["seed-many", root, workspaces, items] => {
            scale::seed(root, workspaces, items.parse()?, 100)
        }
        ["seed-many", root, workspaces, items, channels] => {
            scale::seed(root, workspaces, items.parse()?, channels.parse()?)
        }
        ["time", root, workspaces] => time::run(root, workspaces, 10),
        ["time", root, workspaces, rounds] => time::run(root, workspaces, rounds.parse()?),
        ["write", root, workspaces] => write::run(root, workspaces, 10),
        ["write", root, workspaces, rounds] => write::run(root, workspaces, rounds.parse()?),
        _ => Err(USAGE.into()),
    }
}

/// The time that seeds and reads take as now, so results do not depend on the day they ran.
fn now() -> Timestamp {
    "2026-12-01T12:00:00Z".parse().expect("a timestamp")
}

fn workspace(archive: ArchiveId, workspaces: &str) -> Result<Workspace> {
    fs::create_dir_all(workspaces)?;
    let file = Path::new(workspaces).join(format!("{archive}.sqlite"));
    Ok(Workspace::open(file)?)
}

/// Saves `item` with a version downloaded at `at` and `thumbnail` as its picture.
fn save_with_media(
    archive: &mut Archive,
    workspace: &mut Workspace,
    owner: ChannelId,
    item: &Item,
    thumbnail: &[u8],
    at: Timestamp,
) -> Result {
    let attachment = archive.stage_attachment(Attachment {
        file: "thumbnail.jpg".into(),
        kind: AttachmentKind::Thumbnail,
        chat: None,
    })?;
    fs::write(attachment.path(), thumbnail)?;
    let _saved = archive.create_item(owner, item, None, &[], workspace)?;
    let media = archive.stage_media(MediaKind::Video, Origin::Download)?;
    fs::write(media.path(), b"no media")?;
    let download = Download {
        version: media.version().id,
        formats: "137+251".into(),
        size: 8,
        sha256: "0".repeat(64),
        at,
    };
    let _saved = archive.add_download(
        item.id(),
        &media,
        &download,
        None,
        &[attachment],
        workspace,
        |_| {},
    )?;
    Ok(())
}

/// Derives stale song lines, as the app does before each search, and returns the catalog. It holds
/// the person's own songs alone, since the song database is a separate download.
fn refresh_songs(workspace: &mut Workspace) -> Result<UserSongs> {
    let songs = UserSongs::new(workspace.user_songs()?.values());
    let stamp = songs.stamp().to_owned();
    workspace.refresh_song_lines(&songs, &stamp)?;
    Ok(songs)
}
