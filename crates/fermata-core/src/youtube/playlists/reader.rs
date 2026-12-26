use crate::archive::{
    Playlist, SourceId,
    playlist::{Availability, Entry},
};
use crate::channels::url::is_channel_id;
use crate::index::ChannelPlaylist;
use crate::youtube::catalog::{
    Request, Transport,
    playlist::{continuation, count, find, texts},
};
use jiff::Timestamp;
use serde_json::Value;
use std::collections::HashSet;

pub fn id(input: &str) -> Result<String, String> {
    let input = input.trim();
    let id = if let Some((host, tail)) = input
        .strip_prefix("https://")
        .or_else(|| input.strip_prefix("http://"))
        .and_then(|s| s.split_once('/'))
    {
        if !matches!(
            host,
            "youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtu.be"
        ) {
            return Err("invalid playlist host".into());
        }
        tail.split('#')
            .next()
            .and_then(|s| s.split_once('?'))
            .and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("list=")))
            .ok_or("missing playlist ID")?
    } else {
        input
    };
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("invalid playlist ID".into());
    }
    Ok(id.to_owned())
}

fn channel(value: &Value) -> Option<String> {
    match value {
        Value::Object(fields) => fields
            .get("browseId")
            .and_then(Value::as_str)
            .filter(|id| is_channel_id(id))
            .map(str::to_owned)
            .or_else(|| fields.values().find_map(channel)),
        Value::Array(values) => values.iter().find_map(channel),
        _ => None,
    }
}

fn entry(item: &Value) -> Result<(u32, Entry), String> {
    let model = &item["lockupViewModel"];
    if !matches!(
        model["contentType"].as_str(),
        Some("LOCKUP_CONTENT_TYPE_VIDEO" | "LOCKUP_CONTENT_TYPE_STATION")
    ) {
        return Err("unexpected playlist entry".into());
    }
    let video = model["contentId"]
        .as_str()
        .ok_or("missing video ID")?
        .to_owned();
    let position = model
        .pointer("/rendererContext/commandContext/onTap/innertubeCommand/watchEndpoint/index")
        .and_then(Value::as_u64)
        .and_then(|n| n.try_into().ok())
        .ok_or("missing playlist position")?;
    let metadata = &model["metadata"]["lockupMetadataViewModel"];
    let title = metadata
        .get("title")
        .map(|t| {
            t["content"]
                .as_str()
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
                .ok_or("invalid title")
        })
        .transpose()?;
    let availability = if title.is_some() {
        Availability::Available
    } else {
        Availability::Unavailable
    };
    Ok((
        position,
        Entry {
            video,
            title,
            uploader: channel(metadata).or_else(|| channel(&model["contentImage"])),
            availability,
        },
    ))
}

fn pages(
    transport: &mut impl Transport,
    mut request: Request,
    mut first: impl FnMut(&Value) -> Result<&Value, String>,
    mut visit: impl FnMut(&Value) -> Result<(), String>,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    loop {
        let body = transport.send(&request).map_err(|e| e.to_string())?;
        let page: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let list = if seen.is_empty() {
            first(&page)?
        } else {
            let mut actions = page["onResponseReceivedActions"]
                .as_array()
                .ok_or("missing actions")?
                .iter()
                .filter_map(|a| a.get("appendContinuationItemsAction"));
            let action = actions.next().ok_or("missing continuation")?;
            if actions.next().is_some() {
                return Err("ambiguous continuation".into());
            }
            &action["continuationItems"]
        };
        let items = list.as_array().ok_or("missing item list")?;
        if !seen.is_empty() && items.is_empty() {
            return Err("empty continuation".into());
        }
        let mut next = None;
        for item in items {
            if next.is_some() {
                return Err("unexpected item after continuation".into());
            }
            next = continuation(item)?;
            if next.is_none() {
                visit(item)?
            }
        }
        let Some(token) = next else { return Ok(()) };
        if !seen.insert(token.clone()) {
            return Err("repeated continuation".into());
        }
        request = Request::BrowseNext { token };
    }
}

