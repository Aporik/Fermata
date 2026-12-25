//! InnerTube browse responses for a channel tab and its continuations.

use jiff::Timestamp;
use serde_json::Value;

use super::{Broadcast, Listing, Observation, Tab, Token, canonical_thumbnail};
use crate::archive::{Published, SourceId, TimeUnit};
use crate::index::{Seen, SourceName};
use crate::youtube::{array, percent_decode};

pub(super) fn following(tab: Tab) -> Option<Tab> {
    match tab {
        Tab::Videos => Some(Tab::Shorts),
        Tab::Shorts => Some(Tab::Live),
        Tab::Live => None,
    }
}

/// Ends the URL of the selected tab in a browse response.
fn path(tab: Tab) -> &'static str {
    match tab {
        Tab::Videos => "/videos",
        Tab::Shorts => "/shorts",
        Tab::Live => "/streams",
    }
}

pub(super) fn first(body: &str, tab: Tab, seen: Timestamp) -> Result<Listing, String> {
    let response = json(body)?;
    Ok(Listing {
        name: name(&response),
        avatar: avatar(&response).map(str::to_owned),
        ..selected(&response, tab, seen)?
    })
}

/// What YouTube calls the channel, which every page of the channel tells.
pub(crate) fn name(response: &Value) -> Option<SourceName> {
    let channel = response.pointer("/metadata/channelMetadataRenderer")?;
    let name = channel["title"].as_str()?.trim();
    let handle = channel["vanityChannelUrl"]
        .as_str()
        .and_then(|url| url.trim_end_matches('/').rsplit('/').next())
        .filter(|s| s.starts_with('@') && s.len() > 1)
        // YouTube percent-encodes a handle that is not ASCII.
        .map(|handle| percent_decode(handle).unwrap_or_else(|| handle.to_owned()));
    (!name.is_empty()).then(|| SourceName {
        name: name.to_owned(),
        handle,
    })
}

/// The channel's profile image, which every page of the channel names.
pub(crate) fn avatar(response: &Value) -> Option<&str> {
    array(response.pointer("/metadata/channelMetadataRenderer/avatar/thumbnails"))
        .iter()
        .rev()
        .find_map(|image| image["url"].as_str())
}

fn selected(response: &Value, tab: Tab, seen: Timestamp) -> Result<Listing, String> {
    let selected = response
        .pointer("/contents/twoColumnBrowseResultsRenderer/tabs")
        .and_then(Value::as_array)
        .ok_or("no channel tabs")?
        .iter()
        .filter_map(|tab| tab.get("tabRenderer"))
        .find(|tab| tab["selected"] == true)
        .ok_or("no selected tab")?;
    let url = selected
        .pointer("/endpoint/commandMetadata/webCommandMetadata/url")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // A channel without the tab answers with its home tab.
    if !url.ends_with(path(tab)) {
        return Ok(Listing::default());
    }
    listing(
        array(selected.pointer("/content/richGridRenderer/contents")),
        seen,
    )
}

pub(super) fn next(body: &str, seen: Timestamp) -> Result<Listing, String> {
    let response = json(body)?;
    let items = appended(&response)?.ok_or("missing continuation action")?;
    listing(items, seen)
}

/// The items that a continuation adds, or `None` when it has no action that adds any.
pub(super) fn appended(response: &Value) -> Result<Option<Vec<&Value>>, String> {
    let mut actions = array(response.get("onResponseReceivedActions"))
        .iter()
        .filter_map(|action| action.get("appendContinuationItemsAction"))
        .peekable();
    if actions.peek().is_none() {
        return Ok(None);
    }
    let mut items = Vec::new();
    for action in actions {
        items.extend(
            action
                .get("continuationItems")
                .and_then(Value::as_array)
                .ok_or("missing continuation items")?,
        );
    }
    Ok(Some(items))
}

pub(super) fn json(body: &str) -> Result<Value, String> {
    serde_json::from_str(body).map_err(|error| error.to_string())
}

