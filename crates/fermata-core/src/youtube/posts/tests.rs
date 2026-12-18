use serde_json::{Value, json};

use super::*;

fn seen() -> Timestamp {
    "2026-12-01T00:00:00Z".parse().unwrap()
}

fn tab(url: &str, items: Value) -> String {
    json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs": [
        {"tabRenderer": {"selected": false, "endpoint": {"commandMetadata": {"webCommandMetadata": {"url": "/@c/videos"}}}}},
        {"tabRenderer": {"selected": true,
            "endpoint": {"commandMetadata": {"webCommandMetadata": {"url": url}}},
            "content": {"sectionListRenderer": {"contents": [{"itemSectionRenderer": {"contents": items}}]}}}}
    ]}}})
    .to_string()
}

fn image(url: &str) -> Value {
    json!({"backstageImageRenderer": {"image": {"thumbnails": [
        {"url": format!("{url}=s288")}, {"url": format!("{url}=s1080-c-fcrop64=1,00ff")}
    ]}}})
}

fn renderer(id: &str, attachment: Value) -> Value {
    json!({"backstagePostRenderer": {
        "postId": id,
        "authorEndpoint": {"browseEndpoint": {"browseId": "UCauthor"}},
        "contentText": {"runs": [
            {"text": "plain "},
            {"text": "loud", "bold": true, "italics": true},
            {"text": "example.org/a...", "navigationEndpoint": {"urlEndpoint": {
                "url": "https://www.youtube.com/redirect?event=post&redir_token=SECRET&q=https%3A%2F%2Fexample.org%2Fa%3Fb%3D1"}}},
            {"text": "@c", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCother"}}},
            {"text": "v", "navigationEndpoint": {"watchEndpoint": {"videoId": "vid1"}}}
        ]},
        "publishedTimeText": {"runs": [{"text": "3 days ago"}]},
        "backstageAttachment": attachment,
        "trackingParams": "x"
    }})
}

#[test]
fn reads_a_first_page_with_every_renderer() {
    let mut members = renderer(
        "p2",
        json!({"videoRenderer": {"videoId": "vid2", "title": {"runs": [{"text": "T"}]}}}),
    );
    members["backstagePostRenderer"]["sponsorsOnlyBadge"] = json!({});
    let mut post_renderer = renderer(
        "p3",
        json!({"pollRenderer": {
        "choices": [{"text": {"runs": [{"text": "A"}]}, "votePercentage": {"simpleText": "60%"}},
                    {"text": {"runs": [{"text": "B"}]}, "votePercentage": {"simpleText": "40%"}}],
        "totalVotes": {"simpleText": "10 votes"}}}),
    );
    post_renderer = json!({"postRenderer": post_renderer["backstagePostRenderer"].clone()});
    let items = json!([
        {"backstagePostThreadRenderer": {"post": renderer("p1", image("https://yt3.ggpht.com/abc"))}},
        members,
        post_renderer,
        {"sharedPostRenderer": {"postId": "p4", "content": {"runs": [{"text": "look"}]},
            "endpoint": {"browseEndpoint": {"browseId": "UCauthor"}},
            "originalPost": renderer("p0", json!({"postMultiImageRenderer": {"images": [image("//yt3.ggpht.com/one"), image("//yt3.ggpht.com/two")]}}))}},
        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "next1"}}}}
    ]);
    let page = first(&tab("/@c/posts", items), seen()).unwrap();
    assert_eq!(page.next.as_deref(), Some("next1"));
    let [p1, p2, p3, p4] = &page.posts[..] else {
        panic!("{page:?}")
    };

    assert_eq!(p1.id, "p1");
    assert_eq!(p1.author.as_deref(), Some("UCauthor"));
    assert!(!p1.members_only);
    assert_eq!(
        p1.published,
        Some(Published::Approximate {
            ago: 3,
            unit: TimeUnit::Day,
            observed: seen()
        })
    );
    assert_eq!(
        p1.body[0],
        Run {
            text: "plain ".into(),
            ..Run::default()
        }
    );
    assert!(p1.body[1].bold && p1.body[1].italics);
    assert_eq!(p1.body[2].url.as_deref(), Some("https://example.org/a?b=1"));
    assert_eq!(p1.body[3].channel.as_deref(), Some("UCother"));
    assert_eq!(p1.body[4].video.as_deref(), Some("vid1"));
    assert_eq!(
        p1.attachment,
        Some(Attachment::Images(vec![Image {
            url: "https://yt3.ggpht.com/abc=s0".into()
        }]))
    );

    assert!(p2.members_only);
    assert_eq!(
        p2.attachment,
        Some(Attachment::Video {
            id: "vid2".into(),
            title: "T".into()
        })
    );

    let Some(Attachment::Poll {
        choices,
        total_votes,
    }) = &p3.attachment
    else {
        panic!()
    };
    assert_eq!(
        choices[0],
        Choice {
            text: "A".into(),
            percentage: Some("60%".into())
        }
    );
    assert_eq!(total_votes.as_deref(), Some("10 votes"));

    let Some(Attachment::Repost(original)) = &p4.attachment else {
        panic!()
    };
    assert_eq!(p4.body[0].text, "look");
    assert_eq!(original.id, "p0");
    let Some(Attachment::Images(images)) = &original.attachment else {
        panic!()
    };
    assert_eq!(images[1].url, "https://yt3.ggpht.com/two=s0");
    assert_eq!(images[1].identity(), "https://yt3.ggpht.com/two");
}

