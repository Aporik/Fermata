use std::fs;
use std::io::Write;

use serde_json::{Value, json};

use super::*;

fn text_item(id: &str, author: &str, runs: Value) -> Value {
    json!({ "liveChatTextMessageRenderer": {
        "id": id,
        "message": { "runs": runs },
        "authorName": { "simpleText": author },
        "timestampUsec": "1700000000000000",
    }})
}

fn add(item: Value) -> Value {
    json!({ "addChatItemAction": { "item": item, "clientId": "client" } })
}

/// One line as Fermata writes it.
fn line(ms: i64, actions: &[Value]) -> String {
    json!({ "replayChatItemAction": {
        "actions": actions,
        "videoOffsetTimeMsec": ms.to_string(),
    }})
    .to_string()
}

pub(super) fn say(id: &str, ms: i64) -> String {
    line(ms, &[add(text_item(id, "Viewer", json!([{ "text": id }])))])
}

fn write(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live_chat.json");
    fs::write(&path, lines.join("\n") + "\n").unwrap();
    (dir, path)
}

pub(super) fn ids(messages: &[ChatMessage]) -> Vec<&str> {
    messages.iter().map(|message| message.id.as_str()).collect()
}

#[test]
fn orders_lines_by_the_broadcast_clock_and_reads_a_window() {
    // A reopened realtime view appends older messages after newer ones.
    let (_dir, path) = write(&[
        say("b", 2_000),
        say("c", 3_000),
        say("a", 1_000),
        say("before", -4_000),
        say("d", 3_000),
    ]);
    let index = ChatIndex::open(&path).unwrap();
    assert_eq!(index.len(), 5);
    assert_eq!(index.position(-5_000), 0);
    assert_eq!(index.position(2_999), 3);
    assert_eq!(index.position(3_000), 5);
    assert_eq!(index.time(0), Some(-4_000));
    let all = index.read(0..99).unwrap();
    assert_eq!(ids(&all), ["before", "a", "b", "c", "d"]);
    assert_eq!(all[3].line, 3);
    assert_eq!(all[3].at, 3_000);
    assert_eq!(ids(&index.read(1..3).unwrap()), ["a", "b"]);
    assert!(index.read(7..9).unwrap().is_empty());
    assert!(index.heap_bytes() >= 5 * 16);
}

#[test]
fn skips_lines_that_add_nothing_or_cannot_be_read() {
    let ticker = line(
        500,
        &[
            json!({ "addLiveChatTickerItemAction": { "item": { "liveChatTickerPaidMessageItemRenderer": {
                "showItemEndpoint": { "showLiveChatItemEndpoint": { "renderer": text_item("x", "X", json!([])) } },
            }}}}),
        ],
    );
    let deletion = line(
        600,
        &[json!({ "markChatItemAsDeletedAction": { "targetItemId": "a" } })],
    );
    let quoted = line(
        700,
        &[json!({ "unknownAction": { "text": "\"addChatItemAction\": {}" } })],
    );
    let engagement = line(
        800,
        &[add(
            json!({ "liveChatViewerEngagementMessageRenderer": { "id": "welcome" } }),
        )],
    );
    let (_dir, path) = write(&[
        ticker,
        deletion,
        quoted,
        "{\"replayChatItemAction\": {\"actions\": [{\"addChatItemAction\": ".into(),
        String::new(),
        engagement,
        say("a", 900),
        "x".repeat(MAX_LINE + 10) + "\"addChatItemAction\":",
        say("b", 1_000),
    ]);
    let index = ChatIndex::open(&path).unwrap();
    // The engagement message is indexed, but yields nothing.
    assert_eq!(index.len(), 3);
    assert_eq!(ids(&index.read(0..3).unwrap()), ["a", "b"]);
}

#[test]
fn reads_yt_dlp_spacing_and_a_last_line_without_a_break() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live_chat.json");
    let mut file = fs::File::create(&path).unwrap();
    // Python's json.dumps writes a space after each colon and comma.
    write!(
        file,
        "{{\"replayChatItemAction\": {{\"actions\": [{{\"addChatItemAction\": {{\"item\": \
         {{\"liveChatTextMessageRenderer\": {{\"id\": \"a\", \"message\": {{\"runs\": \
         [{{\"text\": \"hi\"}}]}}}}}}}}}}], \"videoOffsetTimeMsec\": \"1500\"}}}}\r\n{}",
        say("b", 2_000)
    )
    .unwrap();
    drop(file);
    let index = ChatIndex::open(&path).unwrap();
    let messages = index.read(0..2).unwrap();
    assert_eq!(ids(&messages), ["a", "b"]);
    assert_eq!(messages[0].at, 1_500);
}

