//! InnerTube browse responses for a playlist and its continuations.

use jiff::Timestamp;
use serde_json::Value;

use super::browse::{ago, array, json, non_empty_string, streamed, video};
use super::{Listing, Observation, Token, canonical_thumbnail};
use crate::archive::{Published, SourceId, Tab, TimeUnit};
use crate::index::Seen;

/// How many entries a full first page lists. A later page may list a few more.
pub(super) const PAGE: usize = 100;

/// Reads the first page, in the classic layout that nests `playlistVideoListRenderer` in the
/// item section or the lockup layout that lists videos in the section itself. A playlist that
/// YouTube shows only with an error alert, as to an account that is not a member, is absent.
/// The `continuationItemViewModel` beside the item section loads recommendations, not entries.
pub(super) fn first(body: &str, seen: Timestamp) -> Result<Listing, String> {
    let response = json(body)?;
    let contents = &response["contents"];
    let list = find("playlistVideoListRenderer", contents)
        .or_else(|| find("itemSectionRenderer", contents));
    let mut listing = match list {
        Some(list) => listing(array(list.get("contents")), seen)?,
        None => Listing::default(),
    };
    // The lockup layout may keep the continuation beside the item section.
    if listing.next.is_none()
        && let Some(token) = find("continuationItemRenderer", contents)
            .and_then(|continuation| find("continuationCommand", continuation))
            .and_then(|command| command["token"].as_str())
    {
        listing.next = Some(Token(token.to_owned()));
    }
    if listing.observations.is_empty() && listing.next.is_none() {
        let refused = array(response.get("alerts")).iter().any(|alert| {
            ["alertRenderer", "alertWithButtonRenderer"]
                .iter()
                .any(|kind| alert[kind]["type"] == "ERROR")
        });
        if refused {
            return Ok(Listing {
                absent: true,
                ..Listing::default()
            });
        }
        if list.is_none() {
            return Err("no playlist".into());
        }
    }
    listing.total = texts(&response["header"])
        .iter()
        .find_map(|text| count(text));
    Ok(listing)
}

/// Reads a continuation. A response with only its context is an empty page.
pub(super) fn next(body: &str, seen: Timestamp) -> Result<Listing, String> {
    let response = json(body)?;
    let actions: Vec<&Value> = array(response.get("onResponseReceivedActions"))
        .iter()
        .filter_map(|action| action.get("appendContinuationItemsAction"))
        .collect();
    if actions.is_empty() {
        let bare = response.as_object().is_some_and(|fields| {
            fields.contains_key("responseContext")
                && fields
                    .keys()
                    .all(|key| key == "responseContext" || key == "trackingParams")
        });
        return if bare {
            Ok(Listing::default())
        } else {
            Err("missing continuation action".into())
        };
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
    listing(items, seen)
}

pub(in crate::youtube) fn continuation(item: &Value) -> Result<Option<Token>, String> {
    let token = if let Some(renderer) = item.get("continuationItemRenderer") {
        find("continuationCommand", renderer).and_then(|command| command["token"].as_str())
    } else if let Some(model) = item.get("continuationItemViewModel") {
        model
            .pointer("/continuationCommand/innertubeCommand/continuationCommand/token")
            .and_then(Value::as_str)
    } else {
        return Ok(None);
    };
    Ok(Some(Token(
        token
            .filter(|s| !s.is_empty())
            .ok_or("a continuation has no token")?
            .to_owned(),
    )))
}

fn listing<'a>(
    items: impl IntoIterator<Item = &'a Value>,
    seen: Timestamp,
) -> Result<Listing, String> {
    let mut listing = Listing::default();
    for item in items {
        if let Some(token) = continuation(item)? {
            listing.next = Some(token);
        } else if let Some(video) = item.get("playlistVideoRenderer") {
            if untitled(video, "/videoId", "/title")? {
                listing.unavailable += 1;
            } else {
                listing.observations.push(observation(video, seen)?);
            }
        } else if let Some(lockup) = item.get("lockupViewModel") {
            if lockup["contentType"] == "LOCKUP_CONTENT_TYPE_VIDEO"
                && untitled(
                    lockup,
                    "/contentId",
                    "/metadata/lockupMetadataViewModel/title",
                )?
            {
                listing.unavailable += 1;
            } else {
                listing.observations.extend(video(lockup, seen)?);
            }
        } else {
            let kinds: Vec<_> = item
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys())
                .collect();
            return Err(format!("unsupported item {kinds:?}"));
        }
    }
    // A title that moved would otherwise make every entry unavailable and the listing silently
    // empty. Hidden by default, unavailable entries never fill a page alone.
    if listing.observations.is_empty() && listing.unavailable > 0 {
        return Err("no entry has a title".into());
    }
    Ok(listing)
}