#[test]
fn keeps_an_unknown_attachment_without_tracking() {
    let items = json!([renderer(
        "p1",
        json!({"quizRenderer": {"question": "q", "trackingParams": "t",
        "options": [{"text": "a", "clickTrackingParams": "c"}]}})
    )]);
    let page = first(&tab("/@c/posts", items), seen()).unwrap();
    assert_eq!(
        page.posts[0].attachment,
        Some(Attachment::Unknown {
            kind: "quizRenderer".into(),
            content: json!({"quizRenderer": {"question": "q", "options": [{"text": "a"}]}}),
        })
    );
}

#[test]
fn an_unknown_attachment_is_named_past_a_leading_tracking_key() {
    let items = json!([renderer(
        "p1",
        json!({"trackingParams": "t", "quizRenderer": {"question": "q"}, "extra": 1})
    )]);
    let page = first(&tab("/@c/posts", items), seen()).unwrap();
    assert_eq!(
        page.posts[0].attachment,
        Some(Attachment::Unknown {
            kind: "quizRenderer".into(),
            content: json!({"quizRenderer": {"question": "q"}, "extra": 1}),
        })
    );
}

#[test]
fn an_unreadable_attachment_keeps_its_post_and_the_page() {
    let video = json!({"videoRenderer": {"title": {"simpleText": "x"}}});
    let shared = json!({"sharedPostRenderer": {
        "postId": "p3",
        "content": {"runs": [{"text": "look"}]},
        "originalPost": {"backstagePostRenderer": {"contentText": {"runs": []}}}
    }});
    let items = json!([
        renderer("p1", video.clone()),
        shared,
        renderer("p2", json!(null))
    ]);
    let page = first(&tab("/@c/posts", items), seen()).unwrap();
    let ids: Vec<_> = page.posts.iter().map(|post| post.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p3", "p2"]);
    assert_eq!(
        page.posts[0].attachment,
        Some(Attachment::Unknown {
            kind: "videoRenderer".into(),
            content: video
        })
    );
    assert!(matches!(
        &page.posts[1].attachment,
        Some(Attachment::Unknown { kind, .. }) if kind == "originalPost"
    ));
}

#[test]
fn an_edited_post_keeps_its_published_time() {
    let mut item = renderer("p1", json!(null));
    item["backstagePostRenderer"]["publishedTimeText"] =
        json!({"simpleText": "3 days ago (edited)"});
    let page = first(&tab("/@c/posts", json!([item])), seen()).unwrap();
    assert!(matches!(
        page.posts[0].published,
        Some(Published::Approximate { ago: 3, .. })
    ));
}

#[test]
fn a_selected_tab_without_a_url_is_an_error() {
    let body = json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs": [
        {"tabRenderer": {"selected": true}}
    ]}}})
    .to_string();
    assert!(first(&body, seen()).is_err());
}

