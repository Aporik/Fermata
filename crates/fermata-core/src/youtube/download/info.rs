//! Keeps the IP address that saved an item out of its info.json.
//!
//! yt-dlp writes the signed URLs of every format and caption into info.json. They expire within
//! hours, and YouTube puts the requesting IP address in them.

use std::net::IpAddr;

use jiff::{SignedDuration, Timestamp};
use serde_json::{Map, Value};

use crate::transcripts::original::primary;

/// Fields that hold a format's or caption's signed media URLs.
const MEDIA_URLS: [&str; 4] = ["url", "manifest_url", "fragment_base_url", "fragments"];
/// Fields whose objects are formats. The top level is one too, after yt-dlp picks a single format.
const FORMATS: [&str; 3] = ["formats", "requested_formats", "requested_downloads"];
/// Fields that map a language to captions.
const CAPTIONS: [&str; 3] = ["subtitles", "automatic_captions", "requested_subtitles"];
/// Query parameters of a signed URL.
const SIGNED: [&str; 4] = ["?ip=", "&ip=", "?expire=", "&expire="];

/// yt-dlp's key for the automatic captions in the spoken language, `<lang>-orig`. A bare
/// language key can be a machine translation even when it names the spoken language, and every
/// other key is one. A dubbed broadcast has one such key per dub, so `language` decides. Refuses a
/// key that `--sub-langs`, a comma-separated list of regexes in which a leading `-` excludes,
/// would read as more than the key, and a track whose URL asks for a translation.
pub(super) fn original(info: &[u8]) -> Option<String> {
    let info = serde_json::from_slice::<Value>(info).ok()?;
    let tracks = info.get("automatic_captions")?.as_object()?;
    let originals = tracks.iter().filter_map(|(key, formats)| {
        let language = key.strip_suffix("-orig")?;
        let plain = key.len() <= 40
            && language.split('-').all(|part| {
                !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
            });
        let formats = formats.as_array()?;
        let untranslated = formats.iter().all(|format| {
            format["url"]
                .as_str()
                .is_some_and(|url| !url.split(['?', '&']).any(|part| part.starts_with("tlang=")))
        });
        (plain && !formats.is_empty() && untranslated).then_some((language, key))
    });
    let originals: Vec<_> = originals.collect();
    let spoken = info["language"].as_str().and_then(primary);
    let matching = spoken.and_then(|spoken| {
        (originals.iter()).find(|(language, _)| primary(language).as_ref() == Some(&spoken))
    });
    matching
        .or(originals.first())
        .map(|(_, key)| (*key).clone())
}

/// Whether yt-dlp found a chat replay, which it lists as the `live_chat` subtitles even when the
/// save leaves them out.
pub(super) fn lists_chat(info: &[u8]) -> bool {
    serde_json::from_slice::<Value>(info).is_ok_and(|info| {
        info.pointer("/subtitles/live_chat")
            .and_then(Value::as_array)
            .is_some_and(|formats| !formats.is_empty())
    })
}

/// A broadcast's actual start, which yt-dlp gives as `release_timestamp` once a stream went live.
pub(super) fn started(info: &[u8]) -> Option<Timestamp> {
    let info = serde_json::from_slice::<Value>(info).ok()?;
    let aired = matches!(
        info.get("live_status").and_then(Value::as_str),
        Some("is_live" | "was_live" | "post_live")
    );
    let seconds = info.get("release_timestamp").and_then(Value::as_f64)?;
    let since = SignedDuration::try_from_secs_f64(seconds).ok()?;
    aired
        .then(|| Timestamp::from_duration(since).ok())
        .flatten()
}

/// Removes [`MEDIA_URLS`] from the top level, each format, and each caption, then any other string
/// that holds an `ip` or `expire` parameter or an address found in one. Returns `None` when `info`
/// is not a JSON object.
pub(super) fn scrub(info: &[u8]) -> Option<Vec<u8>> {
    let Ok(Value::Object(mut info)) = serde_json::from_slice(info) else {
        return None;
    };
    let mut addresses = Vec::new();
    info.values()
        .for_each(|value| collect_addresses(value, &mut addresses));

    remove_media_urls(&mut info);
    for key in FORMATS {
        if let Some(Value::Array(formats)) = info.get_mut(key) {
            formats.iter_mut().for_each(remove_media_urls_in);
        }
    }
    for key in CAPTIONS {
        if let Some(Value::Object(languages)) = info.get_mut(key) {
            for captions in languages.values_mut() {
                match captions {
                    Value::Array(captions) => captions.iter_mut().for_each(remove_media_urls_in),
                    captions => remove_media_urls_in(captions),
                }
            }
        }
    }
    info.retain(|_, value| keep(value, &addresses));
    serde_json::to_vec(&info).ok()
}

