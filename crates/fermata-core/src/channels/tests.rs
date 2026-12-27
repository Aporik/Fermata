mod removal;

use super::*;
use crate::archive::{Tab, TimeUnit};
use crate::youtube::catalog::{Request, Scan, Transport, TransportError};
use serde_json::json;

const ID: &str = "UC0123456789abcdefghij_-";

#[test]
fn normalizes_channel_routes_only() {
    for input in [ID, &format!("music.youtube.com/channel/{ID}/videos?view=0")] {
        assert_eq!(
            parse_channel_input(input).unwrap(),
            ChannelInput::Id(ID.into())
        );
    }
    for (input, path) in [
        (" @creator ", "@creator"),
        ("@별빛작업실", "@별빛작업실"),
        ("@ほしのこうぼう", "@ほしのこうぼう"),
        ("https://m.youtube.com/@creator/shorts", "@creator"),
        ("http://www.youtube.com/c/Creator/featured", "c/Creator"),
        ("youtube.com/user/Creator/live", "user/Creator"),
    ] {
        assert_eq!(
            parse_channel_input(input).unwrap(),
            ChannelInput::Url(format!("https://www.youtube.com/{path}"))
        );
    }
    for input in [
        "",
        "@",
        "UC123",
        "youtube.com/channel/UCinvalid",
        "youtu.be/123",
        "youtube.com.evil/@handle",
        "youtube.com/watch?v=1",
        "youtube.com/shorts/123",
        "youtube.com/live/123",
        "youtube.com/playlist?list=1",
        "youtube.com/@name/other",
    ] {
        assert!(parse_channel_input(input).is_err(), "{input}");
    }
}

struct Responses(Vec<String>);
impl LookupTransport for Responses {
    fn send(&mut self, request: &LookupRequest) -> Result<String, LookupError> {
        match request {
            LookupRequest::ResolveUrl { url } => {
                assert_eq!(url, "https://www.youtube.com/@creator")
            }
            LookupRequest::ChannelMetadata { channel_id } => assert_eq!(channel_id, ID),
            LookupRequest::Search { .. } => panic!("an address needs no search"),
        }
        Ok(self.0.remove(0))
    }
}