#[test]
fn a_channel_without_posts_lists_nothing() {
    let page = first(&tab("/@c/featured", json!([{"anything": {}}])), seen()).unwrap();
    assert_eq!(page, Page::default());
}

#[test]
fn reads_a_continuation() {
    let body = json!({"onResponseReceivedEndpoints": [{"appendContinuationItemsAction": {"continuationItems": [
        {"backstagePostThreadRenderer": {"post": renderer("p9", json!(null))}}
    ]}}]})
    .to_string();
    let page = next(&body, seen()).unwrap();
    assert_eq!(page.posts[0].id, "p9");
    assert_eq!(page.next, None);
    assert!(next("{}", seen()).is_err());
}

#[test]
fn drops_links_that_are_not_web() {
    assert_eq!(destination("javascript:alert(1)"), None);
    assert_eq!(
        destination("https://www.youtube.com/redirect?q=ftp%3A%2F%2Fx&redir_token=t"),
        None
    );
}

fn with_images(urls: &[&str]) -> Post {
    let page = first(
        &tab(
            "/@c/posts",
            json!([renderer(
                "p1",
                json!({"postMultiImageRenderer": {
            "images": urls.iter().map(|url| image(url)).collect::<Vec<_>>()}})
            )]),
        ),
        seen(),
    )
    .unwrap();
    page.posts.into_iter().next().unwrap()
}

#[test]
fn edits_are_body_attachment_or_image_changes() {
    let saved = with_images(&["https://yt3.ggpht.com/one", "https://yt3.ggpht.com/two"]);

    let mut resized = saved.clone();
    let Some(Attachment::Images(images)) = &mut resized.attachment else {
        panic!()
    };
    images[0].url = "https://yt3.ggpht.com/one=s640-c".into();
    resized.members_only = true;
    resized.published = None;
    assert!(!edited(&saved, &resized));

    let replaced = with_images(&["https://yt3.ggpht.com/one", "https://yt3.ggpht.com/three"]);
    assert!(edited(&saved, &replaced));

    let mut body = saved.clone();
    body.body[0].text = "changed ".into();
    assert!(edited(&saved, &body));

    let mut removed = saved.clone();
    removed.attachment = None;
    assert!(edited(&saved, &removed));
}

#[test]
fn poll_counts_alone_are_no_edit() {
    let poll = |percentage: &str, text: &str| Post {
        attachment: Some(Attachment::Poll {
            choices: vec![Choice {
                text: text.into(),
                percentage: Some(percentage.into()),
            }],
            total_votes: Some(percentage.into()),
        }),
        ..with_images(&[])
    };
    assert!(!edited(&poll("10%", "A"), &poll("90%", "A")));
    assert!(edited(&poll("10%", "A"), &poll("10%", "B")));
}

#[test]
fn unknown_content_alone_is_no_edit() {
    let quiz = |kind: &str, votes: &str| Post {
        attachment: Some(Attachment::Unknown {
            kind: kind.into(),
            content: json!({kind: {"voteCount": votes}}),
        }),
        ..with_images(&[])
    };
    assert!(!edited(
        &quiz("quizRenderer", "10 votes"),
        &quiz("quizRenderer", "11 votes")
    ));
    assert!(edited(
        &quiz("quizRenderer", "10 votes"),
        &quiz("otherRenderer", "10 votes")
    ));
}