fn remove_media_urls(object: &mut Map<String, Value>) {
    object.retain(|key, _| !MEDIA_URLS.contains(&key.as_str()));
}

fn remove_media_urls_in(value: &mut Value) {
    if let Value::Object(object) = value {
        remove_media_urls(object);
    }
}

/// Removes every string inside `value` that leaks, and says whether to keep `value` itself.
fn keep(value: &mut Value, addresses: &[String]) -> bool {
    match value {
        Value::String(text) => !leaks(text, addresses),
        Value::Array(items) => {
            items.retain_mut(|item| keep(item, addresses));
            true
        }
        Value::Object(fields) => {
            fields.retain(|_, field| keep(field, addresses));
            true
        }
        _ => true,
    }
}

fn leaks(text: &str, addresses: &[String]) -> bool {
    SIGNED.iter().any(|parameter| text.contains(parameter))
        || addresses
            .iter()
            .any(|address| contains_address(text, address))
}

/// Whether `text` holds `address` and not a longer number around it. A port or a full stop may
/// follow it.
fn contains_address(text: &str, address: &str) -> bool {
    text.match_indices(address).any(|(start, _)| {
        let after = &text[start + address.len()..];
        let longer = after.starts_with(|c: char| c.is_ascii_alphanumeric())
            || after
                .strip_prefix('.')
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        !text[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '.') && !longer
    })
}

