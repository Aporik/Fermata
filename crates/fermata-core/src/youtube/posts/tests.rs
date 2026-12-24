use serde_json::{Value, json};

use super::*;
use crate::archive::TimeUnit;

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
            {"text": "v", "navigationEndpoint": {"watchEndpoint": {"videoId": "vid1", "startTimeSeconds": 5}}},
            {"text": "#tag", "navigationEndpoint": {
                "commandMetadata": {"webCommandMetadata": {"url": "/hashtag/t%C3%A4g"}},
                "browseEndpoint": {"browseId": "FEhashtag", "params": "p"}}},
            {"text": "list", "navigationEndpoint": {"browseEndpoint": {"browseId": "VLPLlist"}}},
            {"text": "short", "navigationEndpoint": {"reelWatchEndpoint": {"videoId": "short1"}}}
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
        "choices": [{"text": {"runs": [{"text": "A"}]}, "image": {"thumbnails": [{"url": "https://yt3.ggpht.com/a=s288"}]},
                     "votePercentageIfSelected": {"simpleText": "61%"},
                     "votePercentageIfNotSelected": {"simpleText": "60%"}, "voteRatioIfNotSelected": 0.6},
                    {"text": {"runs": [{"text": "B"}]}}],
        "totalVotes": {"simpleText": "1.2K votes"}, "type": "POLL_TYPE_IMAGE"}}),
    );
    post_renderer = json!({"postRenderer": post_renderer["backstagePostRenderer"].clone()});
    let items = json!([
        {"backstagePostThreadRenderer": {"post": renderer("p1", image("https://yt3.ggpht.com/abc"))}},
        members,
        post_renderer,
        {"sharedPostRenderer": {"postId": "p4", "content": {"runs": [{"text": "look"}]},
            "displayName": {"runs": [{"text": "Reposter", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCreposter"}}}]},
            "endpoint": {"browseEndpoint": {"browseId": "UCreposter"}},
            "publishedTimeText": {"runs": [{"text": "shared 2 weeks ago"}]},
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
        p1.body[5],
        Run {
            text: "#tag".into(),
            hashtag: Some("täg".into()),
            ..Run::default()
        }
    );
    assert_eq!(
        p1.body[6],
        Run {
            text: "list".into(),
            playlist: Some("PLlist".into()),
            ..Run::default()
        }
    );
    assert_eq!(p1.body[7].video.as_deref(), Some("short1"));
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
            id: Some("vid2".into()),
            title: "T".into()
        })
    );

    let Some(Attachment::Poll {
        kind,
        choices,
        total_votes,
    }) = &p3.attachment
    else {
        panic!()
    };
    assert_eq!(*kind, PollKind::Image);
    assert_eq!(
        choices[..],
        [
            Choice {
                text: "A".into(),
                image: Some(Image {
                    url: "https://yt3.ggpht.com/a=s0".into()
                }),
                percentage: Some("60%".into())
            },
            Choice {
                text: "B".into(),
                image: None,
                percentage: None
            }
        ]
    );
    assert_eq!(total_votes.as_deref(), Some("1.2K votes"));

    let Some(Attachment::Repost(original)) = &p4.attachment else {
        panic!()
    };
    assert_eq!(p4.body[0].text, "look");
    assert_eq!(p4.author.as_deref(), Some("UCreposter"));
    assert_eq!(
        p4.published,
        Some(Published::Approximate {
            ago: 2,
            unit: TimeUnit::Week,
            observed: seen()
        })
    );
    assert_eq!(original.author.as_deref(), Some("UCauthor"));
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
        json!({"futureRenderer": {"question": "q", "trackingParams": "t",
        "options": [{"text": "a", "clickTrackingParams": "c"}]}})
    )]);
    let page = first(&tab("/@c/posts", items), seen()).unwrap();
    assert_eq!(
        page.posts[0].attachment,
        Some(Attachment::Unknown {
            kind: "futureRenderer".into(),
            content: json!({"futureRenderer": {"question": "q", "options": [{"text": "a"}]}}),
        })
    );
}

#[test]
fn an_unknown_attachment_is_named_past_a_leading_tracking_key() {
    let items = json!([renderer(
        "p1",
        json!({"trackingParams": "t", "futureRenderer": {"question": "q"}, "extra": 1})
    )]);
    let page = first(&tab("/@c/posts", items), seen()).unwrap();
    assert_eq!(
        page.posts[0].attachment,
        Some(Attachment::Unknown {
            kind: "futureRenderer".into(),
            content: json!({"futureRenderer": {"question": "q"}, "extra": 1}),
        })
    );
}

