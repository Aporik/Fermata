//! Tests for post collection, comparison, image saving, retries, and local-server paging.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use super::collect::{ImageJobNext, PageScan, run_next_image_job};
use super::http::{HttpImages, ImageError, ImageFetcher};
use crate::archive::post::{Audience, PollKind, PostAttachment, image_name};
use crate::archive::{Archive, Channel, ChannelId, SourceId};
use crate::index::Workspace;
use crate::queue::{Failure, State};
use crate::youtube::Backoff;

const CHANNEL_ID: &str = "UCtestchannel000000000001";
const JPEG_A: &[u8] = b"\xff\xd8\xff\xe0jpeg-image-a";
const JPEG_B: &[u8] = b"\xff\xd8\xff\xe0jpeg-image-b";
const PNG_C: &[u8] = b"\x89PNG\r\n\x1a\npng-image-c";
const GIF_D: &[u8] = b"GIF89agif-image-d";
const WEBP_E: &[u8] = b"RIFF0000WEBPVP8 webp-e";
const BIN_F: &[u8] = b"opaque-bytes-f";

fn at(seconds: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + seconds).unwrap()
}

fn tab(items: Value) -> String {
    json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs": [
        {"tabRenderer": {
            "selected": true,
            "endpoint": {"commandMetadata": {"webCommandMetadata": {"url": "/@test/posts"}}},
            "content": {"sectionListRenderer": {"contents": [{"itemSectionRenderer": {"contents": items}}]}}
        }}
    ]}}})
    .to_string()
}

fn continuation(items: Value) -> String {
    json!({"onResponseReceivedEndpoints": [{"appendContinuationItemsAction": {
        "continuationItems": items,
        "targetId": "backstage-item-section"
    }}]})
    .to_string()
}

fn image_renderer(url: &str) -> Value {
    json!({"backstageImageRenderer": {"image": {"thumbnails": [{"url": url}]}}})
}

fn post_item(id: &str, text: &str, attachment: Value) -> Value {
    json!({"backstagePostThreadRenderer": {"post": {"backstagePostRenderer": {
        "postId": id,
        "authorEndpoint": {"browseEndpoint": {"browseId": CHANNEL_ID}},
        "authorText": {"runs": [{"text": "Test Channel"}]},
        "contentText": {"runs": [{"text": text}]},
        "publishedTimeText": {"runs": [{"text": "2 hours ago"}]},
        "backstageAttachment": attachment,
        "trackingParams": "track-me"
    }}}})
}

type FetchHook = Box<dyn FnMut(&str)>;

struct FakeImages {
    responses: HashMap<String, Result<Vec<u8>, ImageError>>,
    fetched: Vec<String>,
    /// Optional hook run after each fetch completes.
    on_fetch: Option<FetchHook>,
}

impl FakeImages {
    fn new(items: impl IntoIterator<Item = (&'static str, &'static [u8])>) -> Self {
        let responses = items
            .into_iter()
            .map(|(url, bytes)| (url.to_owned(), Ok(bytes.to_vec())))
            .collect();
        Self {
            responses,
            fetched: Vec::new(),
            on_fetch: None,
        }
    }

    fn set_ok(&mut self, url: &str, bytes: &[u8]) {
        self.responses.insert(url.to_owned(), Ok(bytes.to_vec()));
    }

    fn set_err(&mut self, url: &str, error: ImageError) {
        self.responses.insert(url.to_owned(), Err(error));
    }
}

impl ImageFetcher for FakeImages {
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>, ImageError> {
        self.fetched.push(url.to_owned());
        let result = self
            .responses
            .get(url)
            .cloned()
            .unwrap_or(Err(ImageError::Unavailable(404)));
        if let Some(hook) = &mut self.on_fetch {
            hook(url);
        }
        result
    }
}

struct Fixture {
    archive: Mutex<Archive>,
    workspace: Mutex<Workspace>,
    backoff: Mutex<Backoff>,
    channel: ChannelId,
    source: SourceId,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut archive = Archive::create(dir.path().join("archive")).unwrap();
        let mut workspace = Workspace::open(dir.path().join("workspace.db")).unwrap();
        let source = SourceId::youtube(CHANNEL_ID);
        let channel = Channel::new("Test", vec![source.clone()]);
        let id = channel.id();
        let _saved = archive.create_channel(&channel, &mut workspace).unwrap();
        Self {
            archive: Mutex::new(archive),
            workspace: Mutex::new(workspace),
            backoff: Mutex::default(),
            channel: id,
            source,
            dir,
        }
    }

    fn apply_first(
        &self,
        items: Value,
        seen: Timestamp,
        images: &mut impl ImageFetcher,
        stop: &dyn Fn() -> bool,
    ) {
        let mut scan = PageScan::first_page(self.channel, self.source.clone());
        scan.apply_page(
            &tab(items),
            seen,
            images,
            &self.archive,
            &self.workspace,
            &self.backoff,
            stop,
        )
        .unwrap();
    }

    fn post_entry(&self, yt_id: &str) -> crate::archive::PostEntry {
        let archive = self.archive.lock().unwrap();
        let id = archive
            .catalog()
            .post_by_source(&SourceId::youtube(yt_id))
            .unwrap();
        archive.catalog().posts[&id].clone()
    }

    fn post_dir(&self, yt_id: &str) -> std::path::PathBuf {
        let archive = self.archive.lock().unwrap();
        let id = archive
            .catalog()
            .post_by_source(&SourceId::youtube(yt_id))
            .unwrap();
        archive.root().join(&archive.catalog().posts[&id].folder)
    }

    fn assert_rescan_clean(&self) {
        let mut archive = self.archive.lock().unwrap();
        archive.rescan().unwrap();
        assert_eq!(archive.catalog().problems, []);
        assert_eq!(
            archive.catalog().posts,
            self.workspace.lock().unwrap().post_map().unwrap()
        );
    }
}