/// Whether `entry` has no title, as YouTube lists a private or deleted video. Its ID must still be
/// there.
fn untitled(entry: &Value, id: &str, title: &str) -> Result<bool, String> {
    if entry.pointer(title).is_some() {
        return Ok(false);
    }
    non_empty_string(entry, id)?;
    Ok(true)
}

fn observation(video: &Value, seen: Timestamp) -> Result<Observation, String> {
    let id = non_empty_string(video, "/videoId")?;
    let title = texts(&video["title"])
        .into_iter()
        .next()
        .ok_or("an item has no title")?;
    let mut thumbnails: Vec<String> = Vec::new();
    for thumbnail in array(video.pointer("/thumbnail/thumbnails")) {
        if let Some(url) = thumbnail["url"].as_str().map(canonical_thumbnail)
            && !thumbnails.contains(&url)
        {
            thumbnails.push(url);
        }
    }
    let info: Vec<&str> = array(video.pointer("/videoInfo/runs"))
        .iter()
        .filter_map(|run| run["text"].as_str())
        .collect();
    Ok(Observation {
        video: SourceId::youtube(id),
        title,
        original_title: false,
        description: None,
        published: (info.iter())
            .filter_map(|text| {
                ago(text).or_else(|| text.ends_with(" ago").then_some((0, TimeUnit::Unknown)))
            })
            .next()
            .map(|(ago, unit)| Published::Approximate {
                ago,
                unit,
                observed: seen,
            }),
        duration: video["lengthSeconds"]
            .as_str()
            .and_then(|seconds| seconds.parse().ok()),
        thumbnails,
        broadcast: None,
        marks: Seen {
            tab: streamed(&info).then_some(Tab::Live),
            ..Seen::default()
        },
        seen,
    })
}

/// The first value under `key`, at any depth.
pub(in crate::youtube) fn find<'a>(key: &str, value: &'a Value) -> Option<&'a Value> {
    match value {
        Value::Object(fields) => fields
            .get(key)
            .or_else(|| fields.values().find_map(|child| find(key, child))),
        Value::Array(items) => items.iter().find_map(|child| find(key, child)),
        _ => None,
    }
}

/// Every text under `value`, a text's runs joined, in document order.
pub(in crate::youtube) fn texts(value: &Value) -> Vec<String> {
    let mut found = Vec::new();
    collect(value, &mut found);
    found
}

fn collect(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            if let Some(runs) = fields.get("runs").and_then(Value::as_array) {
                found.push(runs.iter().filter_map(|run| run["text"].as_str()).collect());
            } else if let Some(text) = fields.get("simpleText").and_then(Value::as_str) {
                found.push(text.to_owned());
            } else if let Some(text) = fields.get("content").and_then(Value::as_str) {
                found.push(text.to_owned());
            }
            fields.values().for_each(|child| collect(child, found));
        }
        Value::Array(items) => items.iter().for_each(|child| collect(child, found)),
        _ => {}
    }
}