#[test]
fn an_unreadable_attachment_keeps_its_post_and_the_page() {
    let playlist = json!({"playlistRenderer": {"title": {"simpleText": "x"}}});
    let shared = json!({"sharedPostRenderer": {
        "postId": "p3",
        "content": {"runs": [{"text": "look"}]},
        "originalPost": {"backstagePostRenderer": {"contentText": {"runs": []}}}
    }});
    let items = json!([
        renderer("p1", playlist.clone()),
        shared,
        renderer("p2", json!(null))
    ]);
    let page = first(&tab("/@c/posts", items), seen()).unwrap();
    let ids: Vec<_> = page.posts.iter().map(|post| post.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p3", "p2"]);
    assert_eq!(
        page.posts[0].attachment,
        Some(Attachment::Unknown {
            kind: "playlistRenderer".into(),
            content: playlist
        })
    );
    assert!(matches!(
        &page.posts[1].attachment,
        Some(Attachment::Unknown { kind, .. }) if kind == "originalPost"
    ));
}

#[test]
fn reads_an_unavailable_video_a_quiz_and_a_playlist() {
    let quiz_raw = json!({"quizRenderer": {
        "choices": [
            {"text": {"runs": [{"text": "A"}]}, "explanation": {"runs": [{"text": "why"}]}, "isCorrect": true},
            {"text": {"runs": [{"text": "B"}]}, "isCorrect": false}],
        "totalVotes": {"simpleText": "3K answered"}, "type": "POLL_TYPE_TEXT"}});
    let playlist_raw = json!({"playlistRenderer": {
        "playlistId": "PLlist", "title": {"simpleText": "L"}, "videoCount": "12",
        "videos": [{"childVideoRenderer": {"videoId": "vid3", "title": {"simpleText": "V"}}}]}});
    let items = json!([
        renderer(
            "p1",
            json!({"videoRenderer": {
            "title": {"simpleText": "This video isn't publicly available"},
            "thumbnail": {"thumbnails": [{"url": "https://i.ytimg.com/img/no_thumbnail.jpg"}]}}})
        ),
        renderer("p2", quiz_raw.clone()),
        renderer("p3", playlist_raw.clone())
    ]);
    let page = first(&tab("/@c/posts", items), seen()).unwrap();
    let attachments: Vec<_> = page.posts.into_iter().map(|post| post.attachment).collect();
    assert_eq!(
        attachments,
        [
            Some(Attachment::Video {
                id: None,
                title: "This video isn't publicly available".into()
            }),
            Some(Attachment::Quiz {
                choices: vec![
                    QuizChoice {
                        text: "A".into(),
                        explanation: Some("why".into()),
                        correct: true
                    },
                    QuizChoice {
                        text: "B".into(),
                        explanation: None,
                        correct: false
                    }
                ],
                total_answers: Some("3K answered".into()),
                raw: quiz_raw,
            }),
            Some(Attachment::Playlist {
                id: "PLlist".into(),
                title: "L".into(),
                raw: playlist_raw,
            })
        ]
    );
}

#[test]
fn only_a_uc_browse_id_is_a_channel() {
    let runs = [
        json!({"text": "#a", "navigationEndpoint": {"browseEndpoint": {"browseId": "FEhashtag"}}}),
        json!({"text": "x", "navigationEndpoint": {"browseEndpoint": {"browseId": "FEother"}}}),
        json!({"text": "y", "navigationEndpoint": {"browseEndpoint": {"browseId": "VL"}}}),
    ];
    let [hashtag, other, empty] = runs.map(|value| run(&value));
    assert_eq!(hashtag.hashtag.as_deref(), Some("a"));
    for run in [hashtag, other, empty] {
        assert_eq!((run.channel, run.playlist), (None, None));
    }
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

    let actions = json!({"onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [
        {"backstagePostThreadRenderer": {"post": renderer("p10", json!(null))}}
    ]}}]})
    .to_string();
    assert_eq!(next(&actions, seen()).unwrap().posts[0].id, "p10");
}