#[test]
fn simultaneous_scans_keep_separate_positions() {
    let f = Fixture::new();
    for ids in [["a", "b"], ["c", "d"]] {
        let items = ids.map(|id| post_item(id, "body", Value::Null));
        f.apply_first(json!(items), at(0), &mut FakeImages::new([]), &|| false);
    }
    let entries = f.workspace.lock().unwrap().posts().unwrap();
    let ids: Vec<_> = entries
        .iter()
        .map(|e| e.record.source().id.as_str())
        .collect();
    assert!(ids == ["a", "b", "c", "d"] || ids == ["c", "d", "a", "b"]);
}

#[test]
fn first_read_order_survives_pages_edits_and_reindexing() {
    let f = Fixture::new();
    let mut images = FakeImages::new([]);
    let mut scan = PageScan::all_pages(f.channel, f.source.clone());
    let mut expected = Vec::new();
    for page in 0..8 {
        let mut items = Vec::new();
        for n in (0..10).rev() {
            let id = format!("page-{page}-{n}");
            items.push(post_item(&id, "body", Value::Null));
            expected.push(id);
        }
        if page < 7 {
            items.push(
                json!({"continuationItemRenderer": {"continuationEndpoint": {
                    "continuationCommand": {"token": format!("next-{page}")}
                }}}),
            );
        }
        let body = if page == 0 {
            tab(items.into())
        } else {
            continuation(items.into())
        };
        scan.apply_page(
            &body,
            at(page - 3), // Cross an hour boundary during the scan.
            &mut images,
            &f.archive,
            &f.workspace,
            &f.backoff,
            &|| false,
        )
        .unwrap();
    }
    assert!(scan.is_done());
    let indexed = || {
        f.workspace
            .lock()
            .unwrap()
            .posts()
            .unwrap()
            .into_iter()
            .map(|entry| entry.record.source().id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(indexed(), expected);
    // The next two reads share an hour.
    f.apply_first(
        json!([post_item("later", "body", Value::Null)]),
        at(10),
        &mut images,
        &|| false,
    );
    expected.insert(0, "later".into());
    assert_eq!(indexed(), expected);
    let before = f.post_entry(&expected[0]);
    f.apply_first(
        json!([
            post_item("latest", "body", Value::Null),
            post_item(&expected[0], "body", Value::Null),
            post_item(&expected[1], "edited", Value::Null)
        ]),
        at(60),
        &mut images,
        &|| false,
    );
    assert_eq!(f.post_entry(&expected[0]), before);
    expected.insert(0, "latest".into());
    f.assert_rescan_clean();
    f.archive
        .lock()
        .unwrap()
        .reindex(&mut f.workspace.lock().unwrap())
        .unwrap();
    assert_eq!(indexed(), expected);
    use crate::library::{LibraryFilter, LibraryQuery, search};
    let results = search(
        &f.workspace.lock().unwrap(),
        &LibraryQuery {
            text: String::new(),
            filter: LibraryFilter::All,
            tag: None,
        },
    )
    .unwrap();
    assert_eq!(
        results
            .posts
            .into_iter()
            .map(|post| post.source.id)
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn replaced_image_same_count_detects_different_bytes_and_ignores_identical_bytes() {
    let f = Fixture::new();
    let mut images = FakeImages::new([
        ("https://yt3.ggpht.com/img1=s0", JPEG_A),
        ("https://yt3.ggpht.com/img2=s0", JPEG_B),
        ("https://yt3.ggpht.com/img2-same=s0", JPEG_B),
        ("https://yt3.ggpht.com/img3=s0", PNG_C),
    ]);
    let multi = |u1: &str, u2: &str| json!({"postMultiImageRenderer": {"images": [image_renderer(u1), image_renderer(u2)]}});
    f.apply_first(
        json!([post_item(
            "p1",
            "two photos",
            multi(
                "https://yt3.ggpht.com/img1=s288",
                "https://yt3.ggpht.com/img2=s288"
            )
        )]),
        at(0),
        &mut images,
        &|| false,
    );
    assert_eq!(images.fetched.len(), 2);
    assert!(f.post_entry("p1").history.is_empty());

    // URL changes, but bytes are identical to img2: no history revision is written.
    images.fetched.clear();
    f.apply_first(
        json!([post_item(
            "p1",
            "two photos",
            multi(
                "https://yt3.ggpht.com/img1=s800",
                "https://yt3.ggpht.com/img2-same=s800"
            )
        )]),
        at(60),
        &mut images,
        &|| false,
    );
    assert_eq!(images.fetched, ["https://yt3.ggpht.com/img2-same=s0"]);
    assert!(f.post_entry("p1").history.is_empty());

    // Second image is replaced with different bytes while keeping the count at 2: edit!
    images.fetched.clear();
    f.apply_first(
        json!([post_item(
            "p1",
            "two photos",
            multi(
                "https://yt3.ggpht.com/img1=s1080",
                "https://yt3.ggpht.com/img3=s1080"
            )
        )]),
        at(120),
        &mut images,
        &|| false,
    );
    assert_eq!(images.fetched, ["https://yt3.ggpht.com/img3=s0"]);
    let entry = f.post_entry("p1");
    assert_eq!(entry.history.len(), 1);
    let dir = f.post_dir("p1");
    // Both old and new image files remain flat in the post folder.
    assert!(dir.join(image_name(JPEG_A)).is_file());
    assert!(dir.join(image_name(JPEG_B)).is_file());
    assert!(dir.join(image_name(PNG_C)).is_file());
    f.assert_rescan_clean();
}

#[test]
fn removed_image_records_edit_and_keeps_removed_file() {
    let f = Fixture::new();
    let mut images = FakeImages::new([
        ("https://yt3.ggpht.com/img1=s0", JPEG_A),
        ("https://yt3.ggpht.com/img2=s0", PNG_C),
    ]);
    f.apply_first(
        json!([post_item(
            "p1",
            "gallery",
            json!({"postMultiImageRenderer": {"images": [
                image_renderer("https://yt3.ggpht.com/img1=s512"),
                image_renderer("https://yt3.ggpht.com/img2=s512")
            ]}})
        )]),
        at(0),
        &mut images,
        &|| false,
    );
    images.fetched.clear();
    // Second image removed upstream.
    f.apply_first(
        json!([post_item(
            "p1",
            "gallery",
            image_renderer("https://yt3.ggpht.com/img1=s1080")
        )]),
        at(60),
        &mut images,
        &|| false,
    );
    assert!(images.fetched.is_empty());
    let entry = f.post_entry("p1");
    assert_eq!(entry.history.len(), 1);
    assert_eq!(entry.record.attachments.len(), 1);
    let dir = f.post_dir("p1");
    assert!(dir.join(image_name(JPEG_A)).is_file());
    assert!(dir.join(image_name(PNG_C)).is_file());
    f.assert_rescan_clean();
}

#[test]
fn poll_count_and_suffix_changes_write_no_history_and_do_not_refetch() {
    let f = Fixture::new();
    let mut images = FakeImages::new([
        ("https://yt3.ggpht.com/choice1=s0", GIF_D),
        ("https://yt3.ggpht.com/pic=s0", WEBP_E),
    ]);
    let poll = |pct: Option<&str>, total: &str, suffix: &str| {
        let mut c1 = json!({
            "text": {"runs": [{"text": "A"}]},
            "image": {"thumbnails": [{"url": format!("https://yt3.ggpht.com/choice1{suffix}")}]}
        });
        if let Some(pct) = pct {
            c1["votePercentageIfNotSelected"] = json!({"simpleText": pct});
        }
        json!({"pollRenderer": {
            "type": "POLL_TYPE_IMAGE",
            "choices": [c1, {"text": {"runs": [{"text": "B"}]}}],
            "totalVotes": {"simpleText": total}
        }})
    };
    f.apply_first(
        json!([
            post_item("p-poll", "vote", poll(Some("20%"), "100 votes", "=s288")),
            post_item(
                "p-img",
                "pic",
                image_renderer("https://yt3.ggpht.com/pic=s288")
            )
        ]),
        at(0),
        &mut images,
        &|| false,
    );
    assert_eq!(images.fetched.len(), 2);

    // Poll percentage and total change, and image size suffixes change.
    images.fetched.clear();
    f.apply_first(
        json!([
            post_item(
                "p-poll",
                "vote",
                poll(
                    Some("65%"),
                    "1.2K votes",
                    "=s1080-c-fcrop64=1,00ff-rw-nd-v1"
                )
            ),
            post_item(
                "p-img",
                "pic",
                image_renderer("https://yt3.ggpht.com/pic=s1080-c-fcrop64=1,00ff-nd-v1-rwa")
            )
        ]),
        at(60),
        &mut images,
        &|| false,
    );
    assert!(images.fetched.is_empty());
    let poll_entry = f.post_entry("p-poll");
    assert!(poll_entry.history.is_empty());
    let PostAttachment::Poll {
        kind,
        choices,
        total,
    } = &poll_entry.record.attachments[0]
    else {
        panic!("{poll_entry:?}");
    };
    assert_eq!(*kind, PollKind::Image);
    assert_eq!(choices[0].percentage.as_deref(), Some("65%"));
    assert_eq!(
        choices[0].image.as_ref().unwrap().file.as_deref(),
        Some(image_name(GIF_D).as_str())
    );
    assert_eq!(total.as_deref(), Some("1.2K votes"));
    assert!(f.post_entry("p-img").history.is_empty());
    f.assert_rescan_clean();
}

#[test]
fn unknown_quiz_and_playlist_attachments_save_and_ignore_count_churn() {
    let f = Fixture::new();
    let mut images = FakeImages::new([]);
    let quiz = |text: &str, total: &str| {
        json!({"quizRenderer": {
            "choices": [
                {"text": {"runs": [{"text": text}]}, "isCorrect": true},
                {"text": {"runs": [{"text": "B"}]}, "isCorrect": false}
            ],
            "totalVotes": {"simpleText": total},
            "trackingParams": "drop-me"
        }})
    };
    let future = |count: u32| json!({"futureThingRenderer": {"count": count, "clickTrackingParams": "drop"}});
    let playlist = |id: &str, title: &str| {
        json!({"playlistRenderer": {
            "playlistId": id,
            "title": {"simpleText": title},
            "trackingParams": "drop"
        }})
    };
    f.apply_first(
        json!([
            post_item("p-quiz", "quiz", quiz("A", "100 answered")),
            post_item("p-future", "future", future(1)),
            post_item("p-list", "list", playlist("PL1", "Title 1"))
        ]),
        at(0),
        &mut images,
        &|| false,
    );
    for id in ["p-quiz", "p-future", "p-list"] {
        let entry = f.post_entry(id);
        let PostAttachment::Unknown { raw, .. } = &entry.record.attachments[0] else {
            panic!("{entry:?}");
        };
        let raw_text = raw.to_string();
        assert!(!raw_text.contains("trackingParams"), "{raw_text}");
        assert!(!raw_text.contains("clickTrackingParams"), "{raw_text}");
    }

    // Only counts/titles/raw churn: no history revisions.
    f.apply_first(
        json!([
            post_item("p-quiz", "quiz", quiz("A", "200 answered")),
            post_item("p-future", "future", future(2)),
            post_item("p-list", "list", playlist("PL1", "Renamed Title"))
        ]),
        at(60),
        &mut images,
        &|| false,
    );
    for id in ["p-quiz", "p-future", "p-list"] {
        assert!(f.post_entry(id).history.is_empty(), "{id}");
    }

    // Quiz choice actually changed, and future attachment changed kind: edits!
    f.apply_first(
        json!([
            post_item("p-quiz", "quiz", quiz("A-edited", "200 answered")),
            post_item(
                "p-future",
                "future",
                json!({"otherThingRenderer": {"x": 1}})
            ),
            post_item("p-list", "list", playlist("PL2", "Other List"))
        ]),
        at(120),
        &mut images,
        &|| false,
    );
    for id in ["p-quiz", "p-future", "p-list"] {
        assert_eq!(f.post_entry(id).history.len(), 1, "{id}");
    }
    f.assert_rescan_clean();
}

#[test]
fn repost_saves_original_images_in_repost_folder_and_keeps_nested_repost_as_unknown() {
    let f = Fixture::new();
    let mut images = FakeImages::new([("https://yt3.ggpht.com/orig=s0", JPEG_A)]);
    let repost = json!({"backstagePostThreadRenderer": {"post": {"sharedPostRenderer": {
        "postId": "p-repost",
        "content": {"runs": [{"text": "check this"}]},
        "displayName": {"runs": [{"text": "Test Channel"}]},
        "endpoint": {"browseEndpoint": {"browseId": CHANNEL_ID}},
        "publishedTimeText": {"runs": [{"text": "shared 1 day ago"}]},
        "originalPost": {"backstagePostRenderer": {
            "postId": "p-orig",
            "authorEndpoint": {"browseEndpoint": {"browseId": "UCoriginal00000000000001"}},
            "authorText": {"runs": [{"text": "Original Creator"}]},
            "contentText": {"runs": [{"text": "original body"}]},
            "publishedTimeText": {"runs": [{"text": "2 days ago"}]},
            "backstageAttachment": image_renderer("https://yt3.ggpht.com/orig=s800")
        }}
    }}}});
    let nested = json!({"backstagePostThreadRenderer": {"post": {"sharedPostRenderer": {
        "postId": "p-nested",
        "content": {"runs": [{"text": "outer"}]},
        "endpoint": {"browseEndpoint": {"browseId": CHANNEL_ID}},
        "originalPost": {"sharedPostRenderer": {
            "postId": "p-mid",
            "content": {"runs": [{"text": "mid"}]},
            "originalPost": {"backstagePostRenderer": {
                "postId": "p-inner",
                "contentText": {"runs": [{"text": "inner"}]}
            }}
        }}
    }}}});
    f.apply_first(json!([repost, nested]), at(0), &mut images, &|| false);

    let entry = f.post_entry("p-repost");
    let PostAttachment::Repost(orig) = &entry.record.attachments[0] else {
        panic!("{entry:?}");
    };
    assert_eq!(orig.post, "p-orig");
    assert_eq!(orig.author.as_deref(), Some("UCoriginal00000000000001"));
    assert_eq!(orig.name.as_deref(), Some("Original Creator"));
    assert!(f.post_dir("p-repost").join(image_name(JPEG_A)).is_file());

    // Original channel deleted later: author omitted, last known author/name retained, no edit.
    let repost_gone_author = json!({"backstagePostThreadRenderer": {"post": {"sharedPostRenderer": {
        "postId": "p-repost",
        "content": {"runs": [{"text": "check this"}]},
        "endpoint": {"browseEndpoint": {"browseId": CHANNEL_ID}},
        "originalPost": {"backstagePostRenderer": {
            "postId": "p-orig",
            "contentText": {"runs": [{"text": "original body"}]},
            "backstageAttachment": image_renderer("https://yt3.ggpht.com/orig=s800")
        }}
    }}}});
    f.apply_first(json!([repost_gone_author]), at(60), &mut images, &|| false);
    let entry = f.post_entry("p-repost");
    assert!(entry.history.is_empty());
    let PostAttachment::Repost(orig) = &entry.record.attachments[0] else {
        panic!("{entry:?}");
    };
    assert_eq!(orig.author.as_deref(), Some("UCoriginal00000000000001"));
    assert_eq!(orig.name.as_deref(), Some("Original Creator"));

    // Nested repost's inner repost became Unknown so the outer post saved cleanly.
    let nested_entry = f.post_entry("p-nested");
    let PostAttachment::Repost(mid) = &nested_entry.record.attachments[0] else {
        panic!("{nested_entry:?}");
    };
    assert!(matches!(
        &mid.attachments[0],
        PostAttachment::Unknown { kind, .. } if kind == "sharedPostRenderer"
    ));
    f.assert_rescan_clean();
}

#[test]
fn deleted_post_and_signed_out_read_after_signed_in_never_delete_or_drop_details() {
    let f = Fixture::new();
    let mut images = FakeImages::new([("https://yt3.ggpht.com/mem=s0", JPEG_A)]);
    let mut members_post = post_item(
        "p-mem",
        "for members",
        image_renderer("https://yt3.ggpht.com/mem=s800"),
    );
    members_post["backstagePostThreadRenderer"]["post"]["backstagePostRenderer"]["sponsorsOnlyBadge"] =
        json!({});
    let signed_in_poll = post_item(
        "p-pub",
        "public poll",
        json!({"pollRenderer": {
            "type": "POLL_TYPE_TEXT",
            "choices": [{"text": {"runs": [{"text": "Yes"}]}, "votePercentageIfNotSelected": {"simpleText": "70%"}}],
            "totalVotes": {"simpleText": "50 votes"}
        }}),
    );
    let doomed = post_item("p-deleted", "soon gone", json!(null));

    // Signed-in read sees all three.
    f.apply_first(
        json!([members_post, signed_in_poll, doomed]),
        at(0),
        &mut images,
        &|| false,
    );
    assert_eq!(f.post_entry("p-mem").record.audience, Audience::Members);
    assert_eq!(f.post_entry("p-pub").record.audience, Audience::Public);
    assert_eq!(f.post_entry("p-deleted").record.body[0].text, "soon gone");

    // Later signed-out read omits p-mem, omits p-deleted (deleted upstream), and omits poll %.
    let signed_out_poll = post_item(
        "p-pub",
        "public poll",
        json!({"pollRenderer": {
            "type": "POLL_TYPE_TEXT",
            "choices": [{"text": {"runs": [{"text": "Yes"}]}}],
            "totalVotes": {"simpleText": "50 votes"}
        }}),
    );
    f.apply_first(json!([signed_out_poll]), at(60), &mut images, &|| false);

    // Members-only post and deleted post remain completely intact.
    assert_eq!(f.post_entry("p-mem").record.audience, Audience::Members);
    assert!(f.post_dir("p-mem").join(image_name(JPEG_A)).is_file());
    assert_eq!(f.post_entry("p-deleted").record.body[0].text, "soon gone");
    // Public poll keeps its saved signed-in percentage with no spurious edit.
    let pub_entry = f.post_entry("p-pub");
    assert!(pub_entry.history.is_empty());
    let PostAttachment::Poll { choices, .. } = &pub_entry.record.attachments[0] else {
        panic!();
    };
    assert_eq!(choices[0].percentage.as_deref(), Some("70%"));
    f.assert_rescan_clean();
}

#[test]
fn exit_between_two_images_saves_first_and_resumes_only_second() {
    let f = Fixture::new();
    let stopped = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stopped);
    let mut images = FakeImages::new([
        ("https://yt3.ggpht.com/one=s0", JPEG_A),
        ("https://yt3.ggpht.com/two=s0", PNG_C),
    ]);
    // Simulate process exit right after the first image is fetched.
    images.on_fetch = Some(Box::new(move |_| {
        stop_flag.store(true, Ordering::Relaxed);
    }));
    let items = json!([post_item(
        "p-two",
        "two images",
        json!({"postMultiImageRenderer": {"images": [
            image_renderer("https://yt3.ggpht.com/one=s512"),
            image_renderer("https://yt3.ggpht.com/two=s512")
        ]}})
    )]);
    f.apply_first(items, at(0), &mut images, &|| {
        stopped.load(Ordering::Relaxed)
    });

    assert_eq!(images.fetched, ["https://yt3.ggpht.com/one=s0"]);
    let entry = f.post_entry("p-two");
    assert!(entry.history.is_empty());
    let dir = f.post_dir("p-two");
    assert!(dir.join(image_name(JPEG_A)).is_file());
    assert!(!dir.join(image_name(PNG_C)).exists());
    let [PostAttachment::Image(first), PostAttachment::Image(second)] =
        &entry.record.attachments[..]
    else {
        panic!("{entry:?}");
    };
    assert_eq!(first.file.as_deref(), Some(image_name(JPEG_A).as_str()));
    assert_eq!(second.file, None);
    f.assert_rescan_clean();

    // Reopen Archive and Workspace to simulate a fresh launch after exit.
    let Fixture {
        archive,
        workspace,
        dir,
        ..
    } = f;
    let archive_path = dir.path().join("archive");
    let db_path = dir.path().join("workspace.db");
    let post_id = entry.record.id();
    drop((archive, workspace));

    let archive = Mutex::new(Archive::open(&archive_path).unwrap());
    let mut ws = Workspace::open(&db_path).unwrap();
    ws.recover_post_image_jobs(at(10)).unwrap();
    let workspace = Mutex::new(ws);
    let backoff = Mutex::default();

    let mut resumed_images = FakeImages::new([
        ("https://yt3.ggpht.com/one=s0", JPEG_A),
        ("https://yt3.ggpht.com/two=s0", PNG_C),
    ]);
    let next = run_next_image_job(&archive, &workspace, &backoff, &mut resumed_images, || {
        at(10)
    })
    .unwrap();
    assert!(matches!(next, ImageJobNext::Ran(job) if job.state == State::Done));
    assert_eq!(
        run_next_image_job(&archive, &workspace, &backoff, &mut resumed_images, || {
            at(10)
        })
        .unwrap(),
        ImageJobNext::Idle
    );
    // Only the second image was fetched after restart; the first was never fetched again.
    assert_eq!(resumed_images.fetched, ["https://yt3.ggpht.com/two=s0"]);
    let entry = archive.lock().unwrap().catalog().posts[&post_id].clone();
    assert!(entry.history.is_empty());
    let dir = archive.lock().unwrap().root().join(&entry.folder);
    assert!(dir.join(image_name(JPEG_A)).is_file());
    assert!(dir.join(image_name(PNG_C)).is_file());
    let [PostAttachment::Image(first), PostAttachment::Image(second)] =
        &entry.record.attachments[..]
    else {
        panic!("{entry:?}");
    };
    assert_eq!(first.file.as_deref(), Some(image_name(JPEG_A).as_str()));
    assert_eq!(second.file.as_deref(), Some(image_name(PNG_C).as_str()));
}

#[test]
fn failed_images_save_body_and_retry_under_retries_row() {
    let f = Fixture::new();
    let mut images = FakeImages::new([("https://yt3.ggpht.com/ok=s0", JPEG_A)]);
    images.set_err(
        "https://yt3.ggpht.com/gone=s0",
        ImageError::Unavailable(404),
    );
    images.set_err(
        "https://yt3.ggpht.com/flaky=s0",
        ImageError::Transient("503".into()),
    );
    f.apply_first(
        json!([
            post_item(
                "p-mixed",
                "body kept",
                json!({"postMultiImageRenderer": {"images": [
                    image_renderer("https://yt3.ggpht.com/gone=s512"),
                    image_renderer("https://yt3.ggpht.com/ok=s512")
                ]}})
            ),
            post_item(
                "p-flaky",
                "flaky",
                image_renderer("https://yt3.ggpht.com/flaky=s512")
            )
        ]),
        at(0),
        &mut images,
        &|| false,
    );
    // Both posts saved with their bodies, and the succeeded image saved too.
    assert_eq!(f.post_entry("p-mixed").record.body[0].text, "body kept");
    assert!(f.post_dir("p-mixed").join(image_name(JPEG_A)).is_file());
    assert_eq!(f.post_entry("p-flaky").record.body[0].text, "flaky");

    let mixed_id = f.post_entry("p-mixed").record.id();
    let flaky_id = f.post_entry("p-flaky").record.id();

    // Unavailable (404) retries at +1h, +24h, +72h from first failure, then ends.
    let gone_job = f
        .workspace
        .lock()
        .unwrap()
        .post_image_job(mixed_id, "https://yt3.ggpht.com/gone")
        .unwrap()
        .unwrap();
    assert_eq!(gone_job.state, State::Waiting);
    assert_eq!(gone_job.failure, Some(Failure::Unavailable));
    assert_eq!(gone_job.at, Some(at(3600)));

    // Flaky (503) retries after ~5m (within 20% jitter: 4m..6m).
    let flaky_job = f
        .workspace
        .lock()
        .unwrap()
        .post_image_job(flaky_id, "https://yt3.ggpht.com/flaky")
        .unwrap()
        .unwrap();
    assert_eq!(flaky_job.state, State::Waiting);
    assert_eq!(flaky_job.failure, Some(Failure::Other));
    let flaky_at = flaky_job.at.unwrap();
    assert!(
        flaky_at >= at(240) && flaky_at <= at(360),
        "expected 5m ±20%, got {flaky_at}"
    );

    // Flaky recovers on retry and saves in place with no history entry.
    images.set_ok("https://yt3.ggpht.com/flaky=s0", PNG_C);
    let next = run_next_image_job(&f.archive, &f.workspace, &f.backoff, &mut images, || {
        flaky_at
    })
    .unwrap();
    assert!(
        matches!(next, ImageJobNext::Ran(job) if job.post == flaky_id && job.state == State::Done)
    );
    assert!(f.post_entry("p-flaky").history.is_empty());
    assert!(f.post_dir("p-flaky").join(image_name(PNG_C)).is_file());

    // Drive the 404 image through its remaining 1h, 24h, 72h slots until it ends.
    for hour in [1, 24, 72] {
        let now = at(hour * 3600);
        let ran =
            run_next_image_job(&f.archive, &f.workspace, &f.backoff, &mut images, || now).unwrap();
        let ImageJobNext::Ran(job) = ran else {
            panic!("expected run at +{hour}h, got {ran:?}");
        };
        if hour == 72 {
            assert_eq!(job.state, State::Ended);
        } else {
            assert_eq!(job.state, State::Waiting);
        }
    }

    // Seeing the post again on a later scan never resets the ended image job's budget.
    images.fetched.clear();
    f.apply_first(
        json!([post_item(
            "p-mixed",
            "body kept",
            json!({"postMultiImageRenderer": {"images": [
                image_renderer("https://yt3.ggpht.com/gone=s512"),
                image_renderer("https://yt3.ggpht.com/ok=s512")
            ]}})
        )]),
        at(80 * 3600),
        &mut images,
        &|| false,
    );
    assert!(images.fetched.is_empty());
    assert_eq!(
        f.workspace
            .lock()
            .unwrap()
            .post_image_job(mixed_id, "https://yt3.ggpht.com/gone")
            .unwrap()
            .unwrap()
            .state,
        State::Ended
    );
    f.assert_rescan_clean();
}

#[test]
fn rate_limited_image_backs_off_without_spending_attempt() {
    let f = Fixture::new();
    let mut images = FakeImages::new([]);
    images.set_err("https://yt3.ggpht.com/lim=s0", ImageError::Limited(429));
    f.apply_first(
        json!([post_item(
            "p-lim",
            "limited",
            image_renderer("https://yt3.ggpht.com/lim=s512")
        )]),
        at(0),
        &mut images,
        &|| false,
    );
    let id = f.post_entry("p-lim").record.id();
    let job = f
        .workspace
        .lock()
        .unwrap()
        .post_image_job(id, "https://yt3.ggpht.com/lim")
        .unwrap()
        .unwrap();
    assert_eq!(job.attempts, 0);
    assert_eq!(job.state, State::Waiting);
    let until = f.backoff.lock().unwrap().until(at(0)).unwrap();
    assert_eq!(until, at(0) + SignedDuration::from_mins(15));

    // Before backoff ends, runner waits without sending a request.
    images.fetched.clear();
    let waited =
        run_next_image_job(&f.archive, &f.workspace, &f.backoff, &mut images, || at(60)).unwrap();
    assert_eq!(waited, ImageJobNext::At(until));
    assert!(images.fetched.is_empty());

    // Once backoff ends, image succeeds and clears backoff.
    images.set_ok("https://yt3.ggpht.com/lim=s0", BIN_F);
    let ran =
        run_next_image_job(&f.archive, &f.workspace, &f.backoff, &mut images, || until).unwrap();
    assert!(matches!(ran, ImageJobNext::Ran(job) if job.state == State::Done));
    assert_eq!(f.backoff.lock().unwrap().until(until), None);
    assert!(f.post_dir("p-lim").join(image_name(BIN_F)).is_file());
    f.assert_rescan_clean();
}

#[test]
fn collects_multiple_pages_including_empty_page_from_local_http_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let browse_url = format!("{base}/browse");

    let page1 = tab(json!([
        post_item("p-1", "first page", image_renderer(&format!("{base}/img/a=s288"))),
        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "tok-empty"}}}}
    ]));
    // Empty page that still carries a continuation token (observed in P23).
    let page2 = continuation(json!([
        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "tok-last"}}}}
    ]));
    let page3 = continuation(json!([post_item(
        "p-2",
        "third page",
        image_renderer(&format!("{base}/img/b=s288"))
    )]));

    let served = Arc::new(AtomicUsize::new(0));
    let served_clone = Arc::clone(&served);
    let page1_server = page1.clone();
    let server = thread::spawn(move || {
        // Expect 3 browse POSTs + 2 image GETs = 5 requests.
        for _ in 0..5 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_len];
            if content_len > 0 {
                reader.read_exact(&mut body).unwrap();
            }
            served_clone.fetch_add(1, Ordering::Relaxed);
            let path = request_line.split_whitespace().nth(1).unwrap_or("");
            let (status, content_type, payload): (&str, &str, &[u8]) = if path == "/browse" {
                let req: Value = serde_json::from_slice(&body).unwrap();
                match req.get("continuation").and_then(Value::as_str) {
                    None => ("200 OK", "application/json", page1_server.as_bytes()),
                    Some("tok-empty") => ("200 OK", "application/json", page2.as_bytes()),
                    Some("tok-last") => ("200 OK", "application/json", page3.as_bytes()),
                    other => panic!("unexpected continuation: {other:?}"),
                }
            } else if path == "/img/a=s0" {
                ("200 OK", "image/jpeg", JPEG_A)
            } else if path == "/img/b=s0" {
                ("200 OK", "image/png", PNG_C)
            } else {
                ("404 Not Found", "text/plain", b"not found")
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            )
            .unwrap();
            stream.write_all(payload).unwrap();
        }
    });

    let f = Fixture::new();
    let agent: ureq::Agent = ureq::Agent::new_with_defaults();
    let mut images = HttpImages::with_allowed_prefixes(vec![format!("{base}/")]);
    let mut scan = PageScan::all_pages(f.channel, f.source.clone());
    let mut pages = 0;
    while let Some(req) = scan.next_request() {
        let resp = agent
            .post(&browse_url)
            .content_type("application/json")
            .send(req.body().to_string())
            .unwrap()
            .into_body()
            .read_to_string()
            .unwrap();
        let outcome = scan
            .apply_page(
                &resp,
                at(pages * 30),
                &mut images,
                &f.archive,
                &f.workspace,
                &f.backoff,
                &|| false,
            )
            .unwrap();
        if pages == 1 {
            assert_eq!(outcome.observed, 0);
            assert!(outcome.has_more);
        }
        pages += 1;
    }
    server.join().unwrap();
    assert_eq!(pages, 3);
    assert_eq!(served.load(Ordering::Relaxed), 5);
    assert!(f.post_dir("p-1").join(image_name(JPEG_A)).is_file());
    assert!(f.post_dir("p-2").join(image_name(PNG_C)).is_file());
    f.assert_rescan_clean();

    let mut no_images = FakeImages::new([]);
    let outcome = PageScan::first_page(f.channel, f.source.clone())
        .apply_page(
            &page1,
            at(120),
            &mut no_images,
            &f.archive,
            &f.workspace,
            &f.backoff,
            &|| false,
        )
        .unwrap();
    assert_eq!(
        (
            outcome.observed,
            outcome.created,
            outcome.updated,
            outcome.skipped
        ),
        (1, 0, 0, 0)
    );
    assert!(no_images.fetched.is_empty());
}

