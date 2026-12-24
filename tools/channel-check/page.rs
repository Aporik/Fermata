//! The one large channel that `page.mjs` opens in the app.

use std::fs;
use std::path::Path;

use fermata_core::archive::{Archive, Channel, Item, Published, SourceId, Tab};
use fermata_core::channels::url_cache_key;
use jiff::SignedDuration;

use crate::{Result, now, save_with_media, workspace};

pub fn seed(root: &str, workspaces: &str, images: &str, count: usize) -> Result {
    fs::create_dir_all(root)?;
    let mut archive = Archive::create(root)?;
    let mut workspace = workspace(archive.id(), workspaces)?;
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
            at: now() - SignedDuration::from_hours(24 * i64::try_from(index)?),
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
        let at = now() - SignedDuration::from_hours(5 * i64::try_from(index)?);
        save_with_media(&mut archive, &mut workspace, channel.id(), &item, image, at)?;
    }
    let _saved = archive.update_channel(channel.id(), &mut workspace, |channel| {
        for (tab, videos) in tabs {
            channel.set_order(source.clone(), tab, videos);
        }
    })?;
    println!("{} {}", archive.id(), channel.id());
    Ok(())
}