#[test]
fn an_empty_page_with_a_continuation_is_not_the_end() {
    let more = json!({"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "t2"}}}});
    let page = first(&tab("/@c/posts", json!([more.clone()])), seen()).unwrap();
    assert_eq!(
        page,
        Page {
            posts: vec![],
            next: Some("t2".into())
        }
    );
    let body = json!({"onResponseReceivedEndpoints": [{"appendContinuationItemsAction": {
        "continuationItems": [more], "targetId": "backstage-item-section"}}]})
    .to_string();
    assert_eq!(next(&body, seen()).unwrap().next.as_deref(), Some("t2"));
}

#[test]
fn a_plus_in_a_redirect_is_a_space() {
    assert_eq!(
        destination("https://www.youtube.com/redirect?q=https%3A%2F%2Fexample.org%2Fa+b%2Bc"),
        Some("https://example.org/a b+c".into())
    );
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

fn with(attachment: Attachment) -> Post {
    Post {
        attachment: Some(attachment),
        ..with_images(&[])
    }
}

#[test]
fn poll_counts_alone_are_no_edit() {
    let poll = |kind: PollKind, percentage: Option<&str>, text: &str, image: &str| {
        with(Attachment::Poll {
            kind,
            choices: vec![Choice {
                text: text.into(),
                image: Some(Image::new(image)),
                percentage: percentage.map(Into::into),
            }],
            total_votes: percentage.map(Into::into),
        })
    };
    let saved = poll(
        PollKind::Image,
        Some("10%"),
        "A",
        "https://yt3.ggpht.com/a=s288",
    );
    let same = [
        poll(
            PollKind::Image,
            Some("90%"),
            "A",
            "https://yt3.ggpht.com/a=s800-c",
        ),
        poll(PollKind::Image, None, "A", "https://yt3.ggpht.com/a"),
    ];
    for observed in &same {
        assert!(!edited(&saved, observed));
    }
    let changed = [
        poll(PollKind::Image, Some("10%"), "B", "https://yt3.ggpht.com/a"),
        poll(PollKind::Image, Some("10%"), "A", "https://yt3.ggpht.com/b"),
        poll(PollKind::Text, Some("10%"), "A", "https://yt3.ggpht.com/a"),
    ];
    for observed in &changed {
        assert!(edited(&saved, observed));
    }
}

#[test]
fn a_linked_video_going_unavailable_is_no_edit() {
    let video = |id: Option<&str>, title: &str| {
        with(Attachment::Video {
            id: id.map(Into::into),
            title: title.into(),
        })
    };
    let saved = video(Some("vid1"), "T");
    assert!(!edited(
        &saved,
        &video(None, "This video isn't publicly available")
    ));
    assert!(!edited(&saved, &video(Some("vid1"), "Renamed")));
    assert!(!edited(&video(None, "gone"), &saved));
    assert!(edited(&saved, &video(Some("vid2"), "T")));
    assert!(edited(&saved, &with_images(&[])));
}

#[test]
fn quiz_and_playlist_edits() {
    let quiz = |correct: bool, total: &str| {
        with(Attachment::Quiz {
            choices: vec![QuizChoice {
                text: "A".into(),
                explanation: None,
                correct,
            }],
            total_answers: Some(total.into()),
            raw: Value::Null,
        })
    };
    assert!(!edited(
        &quiz(true, "1K answered"),
        &quiz(true, "2K answered")
    ));
    assert!(edited(
        &quiz(true, "1K answered"),
        &quiz(false, "1K answered")
    ));

    let playlist = |id: &str, title: &str| {
        with(Attachment::Playlist {
            id: id.into(),
            title: title.into(),
            raw: Value::Null,
        })
    };
    assert!(!edited(&playlist("PL1", "A"), &playlist("PL1", "B")));
    assert!(edited(&playlist("PL1", "A"), &playlist("PL2", "A")));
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

#[test]
fn external_url_with_redirect_in_query_is_not_unwrapped() {
    let url = "https://example.org/page?ref=youtube.com/redirect?q=https%3A%2F%2Fevil.example";
    let post = json!({"backstagePostRenderer": {
        "postId": "p-redir",
        "contentText": {"runs": [{
            "text": "link",
            "navigationEndpoint": {"urlEndpoint": {"url": url}}
        }]}
    }});
    let page = first(&tab("/@c/posts", json!([post])), seen()).unwrap();
    assert_eq!(page.posts[0].body[0].url.as_deref(), Some(url));
}