fn listing<'a>(
    items: impl IntoIterator<Item = &'a Value>,
    seen: Timestamp,
) -> Result<Listing, String> {
    let mut listing = Listing::default();
    for item in items {
        let token = item
            .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
            .and_then(Value::as_str);
        if let Some(token) = token {
            listing.next = Some(Token(token.to_owned()));
            continue;
        }
        let Some(content) = item.pointer("/richItemRenderer/content") else {
            continue;
        };
        let observation = if let Some(lockup) = content.get("lockupViewModel") {
            video(lockup, seen)?.map(|video| Observation {
                marks: marks(lockup),
                ..video
            })
        } else if let Some(lockup) = content.get("shortsLockupViewModel") {
            Some(short(lockup, seen)?)
        } else {
            let kinds: Vec<_> = content
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys())
                .collect();
            return Err(format!("unsupported item {kinds:?}"));
        };
        listing.observations.extend(observation);
    }
    Ok(listing)
}

/// What a channel tab shows of a video. A badge marks one for members only, and one made with other
/// channels names them in a row above its views and date.
fn marks(lockup: &Value) -> Seen {
    let rows = array(lockup.pointer(
        "/metadata/lockupMetadataViewModel/metadata/contentMetadataViewModel/metadataRows",
    ));
    let badges = (rows.iter())
        .flat_map(|row| array(row.get("badges")))
        .filter_map(|badge| badge.get("badgeViewModel"));
    let texts = (rows.iter())
        .filter(|row| !array(row.get("metadataParts")).is_empty())
        .count();
    Seen {
        members: Some(badges.into_iter().any(|badge| {
            badge["badgeStyle"] == "BADGE_MEMBERS_ONLY" || badge["badgeText"] == "Members only"
        })),
        collaboration: Some(texts > 1),
        tab: None,
    }
}

/// Returns `None` for a lockup of something other than a video, such as a playlist.
pub(super) fn video(lockup: &Value, seen: Timestamp) -> Result<Option<Observation>, String> {
    if lockup["contentType"] != "LOCKUP_CONTENT_TYPE_VIDEO" {
        return Ok(None);
    }
    let id = non_empty_string(lockup, "/contentId")?;
    let metadata = &lockup["metadata"]["lockupMetadataViewModel"];
    let parts = array(metadata.pointer("/metadata/contentMetadataViewModel/metadataRows"))
        .iter()
        .flat_map(|row| array(row.get("metadataParts")))
        .filter_map(|part| part.pointer("/text/content").and_then(Value::as_str));
    let image = &lockup["contentImage"]["thumbnailViewModel"];
    let badges: Vec<&str> = array(image.get("overlays"))
        .iter()
        .flat_map(|overlay| array(overlay.pointer("/thumbnailBottomOverlayViewModel/badges")))
        .filter_map(|badge| {
            badge
                .pointer("/thumbnailBadgeViewModel/text")
                .and_then(Value::as_str)
        })
        .collect();
    let parts: Vec<&str> = parts.collect();
    let broadcast = if badges.contains(&"LIVE") {
        Some(Broadcast::Live)
    } else if badges.contains(&"Upcoming") {
        Some(Broadcast::Upcoming {
            scheduled: parts.iter().find_map(|text| scheduled(text)),
        })
    } else {
        None
    };
    Ok(Some(Observation {
        video: SourceId::youtube(id),
        title: string(metadata, "/title/content")?.to_owned(),
        original_title: false,
        description: None,
        published: parts.iter().find_map(|text| approximate(text, seen)),
        duration: badges.into_iter().filter_map(clock).next(),
        thumbnails: thumbnails(image),
        broadcast,
        marks: Seen {
            tab: streamed(&parts).then_some(Tab::Live),
            ..Seen::default()
        },
        seen,
    }))
}

fn short(lockup: &Value, seen: Timestamp) -> Result<Observation, String> {
    Ok(Observation {
        video: SourceId::youtube(non_empty_string(
            lockup,
            "/onTap/innertubeCommand/reelWatchEndpoint/videoId",
        )?),
        title: string(lockup, "/overlayMetadata/primaryText/content")?.to_owned(),
        original_title: false,
        description: None,
        published: None,
        duration: None,
        thumbnails: thumbnails(&lockup["thumbnailViewModel"]["thumbnailViewModel"]),
        broadcast: None,
        marks: Seen::default(),
        seen,
    })
}

