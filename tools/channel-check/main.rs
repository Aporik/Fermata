//! Fills a disposable Archive with one large channel and times what its page reads.
//!
//! - `seed <archive> <workspaces> <images> [count]` creates the channel. `<images>` holds the
//!   JPEG files that items share as thumbnails, half of them saved in the Archive and half in the
//!   Workspace's cache, so nothing asks YouTube.
//! - `time <archive> <workspaces>` prints the time and size of each query.

use std::env::args;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Instant;

use fermata_core::MediaKind;
use fermata_core::archive::{
    Archive, Attachment, AttachmentKind, Channel, Download, Item, Origin, Published, SourceId, Tab,
};
use fermata_core::channels::{
    HomeList, channel_detail, home, home_list, list_channels, url_cache_key,
};
use fermata_core::index::Workspace;
use jiff::{SignedDuration, Timestamp};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const ROUNDS: usize = 20;

fn main() -> Result {
    let args: Vec<String> = args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["seed", root, workspaces, images] => seed(root, workspaces, images, 960),
        ["seed", root, workspaces, images, count] => {
            seed(root, workspaces, images, count.parse()?)
        }
        ["time", root, workspaces] => time(root, workspaces),
        _ => Err(
            "usage: channel-check seed <archive> <workspaces> <images> [count] | time <archive> <workspaces>"
                .into(),
        ),
    }
}

fn workspace(archive: &Archive, workspaces: &str) -> Result<Workspace> {
    fs::create_dir_all(workspaces)?;
    let file = Path::new(workspaces).join(format!("{}.sqlite", archive.id()));
    Ok(Workspace::open(file)?)
}

fn seed(root: &str, workspaces: &str, images: &str, count: usize) -> Result {
    fs::create_dir_all(root)?;
    let mut archive = Archive::create(root)?;
    let mut workspace = workspace(&archive, workspaces)?;
    archive.reindex(&mut workspace)?;
    let mut thumbnails = Vec::new();
    for file in fs::read_dir(images)? {
        thumbnails.push(fs::read(file?.path())?);
    }
    let cache = Path::new(workspaces)
        .join(format!("{}.cache", archive.id()))
        .join("thumbnails");
    fs::create_dir_all(&cache)?;

    let source = SourceId::youtube(format!("UC{:022}", 1));
    let channel = Channel::new("벤치마크 채널", vec![source.clone()]);
    let _saved = archive.create_channel(&channel, &mut workspace)?;
    let newest: Timestamp = "2026-12-01T12:00:00Z".parse()?;
    let mut tabs = [
        (Tab::Videos, Vec::new()),
        (Tab::Live, Vec::new()),
        (Tab::Shorts, Vec::new()),
    ];
    for index in 0..count {
        let video = format!("bench{index:06}");
        // Half videos, a third broadcasts, the rest Shorts.
        let tab = [0, 1, 0, 1, 0, 2][index % 6];
        tabs[tab].1.push(video.clone());
        let title = format!("【벤치마크】 {index}번째 영상 제목은 두 줄까지 이어질 만큼 길어요");
        let mut item = Item::new(title, Some(SourceId::youtube(&video)));
        item.description = Some("영상 설명 한 줄이에요. https://example.com/link\n".repeat(30));
        item.published = Some(Published::Exact {
            at: newest - SignedDuration::from_hours(24 * i64::try_from(index)?),
        });
        item.duration = Some(if tab == 2 { 45 } else { 5400 });
        let url = format!("https://i.ytimg.com/vi/{video}/hq720.jpg");
        item.thumbnails.push(url.clone());
        let image = &thumbnails[index % thumbnails.len()];
        // Both halves reach every tab.
        if index / 6 % 2 == 1 {
            fs::write(cache.join(url_cache_key(&url)), image)?;
            let _saved = archive.create_item(channel.id(), &item, None, &[], &mut workspace)?;
            continue;
        }
        let attachment = archive.stage_attachment(Attachment {
            file: "thumbnail.jpg".into(),
            kind: AttachmentKind::Thumbnail,
            chat: None,
        })?;
        fs::write(attachment.path(), image)?;
        let _saved = archive.create_item(channel.id(), &item, None, &[], &mut workspace)?;
        let media = archive.stage_media(MediaKind::Video, Origin::Download)?;
        fs::write(media.path(), b"no media")?;
        let download = Download {
            version: media.version().id,
            formats: "137+251".into(),
            size: 8,
            sha256: "0".repeat(64),
            at: newest - SignedDuration::from_hours(5 * i64::try_from(index)?),
        };
        let _saved = archive.add_download(
            item.id(),
            &media,
            &download,
            None,
            &[attachment],
            &mut workspace,
            |_| {},
        )?;
    }
    let _saved = archive.update_channel(channel.id(), &mut workspace, |channel| {
        for (tab, videos) in tabs {
            channel.set_order(source.clone(), tab, videos);
        }
    })?;
    println!("{} {}", archive.id(), channel.id());
    Ok(())
}

fn time(root: &str, workspaces: &str) -> Result {
    let started = Instant::now();
    let mut archive = Archive::open(root)?;
    let mut workspace = workspace(&archive, workspaces)?;
    archive.reindex(&mut workspace)?;
    println!("open and index: {:?}", started.elapsed());
    let channels: Vec<_> = archive.catalog().channels.keys().copied().collect();
    let started = Instant::now();
    for _ in 0..ROUNDS {
        list_channels(&archive, &workspace)?;
    }
    println!("list channels: {:?}", started.elapsed() / ROUNDS as u32);
    let started = Instant::now();
    for _ in 0..ROUNDS {
        home(&archive, &workspace)?;
    }
    println!("home: {:?}", started.elapsed() / ROUNDS as u32);
    let started = Instant::now();
    let saved = home_list(&archive, &workspace, HomeList::Saved)?;
    println!("{} saved items: {:?}", saved.len(), started.elapsed());
    for id in channels {
        let started = Instant::now();
        for _ in 0..ROUNDS {
            channel_detail(&archive, &workspace, id)?;
        }
        let query = started.elapsed() / ROUNDS as u32;
        let detail = channel_detail(&archive, &workspace, id)?;
        let started = Instant::now();
        let json = serde_json::to_string(&detail)?;
        println!(
            "channel of {} items: query {query:?}, serialize {:?}, {} KB",
            detail.items.len(),
            started.elapsed(),
            json.len() / 1024
        );
    }
    Ok(())
}
