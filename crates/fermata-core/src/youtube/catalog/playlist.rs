//! InnerTube browse responses for a playlist and its continuations.

use jiff::Timestamp;
use serde_json::Value;

use super::browse::{ago, array, json, non_empty_string};
use super::{Listing, Observation, Token, canonical_thumbnail};
use crate::archive::{Published, SourceId, TimeUnit};

/// The most videos one playlist page lists.
pub(super) const PAGE: usize = 100;

/// Reads the first page. A playlist that YouTube shows only as an error, as for an account that
/// cannot see it, lists nothing.
pub(super) fn first(body: &str, seen: Timestamp) -> Result<Listing, String> {
    let response = json(body)?;
    let Some(list) = find("playlistVideoListRenderer", &response["contents"]) else {
        let refused = array(response.get("alerts")).iter().any(|alert| {
            alert.pointer("/alertRenderer/type").and_then(Value::as_str) == Some("ERROR")
        });
        return if refused {
            Ok(Listing::default())
        } else {
            Err("no playlist".into())
        };
    };
    let mut listing = listing(array(list.get("contents")), seen)?;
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
    fn reads_a_members_playlist_and_its_continuation() {
        let listing = first(include_str!("fixtures/members.json"), seen()).unwrap();
        assert_eq!(ids(&listing), ["mem-recent1", "mem-older2"]);
        assert_eq!(listing.total, Some(1234));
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

        let page = next(include_str!("fixtures/members-2.json"), seen()).unwrap();
        assert_eq!(ids(&page), ["mem-oldest3"]);
        assert!(page.next.is_none());
    }

    #[test]
    fn a_refused_playlist_lists_nothing_and_anything_else_unexpected_fails() {
        let refused = r#"{"alerts": [{"alertRenderer": {"type": "ERROR",
            "text": {"runs": [{"text": "This playlist does not exist."}]}}}]}"#;
        let listing = first(refused, seen()).unwrap();
        assert!(listing.observations.is_empty() && listing.next.is_none());
        for body in [
            "{}",
            "<html>",
            r#"{"alerts": [{"alertRenderer": {"type": "INFO"}}]}"#,
        ] {
            assert!(first(body, seen()).is_err(), "{body}");
        }
        let unknown = include_str!("fixtures/members.json")
            .replace("\"playlistVideoRenderer\"", "\"lockupViewModel\"");
        assert!(
            first(&unknown, seen())
                .unwrap_err()
                .contains("lockupViewModel")
        );
        assert!(
            first(
                &include_str!("fixtures/members.json").replace("mem-recent1", ""),
                seen()
            )
            .is_err()
        );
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
