//! Searches community posts from the Workspace index only.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::archive::{
    ChannelEntry, ChannelId, ItemEntry, ItemId, PostEntry, PostId, Published, SourceId, TimeUnit,
    post::{Audience, Link, Original, PostAttachment, Run},
};

use super::{LIMIT, MediaState, fold};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum PostAudience {
    Public,
    Members,
}

impl From<Audience> for PostAudience {
    fn from(value: Audience) -> Self {
        match value {
            Audience::Public => Self::Public,
            Audience::Members => Self::Members,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryPostPollChoice {
    pub text: String,
    pub percentage: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryPostPoll {
    pub choices: Vec<LibraryPostPollChoice>,
    pub total: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryPostVideo {
    pub video: Option<String>,
    pub title: Option<String>,
    pub item: Option<ItemId>,
    pub playable: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryPostRepost {
    pub author_name: Option<String>,
    pub body: String,
    pub image_count: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryPost {
    pub id: PostId,
    pub channel: ChannelId,
    pub channel_name: String,
    pub source: SourceId,
    pub audience: PostAudience,
    pub body: String,
    pub published: Option<Published>,
    pub image_count: u32,
    pub poll: Option<LibraryPostPoll>,
    pub video: Option<LibraryPostVideo>,
    pub repost: Option<LibraryPostRepost>,
    pub edited: bool,
    pub revision_count: u32,
}

pub(super) fn search_posts(
    channels: &BTreeMap<ChannelId, ChannelEntry>,
    channel_names: &HashMap<ChannelId, String>,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
    youtube_items: &HashMap<&str, &ItemEntry>,
    posts: &BTreeMap<PostId, PostEntry>,
    words: &[&str],
    raw_id: &str,
) -> (Vec<LibraryPost>, u32) {
    let mut matched = Vec::new();
    for entry in posts.values() {
        let (Some(channel), Some(folded_channel)) =
            (channels.get(&entry.owner), channel_names.get(&entry.owner))
        else {
            continue;
        };
        let content = fold(&post_searchable_text(
            entry,
            youtube_channels,
            youtube_items,
        ));
        let exact_id = !raw_id.is_empty() && post_has_id(entry, raw_id);
        let by_content = exact_id || words.iter().all(|word| content.contains(word));
        if !by_content
            && !words
                .iter()
                .all(|word| content.contains(word) || folded_channel.contains(word))
        {
            continue;
        }
        let published = published_estimate(entry.record.published.as_ref());
        matched.push((
            (
                !by_content,
                Reverse(published),
                folded_channel.as_str(),
                channel.record.name.as_str(),
                entry.record.id(),
            ),
            entry,
            channel.record.name.as_str(),
        ));
    }
    let total = u32::try_from(matched.len()).unwrap_or(u32::MAX);
    matched.sort_by_key(|(a, _, _)| *a);
    let found = matched
        .into_iter()
        .take(LIMIT)
        .map(|(_, entry, channel_name)| {
            library_post(entry, channel_name, youtube_channels, youtube_items)
        })
        .collect();
    (found, total)
}

fn library_post(
    entry: &PostEntry,
    channel_name: &str,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
    youtube_items: &HashMap<&str, &ItemEntry>,
) -> LibraryPost {
    let mut image_count = 0u32;
    let mut poll = None;
    let mut video = None;
    let mut repost = None;
    for attachment in &entry.record.attachments {
        match attachment {
            PostAttachment::Image(_) => image_count += 1,
            PostAttachment::Poll { choices, total, .. } if poll.is_none() => {
                poll = Some(LibraryPostPoll {
                    choices: choices
                        .iter()
                        .map(|choice| LibraryPostPollChoice {
                            text: choice.text.clone(),
                            percentage: choice.percentage.clone(),
                        })
                        .collect(),
                    total: total.clone(),
                });
            }
            PostAttachment::Video { video: id, title } if video.is_none() => {
                let resolved = id.as_deref().and_then(|v| youtube_items.get(v).copied());
                video = Some(LibraryPostVideo {
                    video: id.clone(),
                    title: title
                        .clone()
                        .or_else(|| resolved.map(|item| item.record.title.clone())),
                    item: resolved.map(|item| item.record.id()),
                    playable: resolved
                        .is_some_and(|item| MediaState::of(item) == MediaState::Saved),
                });
            }
            PostAttachment::Repost(original) if repost.is_none() => {
                repost = Some(library_repost(original, youtube_channels));
            }
            _ => {}
        }
    }
    LibraryPost {
        id: entry.record.id(),
        channel: entry.owner,
        channel_name: channel_name.to_owned(),
        source: entry.record.source().clone(),
        audience: entry.record.audience.into(),
        body: join_runs(&entry.record.body),
        published: entry.record.published.clone(),
        image_count,
        poll,
        video,
        repost,
        edited: !entry.history.is_empty(),
        revision_count: u32::try_from(entry.history.len()).unwrap_or(u32::MAX),
    }
}

fn library_repost(
    original: &Original,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
) -> LibraryPostRepost {
    let author_name = original
        .name
        .clone()
        .or_else(|| {
            original
                .author
                .as_deref()
                .and_then(|id| youtube_channels.get(id).map(|(_, name)| (*name).to_owned()))
        })
        .or_else(|| original.author.clone());
    let image_count = original
        .attachments
        .iter()
        .filter(|attachment| matches!(attachment, PostAttachment::Image(_)))
        .count();
    LibraryPostRepost {
        author_name,
        body: join_runs(&original.body),
        image_count: u32::try_from(image_count).unwrap_or(u32::MAX),
    }
}

fn join_runs(runs: &[Run]) -> String {
    let mut text = String::new();
    for run in runs {
        text.push_str(&run.text);
    }
    text
}

fn push_attachments_text(
    out: &mut String,
    attachments: &[PostAttachment],
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
    youtube_items: &HashMap<&str, &ItemEntry>,
) {
    for attachment in attachments {
        match attachment {
            PostAttachment::Poll { choices, .. } => {
                for choice in choices {
                    out.push(' ');
                    out.push_str(&choice.text);
                }
            }
            PostAttachment::Video { title, video } => {
                if let Some(title) = title.as_deref().or_else(|| {
                    video
                        .as_deref()
                        .and_then(|id| youtube_items.get(id))
                        .map(|item| item.record.title.as_str())
                }) {
                    out.push(' ');
                    out.push_str(title);
                }
            }
            PostAttachment::Repost(original) => {
                if let Some(name) = &original.name {
                    out.push(' ');
                    out.push_str(name);
                }
                if let Some(author) = &original.author {
                    if let Some((_, name)) = youtube_channels.get(author.as_str()) {
                        out.push(' ');
                        out.push_str(name);
                    }
                    out.push(' ');
                    out.push_str(author);
                }
                out.push(' ');
                out.push_str(&join_runs(&original.body));
                push_attachments_text(out, &original.attachments, youtube_channels, youtube_items);
            }
            PostAttachment::Image(_) | PostAttachment::Unknown { .. } => {}
        }
    }
}

fn post_searchable_text(
    entry: &PostEntry,
    youtube_channels: &HashMap<&str, (ChannelId, &str)>,
    youtube_items: &HashMap<&str, &ItemEntry>,
) -> String {
    let mut out = join_runs(&entry.record.body);
    push_attachments_text(
        &mut out,
        &entry.record.attachments,
        youtube_channels,
        youtube_items,
    );
    out
}

fn runs_have_id(runs: &[Run], raw_id: &str) -> bool {
    runs.iter().any(|run| match run.link.as_ref() {
        Some(Link::Video { video }) => video == raw_id,
        Some(Link::Playlist { playlist }) => playlist == raw_id,
        Some(Link::Channel { channel }) => channel == raw_id,
        _ => false,
    })
}

fn attachments_have_id(attachments: &[PostAttachment], raw_id: &str) -> bool {
    attachments.iter().any(|attachment| match attachment {
        PostAttachment::Video { video, .. } => video.as_deref() == Some(raw_id),
        PostAttachment::Repost(original) => {
            original.post == raw_id
                || original.author.as_deref() == Some(raw_id)
                || runs_have_id(&original.body, raw_id)
                || attachments_have_id(&original.attachments, raw_id)
        }
        _ => false,
    })
}

fn post_has_id(entry: &PostEntry, raw_id: &str) -> bool {
    entry.record.source().id == raw_id
        || runs_have_id(&entry.record.body, raw_id)
        || attachments_have_id(&entry.record.attachments, raw_id)
}

fn published_estimate(published: Option<&Published>) -> Option<i128> {
    const SECOND: i128 = 1_000_000_000;
    const DAY: i128 = 86_400 * SECOND;
    match published? {
        Published::Exact { at } => Some(at.as_nanosecond()),
        Published::Day { on } => {
            let epoch = jiff::civil::date(1970, 1, 1);
            let low = i128::from(epoch.until((jiff::Unit::Day, *on)).ok()?.get_days()) * DAY;
            Some(low + (DAY - 1) / 2)
        }
        Published::Approximate {
            ago,
            unit,
            observed,
        } => {
            let end = observed.as_nanosecond();
            let n = i128::from(*ago);
            let (short, long) = match unit {
                TimeUnit::Second => (SECOND, SECOND),
                TimeUnit::Minute => (60 * SECOND, 60 * SECOND),
                TimeUnit::Hour => (3600 * SECOND, 3600 * SECOND),
                TimeUnit::Day => (DAY, DAY),
                TimeUnit::Week => (7 * DAY, 7 * DAY),
                TimeUnit::Month => (28 * DAY, 31 * DAY),
                TimeUnit::Year => (365 * DAY, 366 * DAY),
                TimeUnit::Unknown => return None,
            };
            let low = end - (n + 1) * long;
            let high = end - n * short;
            Some((low + high) / 2)
        }
    }
}