/// The playlists on the Playlists tab of the channel `source`, in its order.
pub fn choices(
    transport: &mut impl Transport,
    source: &str,
) -> Result<Vec<ChannelPlaylist>, String> {
    if !is_channel_id(source) {
        return Err("invalid channel".into());
    }
    let mut choices = Vec::new();
    pages(
        transport,
        Request::Playlist {
            browse_id: source.into(),
            params: "EglwbGF5bGlzdHPyBgQKAkIA".into(),
        },
        |page| {
            let tabs = find("tabs", &page["contents"])
                .and_then(Value::as_array)
                .ok_or("missing tabs")?;
            let tab = tabs
                .iter()
                .map(|v| &v["tabRenderer"])
                .find(|t| {
                    t["selected"] == true
                        && t.pointer("/endpoint/commandMetadata/webCommandMetadata/url")
                            .and_then(Value::as_str)
                            .is_some_and(|url| url.ends_with("/playlists"))
                })
                .ok_or("missing playlists tab")?;
            Ok(&tab["content"]["richGridRenderer"]["contents"])
        },
        |item| {
            let model = &item["richItemRenderer"]["content"]["lockupViewModel"];
            if model["contentType"] == "LOCKUP_CONTENT_TYPE_PLAYLIST" {
                choices.push(choice(model)?);
            }
            Ok(())
        },
    )?;
    Ok(choices)
}

fn choice(model: &Value) -> Result<ChannelPlaylist, String> {
    let image = &model["contentImage"]["collectionThumbnailViewModel"]["primaryThumbnail"]["thumbnailViewModel"];
    let thumbnail = (image["image"]["sources"].as_array().into_iter().flatten())
        .filter_map(|source| Some((source["width"].as_u64()?, source["url"].as_str()?)))
        .max_by_key(|(width, _)| *width)
        .map(|(_, url)| url.to_owned());
    let videos = (image["overlays"].as_array().into_iter().flatten())
        .flat_map(|overlay| {
            (overlay["thumbnailOverlayBadgeViewModel"]["thumbnailBadges"].as_array())
                .into_iter()
                .flatten()
        })
        .filter_map(|badge| badge["thumbnailBadgeViewModel"]["text"].as_str())
        .find_map(count)
        .and_then(|n| u32::try_from(n).ok());
    Ok(ChannelPlaylist {
        id: id(model["contentId"].as_str().ok_or("missing playlist ID")?)?,
        name: model
            .pointer("/metadata/lockupMetadataViewModel/title/content")
            .and_then(Value::as_str)
            .ok_or("missing playlist name")?
            .to_owned(),
        thumbnail,
        videos,
    })
}

pub(super) fn request(source: &SourceId) -> Request {
    Request::Playlist {
        browse_id: format!("VL{}", source.id),
        params: "wgYCCAA=".into(),
    }
}

fn read(
    transport: &mut impl Transport,
    source: &SourceId,
    old: Option<&Playlist>,
) -> Result<Playlist, String> {
    let mut playlist = old
        .cloned()
        .unwrap_or_else(|| Playlist::new(source.clone(), &source.id));
    let mut entries = Vec::new();
    let mut total = None;
    pages(
        transport,
        request(source),
        |page| {
            if page["alerts"].as_array().is_some_and(|a| {
                a.iter().any(|v| {
                    find("type", v).is_some_and(|t| t == "ERROR")
                        || v.to_string().contains("Unavailable videos are hidden")
                })
            }) {
                return Err("playlist unavailable or filtered".into());
            }
            let header = &page["header"];
            if let Some(name) = page
                .pointer("/metadata/playlistMetadataRenderer/title")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| find("title", header).and_then(|v| texts(v).into_iter().next()))
            {
                playlist.name = name;
            }
            if let Some(publisher) = channel(header).or_else(|| channel(&page["sidebar"])) {
                playlist.publisher = Some(publisher)
            }
            total = texts(header).iter().find_map(|s| count(s));
            let sections = find("sectionListRenderer", &page["contents"])
                .ok_or("missing playlist sections")?;
            Ok(&sections["contents"][0]["itemSectionRenderer"]["contents"])
        },
        |item| {
            entries.push(entry(item)?);
            Ok(())
        },
    )?;
    if total.is_some_and(|n| entries.len() < n) {
        return Err("incomplete playlist".into());
    }
    playlist
        .complete_read(entries, Timestamp::now())
        .map_err(|_| "invalid playlist order")?;
    Ok(playlist)
}

pub fn confirmed(
    transport: &mut impl Transport,
    source: &SourceId,
    old: Option<&Playlist>,
) -> Result<Playlist, String> {
    let first = read(transport, source, old)?;
    if first.entries().is_empty()
        || old.is_some_and(|p| first.entries().len() * 2 < p.entries().len())
    {
        let second = read(transport, source, old)?;
        let order = |e: &Entry| (e.video.clone(), e.availability);
        if !first
            .entries()
            .iter()
            .map(order)
            .eq(second.entries().iter().map(order))
        {
            return Err("playlist reads disagree".into());
        }
        return Ok(second);
    }
    Ok(first)
}