#[test]
fn replaced_image_failure_and_429_defer_save_and_back_off_once() {
    let f = Fixture::new();
    let mut images = FakeImages::new([
        ("https://yt3.ggpht.com/img1=s0", JPEG_A),
        ("https://yt3.ggpht.com/img2=s0", JPEG_B),
        ("https://yt3.ggpht.com/img2-same=s0", JPEG_B),
    ]);
    images.set_err(
        "https://yt3.ggpht.com/img1-err=s0",
        ImageError::Transient("HTTP 503".into()),
    );
    images.set_err(
        "https://yt3.ggpht.com/img1-lim=s0",
        ImageError::Limited(429),
    );
    images.set_err(
        "https://yt3.ggpht.com/img2-lim=s0",
        ImageError::Limited(429),
    );
    let multi = |u1: &str, u2: &str| json!({"postMultiImageRenderer": {"images": [image_renderer(u1), image_renderer(u2)]}});
    f.apply_first(
        json!([post_item(
            "p-rep",
            "two photos",
            multi(
                "https://yt3.ggpht.com/img1=s288",
                "https://yt3.ggpht.com/img2=s288"
            )
        )]),
        at(0),
        &mut images,
        &|| false,
    );
    assert!(f.post_entry("p-rep").history.is_empty());

    // One replaced image fails transiently and the other matches old bytes: no speculative history.
    images.fetched.clear();
    f.apply_first(
        json!([post_item(
            "p-rep",
            "two photos",
            multi(
                "https://yt3.ggpht.com/img1-err=s288",
                "https://yt3.ggpht.com/img2-same=s288"
            )
        )]),
        at(60),
        &mut images,
        &|| false,
    );
    assert!(f.post_entry("p-rep").history.is_empty());

    // First replaced image returns 429: backs off once (15m) and stops before the second image.
    images.fetched.clear();
    f.apply_first(
        json!([post_item(
            "p-rep",
            "two photos",
            multi(
                "https://yt3.ggpht.com/img1-lim=s288",
                "https://yt3.ggpht.com/img2-lim=s288"
            )
        )]),
        at(120),
        &mut images,
        &|| false,
    );
    assert_eq!(images.fetched, ["https://yt3.ggpht.com/img1-lim=s0"]);
    assert_eq!(
        f.backoff.lock().unwrap().until(at(120)),
        Some(at(120) + SignedDuration::from_mins(15))
    );
    assert!(f.post_entry("p-rep").history.is_empty());
    f.assert_rescan_clean();
}

