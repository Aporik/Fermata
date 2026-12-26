use super::*;
use crate::channels;
use crate::rules::{BatchId, RuleId};
use crate::youtube::catalog::{Request, Transport, TransportError};
use crate::youtube::download::Quality;
use serde_json::{Value, json};

const OWNER: &str = "UCfakefakefakefakefake00";

struct Pages(Vec<Value>);
impl Transport for Pages {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        match request {
            Request::Playlist { browse_id, params } => {
                assert_eq!(browse_id, "VLPLfake");
                assert_eq!(params, "wgYCCAA=");
            }
            Request::BrowseNext { token } => assert_eq!(token.as_str(), "more"),
            _ => panic!("unexpected request"),
        }
        if self.0.is_empty() {
            return Err("failed page".into());
        }
        Ok(self.0.remove(0).to_string())
    }
}
fn token(value: &str) -> Value {
    json!({"continuationItemViewModel":{"continuationCommand":{"innertubeCommand":{"continuationCommand":{"token":value}}}}})
}
fn video(index: usize, id: &str) -> Value {
    let mut metadata = json!({});
    if !id.starts_with('!') {
        metadata = json!({"title":{"content":id},"metadata":{"browseEndpoint":{"browseId":OWNER}}});
    }
    json!({"lockupViewModel":{"contentType":"LOCKUP_CONTENT_TYPE_VIDEO","contentId":id.trim_start_matches('!'),"metadata":{"lockupMetadataViewModel":metadata},"rendererContext":{"commandContext":{"onTap":{"innertubeCommand":{"watchEndpoint":{"index":index}}}}}}})
}
fn page(ids: &[&str], more: bool) -> Value {
    let mut items: Vec<_> = ids.iter().enumerate().map(|(i, id)| video(i, id)).collect();
    if more {
        items.push(token("more"))
    }
    json!({"metadata":{"playlistMetadataRenderer":{"title":"Fake"}},"header":{"browseId":OWNER},"contents":{"sectionListRenderer":{"contents":[{"itemSectionRenderer":{"contents":items}},token("recommendations")]}}})
}
fn read(old: Option<&Playlist>, ids: &[&str]) -> Playlist {
    confirmed(
        &mut Pages(vec![page(ids, false)]),
        &SourceId::youtube("PLfake"),
        old,
    )
    .unwrap()
}
#[test]
fn order_occurrences_and_return() {
    let first = read(None, &["a", "b", "a"]);
    let moved = read(Some(&first), &["a", "a", "b"]);
    assert!(!additions(Some(&first), &moved).any(|(_, new)| new));
    let smaller = read(Some(&moved), &["b", "a"]);
    assert_eq!(smaller.removed()[0].occurrence, 2);
    let returned = read(Some(&smaller), &["b", "a", "a"]);
    assert!(returned.removed().is_empty());
    assert_eq!(
        additions(Some(&smaller), &returned)
            .filter(|(_, new)| *new)
            .count(),
        1
    );
}
#[test]
fn a_station_is_an_available_entry() {
    let mut page = page(&["a", "station"], false);
    let station = &mut page["contents"]["sectionListRenderer"]["contents"][0]["itemSectionRenderer"]
        ["contents"][1]["lockupViewModel"];
    station["contentType"] = "LOCKUP_CONTENT_TYPE_STATION".into();
    station["metadata"]["lockupMetadataViewModel"]["metadata"] = Value::Null;
    station["contentImage"] = json!({"collectionThumbnailViewModel":{"primaryThumbnail":{"thumbnailViewModel":{"rendererContext":{"browseEndpoint":{"browseId":OWNER}}}}}});
    let source = SourceId::youtube("PLfake");
    let playlist = confirmed(&mut Pages(vec![page]), &source, None).unwrap();
    let station = &playlist.entries()[1];
    assert_eq!(station.video, "station");
    assert_eq!(station.title.as_deref(), Some("station"));
    assert_eq!(station.uploader.as_deref(), Some(OWNER));
    assert_eq!(station.availability, Availability::Available);
}
#[test]
fn complete_pages_only() {
    let old = read(None, &["a", "b", "c"]);
    let run = |pages| confirmed(&mut Pages(pages), old.source(), Some(&old));
    assert!(run(vec![page(&["a", "b"], true)]).is_err());
    assert!(run(vec![page(&[], false), page(&["a"], false)]).is_err());
    assert!(run(vec![page(&["a"], false), page(&["b"], false)]).is_err());
    assert_eq!(old.entries().len(), 3);
    assert_eq!(run(vec![page(&[], false); 2]).unwrap().removed().len(), 3);
    let last = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[video(1,"c")]}}]});
    let result = run(vec![page(&["a"], true), last]).unwrap();
    assert_eq!(result.removed()[0].video, "b");
}
#[test]
fn queue_once_and_register_uploader_later() {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut w = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let now = Timestamp::now();
    let channel = channels::register_youtube_channel(
        &mut archive,
        &mut w,
        SourceId::youtube("UCfakefakefakefakefake01"),
        "Fake",
        now,
    )
    .unwrap();
    w.set_automation(true).unwrap();
    let condition = Condition {
        playlists: vec![id("https://www.youtube.com/playlist?list=PLfake&index=1").unwrap()],
        ..Default::default()
    };
    w.set_rules(
        channel,
        &mut [Rule {
            id: RuleId(0),
            condition: condition.clone(),
            action: Action::Save(Quality::Best),
        }],
    )
    .unwrap();
    let first = read(None, &["a", "b"]);
    assert!(
        commit(&mut archive, &mut w, &first, None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        next(&archive, &w, &HashMap::new()).unwrap().unwrap().0,
        first.observed().unwrap() + SignedDuration::from_hours(24)
    );
    assert_eq!(preview(&archive, &w, &condition).unwrap().unregistered, 2);
    let mut malformed = page(&["a", "b", "c", "d"], false);
    malformed["contents"]["sectionListRenderer"]["contents"][0]["itemSectionRenderer"]["contents"]
        [3]["lockupViewModel"]["metadata"]["lockupMetadataViewModel"]["metadata"] = Value::Null;
    let invalid = confirmed(&mut Pages(vec![malformed]), first.source(), Some(&first)).unwrap();
    assert!(commit(&mut archive, &mut w, &invalid, None).is_err());
    assert!(archive.catalog().items.is_empty());
    assert_eq!(current(&archive, first.source()), Some(&first));
    let hidden = read(Some(&first), &["!a", "b"]);
    assert_eq!(hidden.entries()[0].title.as_deref(), Some("a"));
    assert!(
        commit(&mut archive, &mut w, &hidden, None)
            .unwrap()
            .is_empty()
    );
    let back = read(Some(&hidden), &["a", "b", "a"]);
    let jobs = commit(&mut archive, &mut w, &back, None).unwrap();
    assert_eq!(jobs.len(), 1);
    let owner = archive.catalog().items[&jobs[0].item].owner;
    assert!(!w.is_subscribed(owner).unwrap());
    assert_eq!(
        channels::register_youtube_channel(
            &mut archive,
            &mut w,
            SourceId::youtube(OWNER),
            "Uploader",
            now
        )
        .unwrap(),
        owner
    );
    assert!(w.is_subscribed(owner).unwrap());
    let mut register = |w: &mut Workspace| {
        let source = SourceId::youtube(OWNER);
        channels::register_youtube_channel(&mut archive, w, source, "Replacement", now)
    };
    assert!(register(&mut w).is_err());
    w.unsubscribe(owner).unwrap();
    assert_eq!(register(&mut w).unwrap(), owner);
    let record = &archive.catalog().channels[&owner].record;
    assert_eq!(record.name, "Replacement");
    w.unsubscribe(owner).unwrap();
    w.set_rules(channel, &mut []).unwrap();
    assert!(!following(&w, "PLfake").unwrap());
    assert_eq!(current(&archive, back.source()), Some(&back));
    let all = read(Some(&back), &["a", "b", "a"]);
    commit(&mut archive, &mut w, &all, Some(&condition)).unwrap();
    let mut other = Playlist::new(SourceId::youtube("PLother"), "Other");
    other
        .complete_read(vec![(0, all.entries()[0].clone())], Timestamp::now())
        .unwrap();
    let other_condition = Condition {
        playlists: vec!["PLother".to_owned()],
        ..Default::default()
    };
    commit(&mut archive, &mut w, &other, Some(&other_condition)).unwrap();
    assert!(
        preview(&archive, &w, &other_condition)
            .unwrap()
            .queueable
            .is_empty()
    );
    let (_, jobs) = rules::start_batch(
        &archive,
        &mut w,
        channel,
        condition,
        Quality::Best,
        None,
        now,
    )
    .unwrap()
    .unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(archive.catalog().items.len(), 2);
}
#[test]
fn a_batch_queues_what_its_playlist_reads_add() {
    let dir = tempfile::tempdir().unwrap();
    let mut archive = Archive::create(dir.path().join("archive")).unwrap();
    let mut w = Workspace::open(dir.path().join("workspace.db")).unwrap();
    let now = Timestamp::now();
    let channel = channels::register_youtube_channel(
        &mut archive,
        &mut w,
        SourceId::youtube(OWNER),
        "Fake",
        now,
    )
    .unwrap();
    let condition = Condition {
        playlists: vec!["PLfake".to_owned()],
        ..Default::default()
    };
    let first = read(None, &["a"]);
    commit(&mut archive, &mut w, &first, Some(&condition)).unwrap();
    let start = |w: &mut Workspace, recent| {
        let (batch, jobs) = rules::start_batch(
            &archive,
            w,
            channel,
            condition.clone(),
            Quality::Best,
            recent,
            now,
        )
        .unwrap()
        .unwrap();
        assert_eq!(batch.reading, ["PLfake"]);
        (batch, jobs.len())
    };
    // What the Archive recorded starts at once, and the newest wait for the read.
    let (all, queued) = start(&mut w, None);
    assert_eq!(queued, 1);
    let (newest, queued) = start(&mut w, Some(1));
    assert_eq!((newest.items.len(), queued), (0, 0));
    assert_eq!(w.reading_batch().unwrap().unwrap().id, all.id);
    let second = read(Some(&first), &["c", "a", "b"]);
    commit(&mut archive, &mut w, &second, Some(&condition)).unwrap();
    let item = |video: &str| {
        archive
            .catalog()
            .item_by_source(&SourceId::youtube(video))
            .unwrap()
    };
    let record = |w: &mut Workspace, batch: BatchId, read| {
        rules::batch_read(&archive, w, batch, "PLfake", read, now).unwrap()
    };
    let jobs = record(&mut w, newest.id, true).unwrap();
    assert_eq!(jobs.iter().map(|j| j.item).collect::<Vec<_>>(), [item("c")]);
    assert!(record(&mut w, newest.id, true).is_none());
    let jobs = record(&mut w, all.id, false).unwrap();
    assert_eq!(jobs.iter().map(|j| j.item).collect::<Vec<_>>(), [item("b")]);
    let all = w.batch(all.id).unwrap().unwrap();
    assert_eq!(all.items, [item("a"), item("b")]);
    assert_eq!(
        (all.reading.len(), all.unread.as_slice()),
        (0, ["PLfake".to_owned()].as_slice())
    );
    assert!(w.reading_batch().unwrap().is_none());
    let (stopped, _) = rules::start_batch(
        &archive,
        &mut w,
        channel,
        condition,
        Quality::Best,
        None,
        now,
    )
    .unwrap()
    .unwrap();
    rules::stop_batch(&mut w, &stopped).unwrap();
    assert!(record(&mut w, stopped.id, true).is_none());
    assert!(w.reading_batch().unwrap().is_none());
    // The newest of two playlists wait for both reads.
    let both = Condition {
        playlists: vec!["PLother".to_owned(), "PLfake".to_owned()],
        ..Default::default()
    };
    let (newest, jobs) = rules::start_batch(
        &archive,
        &mut w,
        channel,
        both.clone(),
        Quality::Best,
        Some(1),
        now,
    )
    .unwrap()
    .unwrap();
    assert!(jobs.is_empty());
    let mut other = Playlist::new(SourceId::youtube("PLother"), "Other");
    let d = read(None, &["d"]).entries()[0].clone();
    other.complete_read(vec![(0, d)], now).unwrap();
    commit(&mut archive, &mut w, &other, Some(&both)).unwrap();
    let mut record = |playlist| {
        rules::batch_read(&archive, &mut w, newest.id, playlist, true, now)
            .unwrap()
            .unwrap()
    };
    assert!(record("PLother").is_empty());
    let jobs = record("PLfake");
    let d = archive.catalog().item_by_source(&SourceId::youtube("d"));
    assert_eq!(jobs.iter().map(|j| Some(j.item)).collect::<Vec<_>>(), [d]);
}

struct Tab(Vec<Value>);
impl Transport for Tab {
    fn send(&mut self, request: &Request) -> Result<String, TransportError> {
        match request {
            Request::Playlist { browse_id, .. } => assert_eq!(browse_id, OWNER),
            Request::BrowseNext { token } => assert_eq!(token.as_str(), "more"),
            _ => panic!("unexpected request"),
        }
        Ok(self.0.remove(0).to_string())
    }
}
fn listed(id: &str, badge: Option<&str>) -> Value {
    let overlays: Vec<Value> = badge
        .map(|text| json!({"thumbnailOverlayBadgeViewModel":{"thumbnailBadges":[{"thumbnailBadgeViewModel":{"text":text}}]}}))
        .into_iter()
        .chain([json!({"thumbnailHoverOverlayViewModel":{"text":{"content":"Play all"}}})])
        .collect();
    let image = json!({"sources":[
        {"url":format!("https://i.ytimg.com/vi/{id}/default.jpg"),"width":120,"height":90},
        {"url":format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),"width":480,"height":270}
    ]});
    json!({"richItemRenderer":{"content":{"lockupViewModel":{
        "contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST","contentId":id,
        "contentImage":{"collectionThumbnailViewModel":{"primaryThumbnail":{"thumbnailViewModel":{"image":image,"overlays":overlays}}}},
        "metadata":{"lockupMetadataViewModel":{"title":{"content":format!("{id} name")}}}
    }}}})
}
#[test]
fn a_channel_lists_its_playlists_with_their_pictures_and_counts() {
    let tab = |items: Vec<Value>| {
        json!({"contents":{"twoColumnBrowseResultsRenderer":{"tabs":[
            {"tabRenderer":{"selected":false,"endpoint":{"commandMetadata":{"webCommandMetadata":{"url":"/@fake/videos"}}}}},
            {"tabRenderer":{"selected":true,"endpoint":{"commandMetadata":{"webCommandMetadata":{"url":"/@fake/playlists"}}},
                "content":{"richGridRenderer":{"contents":items}}}}
        ]}}})
    };
    let more = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[listed("PLthird", Some("1 video"))]}}]});
    let pages = vec![
        tab(vec![
            listed("PLfirst", Some("1,204 videos")),
            listed("PLsecond", None),
            token("more"),
        ]),
        more,
    ];
    let listed = choices(&mut Tab(pages), OWNER).unwrap();
    let shown: Vec<_> = (listed.iter())
        .map(|p| (p.id.as_str(), p.name.as_str(), p.videos))
        .collect();
    assert_eq!(
        shown,
        [
            ("PLfirst", "PLfirst name", Some(1204)),
            ("PLsecond", "PLsecond name", None),
            ("PLthird", "PLthird name", Some(1)),
        ]
    );
    assert_eq!(
        listed[0].thumbnail.as_deref(),
        Some("https://i.ytimg.com/vi/PLfirst/hqdefault.jpg")
    );
}