pub(super) fn non_empty_string<'a>(value: &'a Value, pointer: &str) -> Result<&'a str, String> {
    let id = string(value, pointer)?;
    if id.trim().is_empty() {
        return Err(format!("empty {pointer}"));
    }
    Ok(id)
}

fn string<'a>(value: &'a Value, pointer: &str) -> Result<&'a str, String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("an item has no {pointer}"))
}

fn thumbnails(image: &Value) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    for source in array(image.pointer("/image/sources")) {
        if let Some(url) = source["url"].as_str().map(canonical_thumbnail)
            && !urls.contains(&url)
        {
            urls.push(url);
        }
    }
    urls
}

/// The date that `text`, such as `3 weeks ago`, showed at `seen`. `None` when it names none.
pub(in crate::youtube) fn approximate(text: &str, seen: Timestamp) -> Option<Published> {
    let (ago, unit) =
        ago(text).or_else(|| text.ends_with(" ago").then_some((0, TimeUnit::Unknown)))?;
    Some(Published::Approximate {
        ago,
        unit,
        observed: seen,
    })
}

/// Reads English relative text such as `3 weeks ago` or `Streamed 1 day ago`.
fn ago(text: &str) -> Option<(u32, TimeUnit)> {
    let words: Vec<_> = text.split_whitespace().collect();
    let [.., count, unit, "ago"] = words[..] else {
        return None;
    };
    let unit = match unit.strip_suffix('s').unwrap_or(unit) {
        "second" => TimeUnit::Second,
        "minute" => TimeUnit::Minute,
        "hour" => TimeUnit::Hour,
        "day" => TimeUnit::Day,
        "week" => TimeUnit::Week,
        "month" => TimeUnit::Month,
        "year" => TimeUnit::Year,
        _ => return None,
    };
    Some((count.parse().ok()?, unit))
}

/// Whether a date says `Streamed 1 day ago`, as that of a stream that ended does. One text can
/// hold the views before it.
pub(super) fn streamed(texts: &[&str]) -> bool {
    (texts.iter())
        .flat_map(|text| text.split(" • "))
        .any(|text| text.starts_with("Streamed ") && text.ends_with(" ago"))
}

/// Reads `Scheduled for 12/31/26, 6:30 AM` or `Premieres 12/31/26, 6:30 AM`, which requests ask for
/// in UTC.
fn scheduled(text: &str) -> Option<Timestamp> {
    let text = text.replace(['\u{202f}', '\u{a0}'], " ");
    let date = ["Scheduled for ", "Premieres "]
        .iter()
        .find_map(|said| text.strip_prefix(said))?;
    let time = ["%m/%d/%y, %I:%M %p", "%m/%d/%Y, %I:%M %p"]
        .iter()
        .find_map(|format| jiff::civil::DateTime::strptime(format, date).ok())?;
    jiff::tz::Offset::UTC.to_timestamp(time).ok()
}