#[test]
fn renders_text_emoji_badges_paid_messages_and_memberships() {
    let badge = |icon: Option<&str>| match icon {
        Some(icon) => json!({ "liveChatAuthorBadgeRenderer": { "icon": { "iconType": icon } } }),
        None => {
            json!({ "liveChatAuthorBadgeRenderer": { "customThumbnail": { "thumbnails": [] } } })
        }
    };
    let mut text = text_item(
        "text",
        "Fan",
        json!([
            { "text": "hello " },
            { "emoji": { "emojiId": "👋", "shortcuts": [":wave:"] } },
            { "text": " there " },
            { "emoji": {
                "emojiId": "UC/abc",
                "shortcuts": [":_clap:"],
                "isCustomEmoji": true,
                "image": { "thumbnails": [{ "url": "https://example.invalid/e.png" }] },
            }},
        ]),
    );
    text["liveChatTextMessageRenderer"]["authorBadges"] =
        json!([badge(None), badge(Some("MODERATOR"))]);
    let paid = json!({ "liveChatPaidMessageRenderer": {
        "id": "paid",
        "authorName": { "simpleText": "Patron" },
        "purchaseAmountText": { "simpleText": "¥1,000" },
        "message": { "runs": [{ "text": "thanks" }] },
        "authorBadges": [badge(Some("OWNER"))],
    }});
    let sticker = json!({ "liveChatPaidStickerRenderer": {
        "id": "sticker",
        "authorName": { "simpleText": "Patron" },
        "purchaseAmountText": { "simpleText": "$5.00" },
    }});
    let joined = json!({ "liveChatMembershipItemRenderer": {
        "id": "joined",
        "authorName": { "simpleText": "Newcomer" },
        "headerSubtext": { "runs": [{ "text": "Welcome to " }, { "text": "Club" }] },
    }});
    let milestone = json!({ "liveChatMembershipItemRenderer": {
        "id": "milestone",
        "authorName": { "simpleText": "Regular" },
        "headerPrimaryText": { "runs": [{ "text": "Member for 6 months" }] },
        "headerSubtext": { "simpleText": "Club" },
        "message": { "runs": [{ "text": "still here" }] },
    }});
    let gift = json!({ "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer": {
        "id": "gift",
        "header": { "liveChatSponsorshipsHeaderRenderer": {
            "authorName": { "simpleText": "Giver" },
            "primaryText": { "runs": [{ "text": "Gifted 5 memberships" }] },
            "authorBadges": [badge(Some("VERIFIED"))],
        }},
    }});
    let received = json!({ "liveChatSponsorshipsGiftRedemptionAnnouncementRenderer": {
        "id": "received",
        "authorName": { "simpleText": "Lucky" },
        "message": { "runs": [
            { "text": "received a gift membership by " },
            { "text": "Giver", "bold": true },
        ] },
    }});
    let (_dir, path) = write(&[line(
        1_000,
        &[
            add(text),
            add(paid),
            add(sticker),
            add(joined),
            add(milestone),
            add(gift),
            add(received),
            add(json!({ "liveChatPlaceholderItemRenderer": { "id": "placeholder" } })),
            add(json!({ "unknownRenderer": { "id": "unknown" } })),
        ],
    )]);
    let messages = ChatIndex::open(&path).unwrap().read(0..1).unwrap();
    let text = |text: &str| ChatRun::Text { text: text.into() };
    assert_eq!(
        messages,
        [
            ChatMessage {
                line: 0,
                id: "text".into(),
                at: 1_000,
                author: "Fan".into(),
                badge: Some(ChatBadge::Moderator),
                member_badge: None,
                runs: vec![
                    text("hello 👋 there "),
                    ChatRun::Emoji {
                        name: ":_clap:".into(),
                        // Not one of YouTube's image hosts.
                        picture: None,
                    },
                ],
                kind: ChatKind::Text,
            },
            ChatMessage {
                line: 0,
                id: "paid".into(),
                at: 1_000,
                author: "Patron".into(),
                badge: Some(ChatBadge::Owner),
                member_badge: None,
                runs: vec![text("thanks")],
                kind: ChatKind::Paid {
                    amount: "¥1,000".into(),
                    colors: None,
                    sticker: None,
                },
            },
            ChatMessage {
                line: 0,
                id: "sticker".into(),
                at: 1_000,
                author: "Patron".into(),
                badge: None,
                member_badge: None,
                runs: vec![],
                kind: ChatKind::Paid {
                    amount: "$5.00".into(),
                    colors: None,
                    sticker: None,
                },
            },
            ChatMessage {
                line: 0,
                id: "joined".into(),
                at: 1_000,
                author: "Newcomer".into(),
                badge: None,
                member_badge: None,
                runs: vec![],
                kind: ChatKind::Membership {
                    headline: "Welcome to Club".into()
                },
            },
            ChatMessage {
                line: 0,
                id: "milestone".into(),
                at: 1_000,
                author: "Regular".into(),
                badge: None,
                member_badge: None,
                runs: vec![text("still here")],
                kind: ChatKind::Membership {
                    headline: "Member for 6 months".into()
                },
            },
            ChatMessage {
                line: 0,
                id: "gift".into(),
                at: 1_000,
                author: "Giver".into(),
                badge: Some(ChatBadge::Verified),
                member_badge: None,
                runs: vec![],
                kind: ChatKind::Membership {
                    headline: "Gifted 5 memberships".into()
                },
            },
            ChatMessage {
                line: 0,
                id: "received".into(),
                at: 1_000,
                author: "Lucky".into(),
                badge: None,
                member_badge: None,
                runs: vec![],
                kind: ChatKind::GiftReceived {
                    headline: "received a gift membership by Giver".into()
                },
            },
        ]
    );
}