/// Adds every address in an `ip` parameter of `value`'s strings, in query or path form, except
/// an unspecified one. An IPv6 address is added both as written and with `%3A` decoded.
fn collect_addresses(value: &Value, addresses: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            for (marker, end) in [("?ip=", '&'), ("&ip=", '&'), ("/ip/", '/')] {
                for (start, _) in text.match_indices(marker) {
                    let rest = &text[start + marker.len()..];
                    let written = &rest[..rest.find([end, '#', '?']).unwrap_or(rest.len())];
                    let decoded = written.replace("%3A", ":").replace("%3a", ":");
                    if !decoded
                        .parse::<IpAddr>()
                        .is_ok_and(|address| !address.is_unspecified())
                    {
                        continue;
                    }
                    for address in [written.to_owned(), decoded] {
                        if !addresses.contains(&address) {
                            addresses.push(address);
                        }
                    }
                }
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|item| collect_addresses(item, addresses)),
        Value::Object(fields) => fields
            .values()
            .for_each(|field| collect_addresses(field, addresses)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::scrub;

    // 203.0.113.0/24 and 2001:db8::/32 are reserved for documentation.
    const VIDEO: &str = "https://rr1---sn-example.googlevideo.com/videoplayback?expire=1700003600&ip=203.0.113.7&sig=AB";
    const MANIFEST: &str = "https://manifest.googlevideo.com/api/manifest/hls_variant/expire/1700003600/ip/203.0.113.7/id/1";
    const CAPTION: &str =
        "https://www.youtube.com/api/timedtext?v=aaaaaaaaaaa&ip=0.0.0.0&expire=1700003600&sig=CD";
    const THUMBNAIL: &str = "https://i.ytimg.com/vi/aaaaaaaaaaa/maxresdefault.webp";
    const STORYBOARD: &str =
        "https://i.ytimg.com/sb/aaaaaaaaaaa/storyboard3_L0/default.jpg?sigh=rs";

    fn scrubbed(info: &Value) -> Value {
        serde_json::from_slice(&scrub(&serde_json::to_vec(info).unwrap()).unwrap()).unwrap()
    }

    #[test]
    fn signed_media_urls_and_the_requesting_address_are_removed() {
        let format = json!({
            "format_id": "137", "protocol": "https", "url": VIDEO, "manifest_url": MANIFEST,
            "fragment_base_url": VIDEO, "fragments": [{"path": "sq/1", "duration": 5.0}],
        });
        let info = json!({
            "id": "aaaaaaaaaaa",
            "title": "Title",
            "description": "Saved from 203.0.113.7",
            "url": VIDEO,
            "manifest_url": MANIFEST,
            "webpage_url": "https://www.youtube.com/watch?v=aaaaaaaaaaa",
            "original_url": "https://www.youtube.com/watch?v=aaaaaaaaaaa",
            "channel_url": "https://www.youtube.com/channel/UC-creator",
            "uploader_url": "https://www.youtube.com/@creator",
            "thumbnail": THUMBNAIL,
            "thumbnails": [{"url": THUMBNAIL, "id": "45"}],
            "formats": [format.clone(), {"format_id": "sb3", "url": STORYBOARD, "fragments": [{"url": STORYBOARD}]}],
            "requested_formats": [format.clone()],
            "requested_downloads": [format],
            "subtitles": {"en": [{"ext": "srv3", "url": CAPTION, "name": "English"}]},
            "automatic_captions": {"en": [{"ext": "vtt", "url": MANIFEST, "protocol": "m3u8_native"}]},
            "requested_subtitles": {"en": {"ext": "srv3", "url": CAPTION}},
            "http_headers": {"Referer": "https://example.com/?ip=2001%3Adb8%3A%3A1"},
            "tags": ["kept", "a copy of 2001:db8::1"],
            "_version": {"version": "2026.12.12"},
        });
        let stripped = json!({"format_id": "137", "protocol": "https"});
        assert_eq!(
            scrubbed(&info),
            json!({
                "id": "aaaaaaaaaaa",
                "title": "Title",
                "webpage_url": "https://www.youtube.com/watch?v=aaaaaaaaaaa",
                "original_url": "https://www.youtube.com/watch?v=aaaaaaaaaaa",
                "channel_url": "https://www.youtube.com/channel/UC-creator",
                "uploader_url": "https://www.youtube.com/@creator",
                "thumbnail": THUMBNAIL,
                "thumbnails": [{"url": THUMBNAIL, "id": "45"}],
                "formats": [stripped, {"format_id": "sb3"}],
                "requested_formats": [stripped],
                "requested_downloads": [stripped],
                "subtitles": {"en": [{"ext": "srv3", "name": "English"}]},
                "automatic_captions": {"en": [{"ext": "vtt", "protocol": "m3u8_native"}]},
                "requested_subtitles": {"en": {"ext": "srv3"}},
                "http_headers": {},
                "tags": ["kept"],
                "_version": {"version": "2026.12.12"},
            })
        );
    }

    #[test]
    fn an_address_followed_by_a_port_or_full_stop_is_removed() {
        for leak in [
            "Saved from 203.0.113.7.",
            "Proxy at 203.0.113.7:8080",
            "http://203.0.113.7/a",
        ] {
            let info = json!({"url": VIDEO, "description": leak});
            assert_eq!(scrubbed(&info), json!({}), "{leak}");
        }
    }

    #[test]
    fn floats_keep_their_value() {
        let info = br#"{"fps": 0.9452706955539223, "value": 0.38120423768821243}"#;
        assert_eq!(
            scrub(info).as_deref(),
            Some(&br#"{"fps":0.9452706955539223,"value":0.38120423768821243}"#[..])
        );
    }

    #[test]
    fn an_unspecified_address_and_similar_numbers_stay() {
        let description = "Listen on 0.0.0.0, not 203.0.113.70, 203.0.113.7.5 or 1203.0.113.7. \
                           See https://example.com/ip/lookup for a lookup.";
        let info = json!({
            "url": VIDEO,
            "subtitles": {"en": [{"url": CAPTION}]},
            "description": description,
        });
        assert_eq!(
            scrubbed(&info),
            json!({"subtitles": {"en": [{}]}, "description": description})
        );
    }

    #[test]
    fn fields_keep_their_order_and_a_non_object_is_refused() {
        let scrubbed = scrub(br#"{"title": "T", "url": "x", "id": "a", "duration": 1.5}"#);
        assert_eq!(
            scrubbed.as_deref(),
            Some(&br#"{"title":"T","id":"a","duration":1.5}"#[..])
        );
        assert_eq!(scrub(b"[]"), None);
        assert_eq!(scrub(b"not json"), None);
    }

    #[test]
    fn a_start_comes_only_from_a_stream_that_went_live() {
        let started = |live_status: &str| {
            let info =
                json!({"live_status": live_status, "timestamp": 10, "release_timestamp": 20});
            super::started(&serde_json::to_vec(&info).unwrap())
        };
        let at = Some(jiff::Timestamp::from_second(20).unwrap());
        assert_eq!(started("was_live"), at);
        assert_eq!(started("post_live"), at);
        assert_eq!(started("is_live"), at);
        let fraction = br#"{"live_status":"is_live","release_timestamp":20.0}"#;
        assert_eq!(super::started(fraction), at);
        // An upload has no start, and an upcoming stream only its schedule.
        assert_eq!(started("not_live"), None);
        assert_eq!(started("is_upcoming"), None);
        assert_eq!(super::started(br#"{"live_status":"was_live"}"#), None);
        assert_eq!(super::started(b"not json"), None);
    }
}