#[test]
fn lookup_requires_a_channel_endpoint_and_matching_metadata() {
    let endpoint=json!({"endpoint":{"commandMetadata":{"webCommandMetadata":{"webPageType":"WEB_PAGE_TYPE_CHANNEL"}},"browseEndpoint":{"browseId":ID}}}).to_string();
    let metadata=json!({"metadata":{"channelMetadataRenderer":{"title":"Creator","externalId":ID,"vanityChannelUrl":"http://www.youtube.com/@creator","avatar":{"thumbnails":[{"url":"small"},{"url":"large"}]}}},"header":{"pageHeaderRenderer":{"content":{"pageHeaderViewModel":{"metadata":{"contentMetadataViewModel":{"metadataRows":[{"metadataParts":[{"text":{"content":"@creator"}}]},{"metadataParts":[{"text":{"content":"1.25K subscribers"}},{"text":{"content":"638 videos"}}]}]}}}}}}}).to_string();
    let result = find_channels(
        "@creator",
        &mut Responses(vec![endpoint.clone(), metadata.clone()]),
    )
    .unwrap();
    assert_eq!(
        result,
        [ResolvedChannel {
            source: SourceId::youtube(ID),
            name: "Creator".into(),
            handle: Some("@creator".into()),
            avatar_url: Some("large".into()),
            subscribers: Some(1250),
        }]
    );
    assert_eq!(
        find_channels(
            "@creator",
            &mut Responses(vec![endpoint.replace("CHANNEL", "WATCH")])
        )
        .unwrap(),
        []
    );
    let body = endpoint.replace(ID, "bad");
    assert!(find_channels("@creator", &mut Responses(vec![body])).is_err());
    for body in [
        "{}".into(),
        metadata.replace(ID, "other"),
        metadata.replace("Creator", " "),
    ] {
        assert!(matches!(
            find_channels(ID, &mut Responses(vec![body])),
            Err(LookupError::InvalidResponse)
        ));
    }
    assert_eq!(
        find_channels(ID, &mut Responses(vec![r#"{"error":{"code":404}}"#.into()])).unwrap(),
        []
    );
    for input in ["", "youtube.com/watch?v=1", "https://example.com", "@"] {
        assert!(
            matches!(
                find_channels(input, &mut Responses(vec![])),
                Err(LookupError::InvalidInput)
            ),
            "{input}"
        );
    }
}

/// Answers a search, with `None` for a failed one.
struct Searches {
    all: Option<String>,
    channels: Option<String>,
}
impl LookupTransport for Searches {
    fn send(&mut self, request: &LookupRequest) -> Result<String, LookupError> {
        let LookupRequest::Search {
            query,
            channels_only,
        } = request
        else {
            panic!("a name needs no lookup of an address")
        };
        assert_eq!(query, "Night Studio");
        let answer = if *channels_only {
            &self.channels
        } else {
            &self.all
        };
        answer.clone().ok_or(LookupError::InvalidResponse)
    }
}

#[test]
fn a_name_finds_channels_with_the_best_fit_first() {
    let id = |letter: &str| format!("UC{}", letter.repeat(22));
    let channel = |letter: &str, title: &str| {
        json!({"channelRenderer":{
            "channelId":id(letter),
            "title":{"simpleText":title},
            "subscriberCountText":{"simpleText":format!("@night{letter}")},
            "videoCountText":{"simpleText":"983K subscribers"},
            "thumbnail":{"thumbnails":[{"url":"//yt3.ggpht.com/small"},{"url":"//yt3.ggpht.com/large"}]},
        }})
    };
    let page = |channels: &[serde_json::Value]| {
        json!({"contents":{"twoColumnSearchResultsRenderer":{"primaryContents":{"sectionListRenderer":{
            "contents":[{"itemSectionRenderer":{"contents":channels}}]
        }}}}})
        .to_string()
    };
    let all = page(&[
        json!({"videoRenderer":{"videoId":"vid"}}),
        channel("c", "Night Studio"),
    ]);
    let mut listed = vec![
        channel("a", "Night"),
        channel("c", "Night Studio"),
        json!({"channelRenderer":{"channelId":"bad","title":{"simpleText":"Bad"}}}),
        json!({"channelRenderer":{"channelId":id("b"),"title":{"runs":[{"text":"Studio"}]}}}),
    ];
    let names = |all: Option<String>, channels: Option<String>| {
        find_channels(" Night Studio ", &mut Searches { all, channels }).map(|found| {
            found
                .into_iter()
                .map(|channel| channel.name)
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        names(Some(all.clone()), Some(page(&listed))).unwrap(),
        ["Night Studio", "Night", "Studio"]
    );
    assert_eq!(
        names(None, Some(page(&listed))).unwrap(),
        ["Night", "Night Studio", "Studio"]
    );
    assert_eq!(names(Some(page(&[])), Some(page(&[]))).unwrap(), [""; 0]);
    assert!(names(Some(all), None).is_err());
    assert!(names(None, Some("{}".into())).is_err());
    listed.extend(["d", "e", "f", "g", "h", "i", "j", "k"].map(|letter| channel(letter, letter)));
    assert_eq!(names(None, Some(page(&listed))).unwrap().len(), 10);

    let mut transport = Searches {
        all: None,
        channels: Some(page(&listed[..1])),
    };
    assert_eq!(
        find_channels("Night Studio", &mut transport).unwrap(),
        [ResolvedChannel {
            source: SourceId::youtube(id("a")),
            name: "Night".into(),
            handle: Some("@nighta".into()),
            avatar_url: Some("https://yt3.ggpht.com/large".into()),
            subscribers: Some(983_000),
        }]
    );
}

struct Listings(usize);
impl Transport for Listings {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        self.0 += 1;
        let body = match request {
            Request::Rss { .. } => include_str!("../youtube/catalog/fixtures/feed.xml"),
            Request::BrowseFirst {
                tab: Tab::Videos, ..
            } => include_str!("../youtube/catalog/fixtures/videos.json"),
            Request::BrowseFirst {
                tab: Tab::Shorts, ..
            } => include_str!("../youtube/catalog/fixtures/shorts.json"),
            Request::BrowseFirst { tab: Tab::Live, .. } => {
                include_str!("../youtube/catalog/fixtures/no-live-tab.json")
            }
            Request::BrowseNext { token } if token.as_str() == "videos-page-2" => {
                include_str!("../youtube/catalog/fixtures/videos-2.json")
            }
            Request::BrowseNext { .. } => include_str!("../youtube/catalog/fixtures/videos-3.json"),
            Request::Playlist { .. }
            | Request::Members { .. }
            | Request::MembersNext { .. }
            | Request::Watch { .. }
            | Request::PostsFirst { .. }
            | Request::PostsNext { .. } => {
                return Err("the members listing is signed in".into());
            }
        };
        if matches!(request,Request::BrowseFirst{channel,tab:Tab::Videos} if channel=="UC0123456789abcdefghij_2")
        {
            return Ok(body.replace("vid-recent1", "vid-second1"));
        }
        Ok(body.into())
    }
}

#[test]
fn linked_scans_share_one_renamed_channel_and_browse_offline() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("archive");
    let mut a = Archive::create(&root).unwrap();
    let mut w = Workspace::open(dir.path().join("ws")).unwrap();
    let now = Timestamp::now();
    let first = SourceId::youtube(ID);
    let second = SourceId::youtube("UC0123456789abcdefghij_2");
    assert!(matches!(
        register_local_channel(&mut a, &mut w, " "),
        Err(ChannelError::EmptyName)
    ));
    let local = register_local_channel(&mut a, &mut w, "alpha").unwrap();
    for invalid in ["UC-short", "@handle"] {
        let source = SourceId::youtube(invalid);
        assert!(matches!(
            register_youtube_channel(&mut a, &mut w, source.clone(), "Invalid", now),
            Err(ChannelError::Lookup(LookupError::InvalidInput))
        ));
        assert!(matches!(
            link_youtube_source(&mut a, &mut w, local, source, now),
            Err(ChannelError::Lookup(LookupError::InvalidInput))
        ));
    }
    assert!(!w.is_subscribed(local).unwrap());
    let id = register_youtube_channel(&mut a, &mut w, first.clone(), " Chosen ", now).unwrap();
    assert!(w.is_subscribed(id).unwrap());
    let folder = a.catalog().channels[&id].folder.clone();
    assert!(
        matches!(register_youtube_channel(&mut a,&mut w,first.clone(),"Duplicate",now),Err(ChannelError::DuplicateSource{owner,owner_name,..}) if owner==id && owner_name=="Chosen")
    );
    rename_channel(&mut a, &mut w, id, " Renamed ").unwrap();
    w.unsubscribe(id).unwrap();
    link_youtube_source(&mut a, &mut w, id, second.clone(), now).unwrap();
    assert!(matches!(
        link_youtube_source(&mut a, &mut w, id, second.clone(), now),
        Err(ChannelError::AlreadyLinked { .. })
    ));
    assert!(matches!(
        link_youtube_source(&mut a, &mut w, local, first.clone(), now),
        Err(ChannelError::DuplicateSource { .. })
    ));
    let mut replay = Listings(0);
    let mut counts = Vec::new();
    for source in [&first, &second] {
        let mut scan = Scan::new(id, source);
        while scan.step(&mut replay, &mut a, &mut w).unwrap().is_some() {}
        counts.push(a.catalog().items.len());
    }
    assert!(counts[0] > 0);
    assert_eq!(counts[0] + 1, counts[1]);
    assert_eq!(
        std::fs::read_dir(root.join(&folder).join("history"))
            .unwrap()
            .count(),
        2
    );
    drop(a);
    let a = Archive::open(root).unwrap();
    assert_eq!(a.catalog().channels[&id].folder, folder);
    let before = replay.0;
    let detail = channel_detail(&a, &w, id).unwrap();
    assert_eq!(channel_detail(&a, &w, id).unwrap(), detail);
    assert_eq!(replay.0, before);
    assert_eq!(detail.name, "Renamed");
    assert_eq!(detail.sources, [first, second]);
    assert!(detail.subscribed);
    assert_eq!(detail.items.len(), counts[1]);
    let summaries = list_channels(&a, &w).unwrap();
    assert_eq!(summaries[0].id, local);
    assert_eq!(channel_summary(&a, &w, id).unwrap(), summaries[1]);
}

#[test]
fn detail_preserves_precision_and_orders_exact_times_across_sources() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Archive::create(dir.path().join("archive")).unwrap();
    let mut w = Workspace::open(dir.path().join("ws")).unwrap();
    let first = SourceId::youtube(ID);
    let second = SourceId::youtube("UC0123456789abcdefghij_2");
    let observed = "2026-10-01T00:00:00Z".parse().unwrap();
    let id = register_youtube_channel(&mut a, &mut w, first.clone(), "Name", observed).unwrap();
    let dates = [
        Some(Published::Exact {
            at: "2026-09-01T10:00:00Z".parse().unwrap(),
        }),
        Some(Published::Exact {
            at: "2026-09-01T11:00:00Z".parse().unwrap(),
        }),
        Some(Published::Day {
            on: "2026-08-31".parse().unwrap(),
        }),
        Some(Published::Approximate {
            ago: 2,
            unit: TimeUnit::Month,
            observed,
        }),
        Some(Published::Approximate {
            ago: 0,
            unit: TimeUnit::Unknown,
            observed,
        }),
        None,
    ];
    for (i, date) in dates.iter().enumerate() {
        let mut item = Item::new(i.to_string(), Some(SourceId::youtube(i.to_string())));
        item.published = date.clone();
        let _saved = a.create_item(id, &item, None, &[], &mut w).unwrap();
    }
    for linked in [false, true] {
        if linked {
            link_youtube_source(&mut a, &mut w, id, second.clone(), observed).unwrap();
        }
        let _saved = a
            .update_channel(id, &mut w, |channel| {
                if linked {
                    channel.set_order(first.clone(), Tab::Videos, vec!["0".into()]);
                    channel.set_order(second.clone(), Tab::Videos, vec!["1".into()]);
                } else {
                    channel.set_order(first.clone(), Tab::Videos, vec!["0".into(), "1".into()]);
                }
            })
            .unwrap();
        let detail = channel_detail(&a, &w, id).unwrap();
        assert_eq!(detail.items[0].title, "1");
        assert_eq!(detail.items[1].title, "0");
        for item in detail.items {
            assert_eq!(item.published, dates[item.title.parse::<usize>().unwrap()]);
        }
    }
}

#[test]
fn image_requests_reject_other_origins() {
    for url in [
        "http://i.ytimg.com/a",
        "https://i.ytimg.com.evil.test/a",
        "https://yt3.ggpht.com@evil.test/a",
        "https://yt3.googleusercontent.com:444/a",
        "file:///a",
    ] {
        assert_eq!(
            fetch_youtube_image(url).unwrap_err(),
            "Unsupported image URL"
        );
    }
}

#[test]
fn account_photos_come_from_the_hosts_of_profile_pictures() {
    // The space makes an address that no request can be sent to.
    let refused = |fetched: Result<_, String>| fetched.unwrap_err() == "Unsupported image URL";
    for url in [
        "https://yt3.ggpht.com/a b",
        "https://yt4.ggpht.com/a b",
        "https://yt3.googleusercontent.com/a b",
        "https://lh3.googleusercontent.com/a b",
    ] {
        assert!(!refused(fetch_account_photo(url)), "{url}");
    }
    for url in [
        "http://lh3.googleusercontent.com/a",
        "https://lh3.googleusercontent.com.evil.test/a",
        "https://yt4.ggpht.com@evil.test/a",
        "https://photos.invalid/a",
    ] {
        assert!(refused(fetch_account_photo(url)), "{url}");
    }
    assert!(refused(fetch_youtube_image(
        "https://lh3.googleusercontent.com/a"
    )));
}

#[test]
fn image_type_comes_from_the_content() {
    assert_eq!(detect_image_mime(b"\xff\xd8\xff"), Some("image/jpeg"));
    assert_eq!(detect_image_mime(b"\x89PNG"), Some("image/png"));
    assert_eq!(detect_image_mime(b"RIFF1234WEBP"), Some("image/webp"));
    for bytes in [b"<html>".as_slice(), b"RIFF", b"RIFF1234WAVE"] {
        assert_eq!(detect_image_mime(bytes), None);
    }
}

#[test]
fn cache_keys_are_stable_lowercase_sha256() {
    assert_eq!(
        url_cache_key("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_ne!(url_cache_key("abc"), url_cache_key("abcd"));
}