#[test]
fn finds_each_picture_of_a_chat_once_and_the_colors_of_paid_messages() {
    use picture::{ChatPicture, pictures};

    let image = |sizes: &[(u64, &str)]| {
        let sizes: Vec<_> = (sizes.iter())
            .map(|(width, url)| json!({ "width": width, "url": url }))
            .collect();
        json!({ "thumbnails": sizes })
    };
    let emoji = |host: &str| {
        let sizes = image(&[
            (24, &format!("https://{host}/wave=w24-h24-c-k-nd")),
            (48, &format!("https://{host}/wave=w48-h48-c-k-nd")),
        ]);
        json!([{ "emoji": {
            "isCustomEmoji": true, "shortcuts": [":_wave:"], "image": sizes,
        }}])
    };
    let mut member = text_item("member", "Fan", emoji("yt3.ggpht.com"));
    member["liveChatTextMessageRenderer"]["authorBadges"] = json!([
        { "liveChatAuthorBadgeRenderer": { "icon": { "iconType": "MODERATOR" } } },
        { "liveChatAuthorBadgeRenderer": { "customThumbnail": image(&[
            (16, "https://yt3.ggpht.com/ytc/badge=s16-c-k"),
            (32, "https://yt3.ggpht.com/ytc/badge=s32-c-k"),
        ]) } },
    ]);
    let sticker = json!({ "liveChatPaidStickerRenderer": {
        "id": "sticker",
        "purchaseAmountText": { "simpleText": "$5.00" },
        "backgroundColor": 4_278_239_141_u32,
        "moneyChipTextColor": 4_278_190_080_u32,
        "authorNameTextColor": 3_003_121_664_u32,
        "sticker": image(&[
            (72, "//lh3.googleusercontent.com/sticker=s72-rwa"),
            (144, "//lh3.googleusercontent.com/sticker=s144-rwa"),
            (288, "//lh3.googleusercontent.com/sticker=s288-rwa"),
        ]),
    }});
    let paid = json!({ "liveChatPaidMessageRenderer": {
        "id": "paid",
        "purchaseAmountText": { "simpleText": "$5.00" },
        "bodyBackgroundColor": 4_280_150_454_u32,
        "bodyTextColor": 4_294_967_295_u32,
    }});
    let elsewhere = text_item("elsewhere", "Fan", emoji("example.invalid"));
    let (_dir, path) = write(&[
        line(1_000, &[add(member), add(sticker)]),
        line(2_000, &[add(paid), add(elsewhere)]),
        // The same emoji from another host.
        line(
            3_000,
            &[add(text_item("again", "Fan", emoji("yt4.ggpht.com")))],
        ),
        say("plain", 4_000),
    ]);
    let picture = |id: &str, url: &str| ChatPicture {
        id: id.into(),
        url: url.into(),
    };
    let badge = picture("ytc/badge", "https://yt3.ggpht.com/ytc/badge=s32-c-k");
    let stuck = picture(
        "sticker",
        "https://lh3.googleusercontent.com/sticker=s144-rwa",
    );
    let wave = picture("wave", "https://yt3.ggpht.com/wave=w48-h48-c-k-nd");
    assert_eq!(
        pictures(&path, &|| false).unwrap(),
        [badge.clone(), wave.clone(), stuck.clone()]
    );
    assert!(pictures(&path, &|| true).unwrap().is_empty());

    let messages = ChatIndex::open(&path).unwrap().read(0..4).unwrap();
    assert_eq!(messages[0].badge, Some(ChatBadge::Moderator));
    assert_eq!(messages[0].member_badge, Some(badge));
    let ChatKind::Paid {
        colors, sticker, ..
    } = &messages[1].kind
    else {
        panic!("{:?}", messages[1].id);
    };
    assert_eq!(*sticker, Some(stuck));
    let colors = colors.as_ref().unwrap();
    assert_eq!(
        [
            &colors.background,
            &colors.text,
            &colors.author,
            &colors.amount
        ],
        ["#00bfa5", "#000000", "#000000b3", "#000000"]
    );
    // A color is missing.
    assert!(matches!(
        messages[2].kind,
        ChatKind::Paid { colors: None, .. }
    ));
    assert_eq!(messages[3].pictures().count(), 0);
}

#[test]
fn a_changed_file_is_no_longer_current() {
    let (_dir, path) = write(&[say("a", 1_000)]);
    let index = ChatIndex::open(&path).unwrap();
    assert!(index.is_current());
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all((say("b", 2_000) + "\n").as_bytes())
        .unwrap();
    assert!(!index.is_current());
    assert_eq!(ChatIndex::open(&path).unwrap().len(), 2);
}
