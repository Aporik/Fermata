//! What the prompts show of synthetic broadcasts, and what Fermata repairs in replies.

use super::*;

/// One passage of rows with the seconds each starts and lasts.
fn talked(rows: &[(f64, f64, &str)]) -> Snapshot {
    let times: Vec<_> = rows
        .iter()
        .map(|&(at, length, _)| (at, at + length))
        .collect();
    let mut snapshot = snapshot(&times);
    for (row, (.., text)) in snapshot.passages[0].rows.iter_mut().zip(rows) {
        row.text = (*text).to_owned();
    }
    snapshot
}

/// Rows two seconds apart, each shown as its own line.
fn spoken(texts: &[&str]) -> Snapshot {
    let rows: Vec<_> = (texts.iter().zip(0_u32..))
        .map(|(text, i)| (f64::from(i) * 4.0, 2.0, *text))
        .collect();
    talked(&rows)
}

/// The rows the first segment prompt shows, after a reply for `readings`.
fn shown(snapshot: &Snapshot, channel: &str, readings: Option<Result<Value>>) -> Vec<String> {
    let asked = usize::from(readings.is_some());
    let mut fake = Fake::new([said(1, 1), overview(&[("인사", &[1])])]);
    if let Some(reply) = readings {
        fake.replies.push_front(reply);
    }
    let content = fake.run_as(snapshot, "", channel).0.unwrap().content;
    assert!(fake.replies.is_empty());
    assert_eq!(fake.prompts.len(), 2 + asked);
    // The substitution never reaches the evidence.
    let evidence = &content.segments[0].sentences[0].evidence;
    assert_eq!(evidence.rows, rows(snapshot, 0, 0..1));
    let items = items(&fake.prompts[asked]);
    (items.as_array().unwrap().iter())
        .map(|item| item[1].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn short_rows_share_a_line_and_citations_keep_every_row() {
    let long = "話".repeat(80);
    let snapshot = talked(&[
        (0., 1., "今日は"),
        (1.5, 1., "引っ越しの話、"),
        (4., 1., &long),
        // More than 1.5 seconds later.
        (6.6, 1., "はい"),
        // The line above is full, but a line cannot pass 60 seconds either.
        (8., 57., "うん"),
        (66., 1., "そう"),
    ]);
    let mut fake = Fake::new([
        talk(
            "이사",
            &[("이사했습니다.", 1, 1), ("짐을 풀었습니다.", 3, 3)],
        ),
        overview(&[("이사", &[1])]),
    ]);
    let content = fake.run(&snapshot).0.unwrap().content;
    assert_eq!(
        items(&fake.prompts[0]),
        json!([
            [1, format!("今日は 引っ越しの話、{long}")],
            [2, "はい うん"],
            [3, "そう"]
        ])
    );
    let sentences = &content.segments[0].sentences;
    assert_eq!(sentences[0].evidence.rows, rows(&snapshot, 0, 0..3));
    assert_eq!(sentences[1].evidence.rows, rows(&snapshot, 0, 5..6));
    // No two lines together stay within 60 seconds.
    let ranges = &fake.schemas[0]["properties"]["sentences"]["items"]["anyOf"];
    assert_eq!(ranges[0]["properties"]["last"], json!({"enum":[1]}));
    assert_eq!(ranges[1]["properties"]["last"], json!({"enum":[2]}));
}

#[test]
fn sentences_are_limited_by_how_much_a_segment_says() {
    for (letters, most) in [(1, 1), (75, 1), (76, 2), (750, 10), (3000, 10)] {
        let mut fake = Fake::new([said(1, 1), overview(&[("인사", &[1])])]);
        let snapshot = spoken(&[&"話".repeat(letters)]);
        fake.run(&snapshot).0.unwrap();
        let sentences = &fake.schemas[0]["properties"]["sentences"];
        assert_eq!(sentences["maxItems"], most, "{letters}");
        assert!(fake.prompts[0].contains(&format!("최대 {most}문장")));
    }
}

#[test]
fn a_host_the_channel_names_becomes_the_first_person() {
    let snapshot = spoken(&[
        "こんばんは、水瀬しずくです",
        "しずくの部屋に水瀬家の猫がいます",
        "るりちゃんです、よろしく",
    ]);
    // A talk-only broadcast whose channel writes the name as the captions do.
    assert_eq!(
        shown(&snapshot, "水瀬しずく / Minase Shizuku", None),
        [
            "こんばんは、私です",
            // A longer word of the same script stays.
            "私の部屋に水瀬家の猫がいます",
            "るりちゃんです、よろしく",
        ]
    );
    // A given name alone, while the surname never came up.
    let snapshot = spoken(&["ルカです", "ルカルカ、ルカの剣"]);
    assert_eq!(
        shown(&snapshot, "葉山ルカ", None),
        ["私です", "ルカルカ、私の剣"]
    );
}

#[test]
fn ordinary_words_of_a_channel_name_stay() {
    for (channel, rows, expected) in [
        (
            "ルカちゃん",
            ["ルカちゃんです", "ちゃんと寝て、おばあちゃんに会った"],
            ["私です", "ちゃんと寝て、おばあちゃんに会った"],
        ),
        (
            "水瀬チャンネル",
            ["水瀬チャンネルです", "水瀬のチャンネル登録"],
            ["私です", "私のチャンネル登録"],
        ),
        (
            "水瀬の部屋",
            ["部屋です", "部屋の片付け"],
            ["部屋です", "部屋の片付け"],
        ),
        (
            "水瀬ライブ",
            ["ライブです", "来月ライブに行く"],
            ["ライブです", "来月ライブに行く"],
        ),
        // Longer words in full-width, half-width and accented letters.
        (
            "ＲＥＮ",
            ["ＲＥＮです", "ＦＲＥＮＤ"],
            ["私です", "ＦＲＥＮＤ"],
        ),
        ("ﾙｶ", ["ﾙｶです", "ｲﾙｶ"], ["私です", "ｲﾙｶ"]),
        ("Noé", ["Noéです", "Noélia"], ["私です", "Noélia"]),
    ] {
        assert_eq!(shown(&spoken(&rows), channel, None), expected, "{channel}");
    }
    // Many other clauses before the introduction do not hide it.
    let mut rows: Vec<_> = (10..20).map(|i| format!("{i}時です")).collect();
    rows.push("水瀬です".into());
    let rows: Vec<_> = rows.iter().map(String::as_str).collect();
    assert_eq!(shown(&spoken(&rows), "水瀬", None)[10], "私です");
}

#[test]
fn a_latin_channel_name_matches_how_an_introduced_word_reads() {
    let snapshot = spoken(&["どうも、藤代です", "元気です", "藤代の歌"]);
    for (reading, channel, host) in [
        ("fujishiro", "Fujishiro Ch.", true),
        // Other romanizations, and one letter misread in a long name.
        ("fujishiro", "HUZISIRO ch.", true),
        ("fujishira", "Fujishiro Ch.", true),
        ("fujishiro", "Hart Ch.", false),
        ("rei", "Rin Ch.", false),
    ] {
        let reply = json!({"元気":"genki", "藤代":reading});
        let rows = shown(&snapshot, channel, Some(Ok(reply)));
        let expected = if host {
            ["どうも、私です", "元気です", "私の歌"]
        } else {
            ["どうも、藤代です", "元気です", "藤代の歌"]
        };
        assert_eq!(rows, expected, "{reading} {channel}");
    }
    // The request holds the words alone, and an unusable reply leaves the rows as they are.
    let mut fake = Fake::new([
        json!({"藤代":"fujishiro"}),
        said(1, 1),
        overview(&[("인사", &[1])]),
    ]);
    fake.run_as(&snapshot, "title", "Fujishiro").0.unwrap();
    assert_eq!(data(&fake.prompts[0]), json!({"words":["元気", "藤代"]}));
    for reply in [Err(Error::Rejected), Err(Error::OutputLimit), Ok(json!([]))] {
        let rows = shown(&snapshot, "Fujishiro", Some(reply));
        assert_eq!(rows[2], "藤代の歌");
    }
    let mut fake = Fake::new([]);
    fake.replies.push_back(Err(Error::Backend));
    let (result, _) = fake.run_as(&snapshot, "", "Fujishiro");
    assert_eq!(result.unwrap_err(), Error::Backend);
}

#[test]
fn an_unknown_host_or_title_asks_nothing_and_changes_nothing() {
    let texts = ["どうも、藤代です", "さくです", "藤代の歌"];
    let mut snapshot = spoken(&texts);
    for channel in ["", "  ", "灯", "Ch."] {
        assert_eq!(shown(&snapshot, channel, None), texts);
    }
    // An introduction after the first five minutes is someone else's.
    snapshot = talked(&[(0., 2., "はい"), (301., 2., "藤代です")]);
    assert_eq!(shown(&snapshot, "藤代", None), ["はい", "藤代です"]);
    let mut fake = Fake::new([said(1, 1), overview(&[("인사", &[1])])]);
    fake.run_as(&snapshot, " \n", "").0.unwrap();
    for prompt in &fake.prompts {
        assert!(data(prompt).get("방송 제목").is_none());
    }
}

#[test]
fn the_title_is_bounded_on_one_line_and_counted_in_the_budget() {
    let snapshot = spoken(&["藤代です"]);
    let title = format!("藤代の\n歌枠 {}", "長".repeat(200));
    let mut fake = Fake::new([said(1, 1), overview(&[("인사", &[1])])]);
    fake.run_as(&snapshot, &title, "藤代").0.unwrap();
    for prompt in &fake.prompts {
        let shown = data(prompt)["방송 제목"].as_str().unwrap().to_owned();
        assert_eq!(shown, format!("私の カラオケ配信 {}", "長".repeat(93)));
    }
    // Two rows fit beside the whole output only without a title.
    let snapshot = short(2, false);
    for (title, segments) in [("", 1), ("長い題", 2)] {
        let replies = (0..segments).map(|_| said(1, 1));
        let mut fake = Fake::new(replies.chain([overview(&[("내일", &[1])])]));
        fake.cost = (CONTEXT_TOKENS - DECODING.segment_tokens) as usize / 2;
        fake.title = 1;
        let content = fake.run_as(&snapshot, title, "").0.unwrap().content;
        assert_eq!(content.segments.len(), segments);
    }
}

#[test]
fn prompts_say_where_in_the_broadcast_a_segment_lies() {
    let mut snapshot = spoken(&["一", "二"]);
    for row in &mut snapshot.passages[0].rows {
        row.start += 600.;
        row.end += 600.;
    }
    snapshot.songs = vec![700.0..1500.0];
    let mut fake = Fake::new([said(1, 1), overview(&[("인사", &[1])])]);
    fake.run(&snapshot).0.unwrap();
    assert!(fake.prompts[0].contains("25분짜리 방송의 10분쯤"));
}

#[test]
fn sentences_that_say_nothing_go_unless_none_would_remain() {
    let snapshot = short(8, false);
    let mut fake = Fake::new([
        talk(
            "이사",
            &[
                ("지난주에 이사했습니다.", 5, 5),
                ("시청자에게 감사 인사를 전했습니다.", 1, 1),
                ("새 집에 대해 이야기했습니다.", 2, 2),
                ("이사에 대한 질문이 나왔습니다.", 3, 3),
                ("집을 옮겼다.", 4, 4),
                (
                    "엘리베이터가 없는 사 층까지 냉장고를 옮긴 기사에게 음료를 건네고 고마움을 전했습니다.",
                    3,
                    4,
                ),
            ],
        ),
        overview(&[("이사", &[1])]),
    ]);
    fake.replies[1].as_mut().unwrap()["overview"] = json!([
        "시청자와 이야기를 나누었습니다.",
        "지난주에 이사했습니다.",
        "토요일에 게임을 합니다."
    ]);
    let (result, events) = fake.run(&snapshot);
    let content = result.unwrap().content;
    let texts: Vec<_> = (content.segments[0].sentences.iter())
        .map(|s| (s.text.as_str(), s.evidence.start))
        .collect();
    // In broadcast order, whatever order the model wrote.
    assert_eq!(texts.len(), 2);
    assert_eq!(texts[0].1, 3.);
    assert_eq!(texts[1], ("지난주에 이사했습니다.", 5.));
    assert_eq!(
        content.overview,
        ["지난주에 이사했습니다.", "토요일에 게임을 합니다."]
    );
    assert!(events.contains(&Progress::Segment {
        sentences: 2,
        duplicates: 0,
        near_duplicates: 0,
        filler: 4
    }));
    let mut fake = Fake::new([
        talk(
            "인사",
            &[("인사했습니다.", 1, 1), ("감사를 전했습니다.", 2, 2)],
        ),
        overview(&[("인사", &[1])]),
    ]);
    let content = fake.run(&snapshot).0.unwrap().content;
    assert_eq!(content.segments[0].sentences.len(), 1);
}

#[test]
fn a_heading_names_what_the_paragraph_mentions() {
    for (keywords, heading) in [
        (["수족관", "펭귄 인형"], "수족관, 펭귄 인형"),
        // One fits any broadcast, and the paragraph never mentions the other.
        (["시청자 반응", "펭귄"], "펭귄"),
        (["콘서트", "수족관"], "수족관"),
        (["펭귄", "펭귄!"], "펭귄"),
        (["노래 방송", "콘서트"], "노래 방송"),
        // Case does not matter, and a name can stay Latin.
        (["Penguin", "콘서트"], "Penguin"),
        (["KARAOKE", "콘서트"], "KARAOKE"),
    ] {
        let mut reply = talk("", &[("진행자는 수족관에서 펭귄을 봤습니다.", 1, 1)]);
        reply["keywords"] = json!(keywords);
        let mut fake = Fake::new([reply, overview(&[("수족관", &[1])])]);
        let content = fake.run(&short(1, false)).0.unwrap().content;
        assert_eq!(content.segments[0].heading, heading);
        // The host is the subject unless a sentence names another.
        let sentence = &content.segments[0].sentences[0];
        assert_eq!(sentence.text, "수족관에서 펭귄을 봤습니다.");
    }
}

#[test]
fn topics_link_only_segments_that_name_them() {
    let snapshot = short(3, true);
    let topics = |proposed: &[(&str, &[usize])]| {
        let mut fake = Fake::new([
            talk("펭귄", &[("수족관에서 펭귄을 봤습니다.", 1, 1)]),
            talk("신곡", &[("신곡과 펭귄 인형을 받았습니다.", 1, 1)]),
            talk("치과", &[("치과에서 이를 뽑습니다.", 1, 1)]),
            overview(proposed),
        ]);
        let content = fake.run(&snapshot).0.unwrap().content;
        (content.topics.into_iter())
            .map(|topic| (topic.label, topic.segments))
            .collect::<Vec<_>>()
    };
    let topic = |label: &str, segments: &[usize]| (label.to_owned(), segments.to_vec());
    assert_eq!(
        topics(&[
            ("펭귄", &[3, 2, 1, 2]),
            ("수족관 관람", &[1, 3]),
            ("이사", &[1]),
        ]),
        [topic("펭귄", &[1, 2]), topic("수족관 관람", &[1])]
    );
    // One label joins, and a single letter counts only without a longer word.
    assert_eq!(
        topics(&[("치과", &[3]), ("치과!", &[1]), ("이", &[3])]),
        [topic("치과", &[3]), topic("이", &[3])]
    );
    assert_eq!(
        topics(&[("치과", &[3]), ("이 여행", &[3])]),
        [topic("치과", &[3])]
    );
    assert_eq!(
        topics(&[("노래", &[1]), ("신곡", &[1, 2])]),
        [topic("신곡", &[2])]
    );
    // Something remains to find the broadcast by.
    assert_eq!(topics(&[("여행", &[2])]), [topic("여행", &[2])]);
}