#[test]
fn readded_image_url_reuses_history_file_without_refetching() {
    let f = Fixture::new();
    let mut images = FakeImages::new([
        ("https://yt3.ggpht.com/img1=s0", JPEG_A),
        ("https://yt3.ggpht.com/img2=s0", JPEG_B),
    ]);
    f.apply_first(
        json!([post_item(
            "p-readd",
            "photo",
            image_renderer("https://yt3.ggpht.com/img1=s288")
        )]),
        at(0),
        &mut images,
        &|| false,
    );
    f.apply_first(
        json!([post_item(
            "p-readd",
            "photo",
            image_renderer("https://yt3.ggpht.com/img2=s288")
        )]),
        at(60),
        &mut images,
        &|| false,
    );
    assert_eq!(f.post_entry("p-readd").history.len(), 1);

    // Edit back to img1: reuses the on-disk file from history without fetching again.
    images.fetched.clear();
    f.apply_first(
        json!([post_item(
            "p-readd",
            "photo",
            image_renderer("https://yt3.ggpht.com/img1=s800")
        )]),
        at(120),
        &mut images,
        &|| false,
    );
    assert!(images.fetched.is_empty());
    let entry = f.post_entry("p-readd");
    assert_eq!(entry.history.len(), 2);
    assert!(matches!(
        &entry.record.attachments[0],
        PostAttachment::Image(img) if img.file.as_deref() == Some(image_name(JPEG_A).as_str())
    ));
    f.assert_rescan_clean();
}