/// Reads `1,234 videos`.
pub(in crate::youtube) fn count(text: &str) -> Option<usize> {
    let number = text
        .strip_suffix(" videos")
        .or_else(|| text.strip_suffix(" video"))?;
    number.replace(',', "").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen() -> Timestamp {
        "2026-12-13T00:00:00Z".parse().unwrap()
    }

    fn ids(listing: &Listing) -> Vec<&str> {
        listing
            .observations
            .iter()
            .map(|o| o.video.id.as_str())
            .collect()
    }

    #[test]
    fn reads_a_members_playlist_in_any_layout_and_its_continuation() {
        for (body, unavailable) in [
            (include_str!("fixtures/members.json"), 0),
            (include_str!("fixtures/members-lockup.json"), 0),
            (include_str!("fixtures/members-viewmodel.json"), 1),
        ] {
            let listing = first(body, seen()).unwrap();
            assert_eq!(ids(&listing), ["mem-recent1", "mem-older2"]);
            assert_eq!(listing.unavailable, unavailable);
            assert_eq!(listing.total, Some(1234));
            assert!(!listing.absent);
            assert_eq!(
                listing.next.as_ref().map(Token::as_str),
                Some("members-page-2")
            );
            let recent = &listing.observations[0];
            assert_eq!(recent.title, "Members & friends");
            assert_eq!(recent.duration, Some(754));
            assert_eq!(
                recent.published,
                Some(Published::Approximate {
                    ago: 2,
                    unit: TimeUnit::Week,
                    observed: seen()
                })
            );
            assert_eq!(
                recent.thumbnails,
                ["https://i.ytimg.com/vi/mem-recent1/hqdefault.jpg"]
            );
            assert_eq!(recent.broadcast, None);
            assert_eq!(recent.marks.tab, None);
            assert_eq!(listing.observations[1].published, None);
        }

        let page = next(include_str!("fixtures/members-2.json"), seen()).unwrap();
        assert_eq!(ids(&page), ["mem-oldest3"]);
        assert_eq!(page.observations[0].marks.tab, Some(Tab::Live));
        assert!(page.next.is_none());

        let page = next(include_str!("fixtures/members-viewmodel-2.json"), seen()).unwrap();
        assert_eq!(ids(&page), ["mem-oldest3"]);
        assert_eq!(page.unavailable, 1);
        assert_eq!(
            page.next.as_ref().map(Token::as_str),
            Some("members-page-3")
        );
        assert_eq!(page.observations[0].title, "The first members video");
        assert_eq!(page.observations[0].marks.tab, Some(Tab::Live));
    }

    #[test]
    fn an_entry_without_a_title_is_unavailable_and_still_needs_its_id() {
        let classic = include_str!("fixtures/members.json")
            .replace(r#""title": {"simpleText": "Older members stream"},"#, "");
        let listing = first(&classic, seen()).unwrap();
        assert_eq!(ids(&listing), ["mem-recent1"]);
        assert_eq!(listing.unavailable, 1);
        assert!(first(&classic.replace("mem-older2", ""), seen()).is_err());
        let lockup = include_str!("fixtures/members-viewmodel-2.json");
        assert!(next(&lockup.replace("mem-gone2", ""), seen()).is_err());
        // A page where no entry has a title means the title moved.
        let moved = lockup.replace(r#""title": {"content""#, r#""headline": {"content""#);
        assert_eq!(next(&moved, seen()).unwrap_err(), "no entry has a title");
    }

    #[test]
    fn the_continuation_beside_a_view_model_list_loads_recommendations_and_is_not_followed() {
        let body = include_str!("fixtures/members-viewmodel.json");
        let mut short: Value = serde_json::from_str(body).unwrap();
        let sections = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents";
        let items = short
            .pointer_mut(&format!("{sections}/0/itemSectionRenderer/contents"))
            .and_then(Value::as_array_mut)
            .unwrap();
        assert!(
            items
                .pop()
                .unwrap()
                .get("continuationItemViewModel")
                .is_some()
        );
        let listing = first(&short.to_string(), seen()).unwrap();
        assert_eq!(ids(&listing), ["mem-recent1", "mem-older2"]);
        assert!(listing.next.is_none());
        assert!(
            short
                .pointer(&format!("{sections}/1/continuationItemViewModel"))
                .is_some()
        );

        let mut gone: Value = serde_json::from_str(body).unwrap();
        let items = gone
            .pointer_mut(&format!("{sections}/0/itemSectionRenderer/contents"))
            .and_then(Value::as_array_mut)
            .unwrap();
        items.retain(|item| item.to_string().contains("mem-gone1"));
        let refused = gone.to_string().replacen(
            '{',
            r#"{"alerts": [{"alertRenderer": {"type": "ERROR"}}], "#,
            1,
        );
        assert_eq!(first(&refused, seen()).unwrap_err(), "no entry has a title");

        let tokenless = body.replace(r#""token": "members-page-2", "#, "");
        assert_eq!(
            first(&tokenless, seen()).unwrap_err(),
            "a continuation has no token"
        );
    }

    #[test]
    fn a_playlist_shown_only_with_an_error_alert_is_absent_and_anything_else_unexpected_fails() {
        let lockup = include_str!("fixtures/members-lockup.json");
        let section = serde_json::json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs":
            [{"tabRenderer": {"content": {"sectionListRenderer": {"contents":
            [{"itemSectionRenderer": {"contents": []}}]}}}}]}}})
        .to_string();
        let section = section.as_str();
        for refused in [
            r#"{"alerts": [{"alertRenderer": {"type": "ERROR",
                "text": {"runs": [{"text": "This playlist does not exist."}]}}}]}"#
                .to_owned(),
            r#"{"alerts": [{"alertWithButtonRenderer": {"type": "ERROR",
                "text": {"simpleText": "This playlist type is unviewable."}}}]}"#
                .to_owned(),
            section.replacen(
                '{',
                r#"{"alerts": [{"alertRenderer": {"type": "ERROR"}}], "#,
                1,
            ),
        ] {
            let listing = first(&refused, seen()).unwrap();
            assert!(listing.absent, "{refused}");
            assert!(listing.observations.is_empty() && listing.next.is_none());
        }
        let beside = section.replace(
            r#"{"itemSectionRenderer""#,
            r#"{"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand":
                {"token": "members-page-2"}}}}, {"itemSectionRenderer""#,
        );
        let listing = first(&beside, seen()).unwrap();
        assert_eq!(
            listing.next.as_ref().map(Token::as_str),
            Some("members-page-2")
        );
        let empty = first(section, seen()).unwrap();
        assert!(!empty.absent && empty.observations.is_empty());
        for body in [
            "{}",
            "<html>",
            r#"{"alerts": [{"alertRenderer": {"type": "INFO"}}]}"#,
            r#"{"alerts": [{"alertWithButtonRenderer": {"type": "INFO"}}]}"#,
        ] {
            assert!(first(body, seen()).is_err(), "{body}");
        }
        for (body, kind) in [
            (
                include_str!("fixtures/members.json"),
                "\"playlistVideoRenderer\"",
            ),
            (lockup, "\"lockupViewModel\""),
            (
                include_str!("fixtures/members-viewmodel.json"),
                "\"lockupViewModel\"",
            ),
        ] {
            let unknown = body.replace(kind, "\"gridVideoRenderer\"");
            assert!(
                first(&unknown, seen())
                    .unwrap_err()
                    .contains("gridVideoRenderer")
            );
            assert!(first(&body.replace("mem-recent1", ""), seen()).is_err());
        }
    }

    #[test]
    fn a_continuation_needs_its_action_or_nothing_but_context() {
        let bare = r#"{"responseContext": {}, "trackingParams": "x"}"#;
        assert!(next(bare, seen()).unwrap().observations.is_empty());
        for body in [
            "{}",
            r#"{"error": {}}"#,
            r#"{"responseContext": {}, "alerts": []}"#,
        ] {
            assert!(next(body, seen()).is_err(), "{body}");
        }
    }

    #[test]
    fn reads_video_counts() {
        assert_eq!(count("1,234 videos"), Some(1234));
        assert_eq!(count("1 video"), Some(1));
        assert_eq!(count("No videos"), None);
        assert_eq!(count("12 views"), None);
    }
}