/// Reads a length badge such as `4:05` or `1:02:03`.
fn clock(text: &str) -> Option<u32> {
    let parts: Vec<_> = text.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    parts.iter().try_fold(0, |total: u32, part| {
        let ok = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        ok.then(|| part.parse::<u32>().ok())
            .flatten()
            .and_then(|value| total.checked_mul(60)?.checked_add(value))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen() -> Timestamp {
        "2026-12-13T00:00:00Z".parse().unwrap()
    }

    #[test]
    fn reads_relative_dates_and_lengths() {
        for (label, count, unit) in [
            ("5 seconds ago", 5, TimeUnit::Second),
            ("12 minutes ago", 12, TimeUnit::Minute),
            ("Premiered 3 hours ago", 3, TimeUnit::Hour),
            ("2 days ago", 2, TimeUnit::Day),
            ("5 months ago", 5, TimeUnit::Month),
            ("2 years ago", 2, TimeUnit::Year),
        ] {
            assert_eq!(ago(label), Some((count, unit)));
        }
        assert_eq!(ago("3 weeks ago"), Some((3, TimeUnit::Week)));
        assert_eq!(ago("Streamed 1 day ago"), Some((1, TimeUnit::Day)));
        assert!(streamed(&["1.2K views", "Streamed 1 day ago"]));
        assert!(streamed(&["1.2K views • Streamed 1 day ago"]));
        assert!(!streamed(&["Streamed Songs", "Premiered 3 hours ago"]));
        assert_eq!(ago("1.2K views"), None);
        assert_eq!(ago("Scheduled for 12/24/26"), None);
        assert_eq!(ago("a while ago"), None);
        assert_eq!(clock("4:05"), Some(245));
        assert_eq!(clock("1:02:03"), Some(3723));
        assert_eq!(clock("LIVE"), None);
        assert_eq!(clock("SHORTS"), None);
        assert_eq!(clock("1:-2"), None);
        assert_eq!(clock("99999999:00:00"), None);
        assert_eq!(
            scheduled("Scheduled for 12/31/26, 6:30\u{202f}PM"),
            Some("2026-12-31T18:30:00Z".parse().unwrap())
        );
        assert_eq!(
            scheduled("Scheduled for 1/2/27, 12:05 AM"),
            Some("2027-01-02T00:05:00Z".parse().unwrap())
        );
        for text in [
            "Premieres 1/2/27, 12:05 AM",
            "Scheduled for 1/2/2027, 12:05\u{a0}AM",
        ] {
            assert_eq!(
                scheduled(text),
                Some("2027-01-02T00:05:00Z".parse().unwrap()),
                "{text}"
            );
        }
        assert_eq!(scheduled("Scheduled for tomorrow"), None);
        assert_eq!(scheduled("Premiered 1/2/27, 12:05 AM"), None);
    }

    #[test]
    fn a_page_names_the_largest_avatar_even_without_the_tab() {
        let mut page: Value =
            serde_json::from_str(include_str!("fixtures/no-live-tab.json")).unwrap();
        let body = page.to_string();
        assert_eq!(first(&body, Tab::Live, seen()).unwrap().avatar, None);
        page["metadata"]["channelMetadataRenderer"]["avatar"]["thumbnails"] = serde_json::json!([
            { "url": "https://yt3.googleusercontent.com/a=s88" },
            { "url": "https://yt3.googleusercontent.com/a=s900" },
        ]);
        let listing = first(&page.to_string(), Tab::Live, seen()).unwrap();
        assert_eq!(
            listing.avatar.as_deref(),
            Some("https://yt3.googleusercontent.com/a=s900")
        );
    }

    #[test]
    fn a_tab_marks_members_only_videos_and_collaborations() {
        let row = |text: &str| serde_json::json!({"metadataParts": [{"text": {"content": text}}]});
        let badge = serde_json::json!({"badges": [
            {"badgeViewModel": {"badgeText": "Members only", "badgeStyle": "BADGE_MEMBERS_ONLY"}}
        ]});
        let views = row("1.2K views");
        for (rows, members, collaboration) in [
            (vec![views.clone()], false, false),
            (vec![views.clone(), badge.clone()], true, false),
            (vec![row("Creator and 4 more"), views.clone()], false, true),
            (vec![row("Creator and 4 more"), views, badge], true, true),
        ] {
            let lockup = serde_json::json!({"metadata": {"lockupMetadataViewModel": {
                "metadata": {"contentMetadataViewModel": {"metadataRows": rows}}
            }}});
            let expected = Seen {
                members: Some(members),
                collaboration: Some(collaboration),
                tab: None,
            };
            assert_eq!(marks(&lockup), expected, "{lockup}");
        }
    }

    #[test]
    fn reads_a_videos_tab() {
        let listing = first(include_str!("fixtures/videos.json"), Tab::Videos, seen()).unwrap();
        let ids: Vec<_> = listing
            .observations
            .iter()
            .map(|o| o.video.id.as_str())
            .collect();
        assert_eq!(ids, ["vid-recent1", "vid-older2", "vid-older3"]);
        let first = &listing.observations[0];
        assert_eq!(first.title, "Recent & upcoming");
        assert_eq!(first.duration, Some(754));
        assert_eq!(
            first.published,
            Some(Published::Approximate {
                ago: 3,
                unit: TimeUnit::Day,
                observed: seen()
            })
        );
        assert_eq!(
            first.thumbnails,
            ["https://i.ytimg.com/vi/vid-recent1/hq720.jpg"]
        );
        // Uncertain dates stay unknown rather than guessed.
        assert_eq!(listing.observations[2].published, None);
        assert_eq!(
            listing.next.as_ref().map(Token::as_str),
            Some("videos-page-2")
        );
    }

    #[test]
    fn a_tab_skips_a_station_and_keeps_the_videos_around_it() {
        let mut page: Value = serde_json::from_str(include_str!("fixtures/videos.json")).unwrap();
        let ids = |page: &Value| -> Vec<_> {
            let listing = first(&page.to_string(), Tab::Videos, seen()).unwrap();
            assert!(listing.next.is_some());
            (listing.observations.into_iter())
                .map(|observation| observation.video.id)
                .collect()
        };
        assert_eq!(ids(&page), ["vid-recent1", "vid-older2", "vid-older3"]);
        let items = "/contents/twoColumnBrowseResultsRenderer/tabs/1/tabRenderer/content/\
                     richGridRenderer/contents";
        let video = (page.pointer_mut(items).unwrap().as_array_mut().unwrap())
            .iter_mut()
            .filter_map(|item| item.pointer_mut("/richItemRenderer/content/lockupViewModel"))
            .find(|lockup| lockup["contentId"] == "vid-older2")
            .unwrap();
        video["contentType"] = "LOCKUP_CONTENT_TYPE_STATION".into();
        assert_eq!(ids(&page), ["vid-recent1", "vid-older3"]);
    }

    #[test]
    fn reads_a_shorts_tab() {
        let listing = first(include_str!("fixtures/shorts.json"), Tab::Shorts, seen()).unwrap();
        let short = &listing.observations[0];
        assert_eq!(short.video, SourceId::youtube("vid-short1"));
        assert_eq!(short.title, "A short");
        assert_eq!(
            short.thumbnails,
            ["https://i.ytimg.com/vi/vid-short1/oardefault.jpg"]
        );
        assert!(listing.next.is_none());
    }

    #[test]
    fn a_missing_tab_lists_nothing() {
        let listing = first(include_str!("fixtures/no-live-tab.json"), Tab::Live, seen()).unwrap();
        assert!(listing.observations.is_empty());
        assert!(listing.next.is_none());
    }

    #[test]
    fn rejects_unknown_items_and_unexpected_responses() {
        let unknown = r#"{"onResponseReceivedActions": [{"appendContinuationItemsAction":
            {"continuationItems": [{"richItemRenderer": {"content": {"videoRenderer": {}}}}]}}]}"#;
        assert!(next(unknown, seen()).unwrap_err().contains("videoRenderer"));
        assert!(first("{}", Tab::Videos, seen()).is_err());
        assert!(first("<html>", Tab::Videos, seen()).is_err());
    }

    #[test]
    fn continuation_requires_an_explicit_list() {
        let empty = r#"{"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[]}}]}"#;
        assert!(next(empty, seen()).unwrap().observations.is_empty());
        for body in [
            "{}",
            r#"{"error":{}}"#,
            r#"{"onResponseReceivedActions":[]}"#,
        ] {
            assert!(next(body, seen()).is_err());
        }
    }

    #[test]
    fn empty_video_ids_are_invalid() {
        assert!(
            first(
                &include_str!("fixtures/videos.json").replace("vid-recent1", ""),
                Tab::Videos,
                seen()
            )
            .is_err()
        );
        assert!(
            first(
                &include_str!("fixtures/shorts.json").replace("vid-short1", ""),
                Tab::Shorts,
                seen()
            )
            .is_err()
        );
    }
}