#[test]
fn apply_page_stopped_early_preserves_continuation_token() {
    let f = Fixture::new();
    let mut images = FakeImages::new([]);
    let page = tab(json!([
        post_item("p-s1", "first", Value::Null),
        post_item("p-s2", "second", Value::Null),
        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "tok-2"}}}}
    ]));
    let stop_flag = AtomicBool::new(false);
    let calls = AtomicUsize::new(0);
    let mut scan = PageScan::all_pages(f.channel, f.source.clone());
    let outcome = scan
        .apply_page(
            &page,
            at(0),
            &mut images,
            &f.archive,
            &f.workspace,
            &f.backoff,
            &|| {
                // Allow first post, then stop before second post.
                let n = calls.fetch_add(1, Ordering::Relaxed);
                if n >= 1 {
                    stop_flag.store(true, Ordering::Relaxed);
                }
                stop_flag.load(Ordering::Relaxed)
            },
        )
        .unwrap();
    assert_eq!(outcome.created, 1);
    assert!(outcome.has_more);
    assert!(!scan.is_done());
    assert!(matches!(
        scan.next_request(),
        Some(super::collect::BrowseRequest::First { .. })
    ));

    // The page again, then the next one: positions and neighbors count the listing once.
    scan.apply_page(
        &page,
        at(5),
        &mut images,
        &f.archive,
        &f.workspace,
        &f.backoff,
        &|| false,
    )
    .unwrap();
    scan.apply_page(
        &continuation(json!([post_item("p-s3", "third", Value::Null)])),
        at(10),
        &mut images,
        &f.archive,
        &f.workspace,
        &f.backoff,
        &|| false,
    )
    .unwrap();
    assert!(scan.is_done());
    let read =
        |id: &str| serde_json::to_value(f.post_entry(id).record).unwrap()["first_read"].take();
    let (first, second, third) = (read("p-s1"), read("p-s2"), read("p-s3"));
    assert_eq!(first["position"], 0);
    assert_eq!(first.get("after"), None);
    assert_eq!(second["position"], 1);
    assert_eq!(second["after"], "p-s1");
    assert_eq!(third["position"], 2);
    assert_eq!(third["after"], "p-s2");
    assert_eq!(first["id"], third["id"]);
    assert_eq!(first["started"], third["started"]);
}
