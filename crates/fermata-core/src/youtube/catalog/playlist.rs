//! InnerTube browse responses for a playlist and its continuations.

use jiff::Timestamp;
use serde_json::Value;

use super::browse::{ago, array, json, non_empty_string, video};
use super::{Listing, Observation, Token, canonical_thumbnail};
use crate::archive::{Published, SourceId, TimeUnit};

/// The most videos one playlist page lists.
pub(super) const PAGE: usize = 100;

/// Reads the first page, in the classic layout that nests `playlistVideoListRenderer` in the
/// item section or the lockup layout that lists videos in the section itself. A playlist that
/// YouTube shows only with an error alert, as to an account that is not a member, is absent.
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

fn listing<'a>(
    items: impl IntoIterator<Item = &'a Value>,
    seen: Timestamp,
) -> Result<Listing, String> {
    let mut listing = Listing::default();
    for item in items {
        if let Some(continuation) = item.get("continuationItemRenderer") {
            let token = find("continuationCommand", continuation)
                .and_then(|command| command["token"].as_str())
                .ok_or("a continuation has no token")?;
            listing.next = Some(Token(token.to_owned()));
        } else if let Some(video) = item.get("playlistVideoRenderer") {
            listing.observations.push(observation(video, seen)?);
        } else if let Some(lockup) = item.get("lockupViewModel") {
            listing.observations.extend(video(lockup, seen)?);
        } else {
            let kinds: Vec<_> = item
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys())
                .collect();
            return Err(format!("unsupported item {kinds:?}"));
        }
    }
    Ok(listing)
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
    Ok(Observation {
        video: SourceId::youtube(id),
        title,
        description: None,
        published: array(video.pointer("/videoInfo/runs"))
            .iter()
            .filter_map(|run| run["text"].as_str())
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
        seen,
    })
}

/// The first value under `key`, at any depth.
fn find<'a>(key: &str, value: &'a Value) -> Option<&'a Value> {
    match value {
        Value::Object(fields) => fields
            .get(key)
            .or_else(|| fields.values().find_map(|child| find(key, child))),
        Value::Array(items) => items.iter().find_map(|child| find(key, child)),
        _ => None,
    }
}

/// Every text under `value`, a text's runs joined, in document order.
fn texts(value: &Value) -> Vec<String> {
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
fn count(text: &str) -> Option<usize> {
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
    fn reads_a_members_playlist_in_either_layout_and_its_continuation() {
        for body in [
            include_str!("fixtures/members.json"),
            include_str!("fixtures/members-lockup.json"),
        ] {
            let listing = first(body, seen()).unwrap();
            assert_eq!(ids(&listing), ["mem-recent1", "mem-older2"]);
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
            assert_eq!(listing.observations[1].published, None);
        }

        let page = next(include_str!("fixtures/members-2.json"), seen()).unwrap();
        assert_eq!(ids(&page), ["mem-oldest3"]);
        assert!(page.next.is_none());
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
