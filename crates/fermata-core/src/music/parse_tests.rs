//! Synthetic layout fixtures. Every layout stays green together.

use super::*;

type Row = (usize, Option<u32>, &'static str);

fn parsed(text: &str) -> Vec<Entry> {
    parse(text, &[], SourceKind::Comment)
}

fn rows(text: &str) -> Vec<(usize, Option<u32>, String)> {
    parsed(text)
        .into_iter()
        .map(|e| (e.line, e.start, e.body))
        .collect()
}

fn expect(text: &str, expected: &[Row]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|&(line, start, body)| (line, start, body.to_owned()))
        .collect();
    assert_eq!(rows(text), expected, "{text}");
}

fn songs(text: &str) -> Vec<String> {
    parsed(text)
        .into_iter()
        .filter(|e| e.talk.is_none())
        .map(|e| e.body)
        .collect()
}

#[test]
fn time_first_lines() {
    expect(
        "1:02:03 Song / Artist\n1:48:19 Song\n12:34:56:78 Not a time",
        &[(1, Some(3723), "Song / Artist"), (2, Some(6499), "Song")],
    );
}

#[test]
fn full_width_times() {
    expect(
        "０：００ 開幕\n１２：３４ 夜明け / 歌い手\n1:02:03 Third",
        &[
            (1, Some(0), "開幕"),
            (2, Some(754), "夜明け / 歌い手"),
            (3, Some(3723), "Third"),
        ],
    );
    // The full-width colon counts only on a line without an ASCII-colon time.
    expect(
        "１：２３ Wide\n0:10 Ascii ９：５９",
        &[(1, Some(83), "Wide"), (2, Some(10), "Ascii ９：５９")],
    );
    // Decorative digits are no time.
    assert_eq!(
        rows("𝟭𝟵:𝟬𝟬 Stylized"),
        vec![(1, None, "𝟭𝟵:𝟬𝟬 Stylized".into())]
    );
}

#[test]
fn ranges() {
    let entries = parsed("0:10 - 4:20 Song\n0:10 Song 4:20\n5:00〜9:00 Third / Artist");
    let ends: Vec<_> = entries
        .iter()
        .map(|e| (e.start, e.end, e.body.as_str()))
        .collect();
    assert_eq!(
        ends,
        vec![
            (Some(10), Some(260), "Song"),
            (Some(10), None, "Song"),
            (Some(300), Some(540), "Third / Artist"),
        ]
    );
    let chapters = parse("0:10 - 4:20 Song", &[], SourceKind::Chapters);
    assert_eq!(chapters[0].end, None);
}

#[test]
fn wall_clocks_in_notes() {
    expect(
        "0:00 Opening Song\n3:00 Second\n6:00 Third\n9:00 Fourth\n12:00 Fifth\n\
         今日の配信はとても楽しかったです20:00からまた来てね 15:00",
        &[
            (1, Some(0), "Opening Song"),
            (2, Some(180), "Second"),
            (3, Some(360), "Third"),
            (4, Some(540), "Fourth"),
            (5, Some(720), "Fifth"),
            (
                6,
                Some(900),
                "今日の配信はとても楽しかったです20:00からまた来てね",
            ),
        ],
    );
    // A note whose only time is a wall clock is no entry, and a trailing start still counts.
    let mut text: String = (0..10).map(|n| format!("{n}:00 Song {n}\n")).collect();
    text.push_str("This evening stream starts 20:00 tomorrow\nSTART 0:01:14");
    let rows = rows(&text);
    assert_eq!(rows.len(), 11);
    assert_eq!(rows[10], (12, Some(74), "START".into()));
}

#[test]
fn ordinals() {
    assert_eq!(
        songs(
            "0:00 1. First\n1:00 #2 Second\n2:00 No.3 Third\n3:00 M4 Fourth\n4:00 ⑤Fifth\n\
             5:00 6曲目 Sixth\n6:00 ♪7. Seventh\n7:00 3.5 Decimal\n8:00 08. -ERROR\n9:00 08. - Artist"
        ),
        vec![
            "First",
            "Second",
            "Third",
            "Fourth",
            "Fifth",
            "Sixth",
            "♪Seventh",
            "3.5 Decimal",
            "-ERROR",
            "08. - Artist",
        ]
    );
}

#[test]
fn numeric_titles() {
    expect(
        "0:00 1/2\n4:00 1.\nSong\n9:00 22\n",
        &[
            (1, Some(0), "1/2"),
            (2, Some(240), "Song"),
            (4, Some(540), "22"),
        ],
    );
}

#[test]
fn time_above_title() {
    let entries = parsed("0:00\nFirst / Artist\n\n4:00\nSecond / Artist\n8:00\nお疲れ様でした");
    let rows: Vec<_> = entries
        .iter()
        .map(|e| (e.line, e.body_line, e.body.as_str()))
        .collect();
    // A closing greeting never becomes the last song's body.
    assert_eq!(
        rows,
        vec![
            (1, Some(2), "First / Artist"),
            (4, Some(5), "Second / Artist"),
            (6, None, ""),
        ]
    );
    assert_eq!(entries[2].talk, Some(Talk::Marker));
}

#[test]
fn time_below_title() {
    let entries = parsed("First / Artist\n0:00\nSecond / Artist\n4:00\nThird\n8:00");
    let rows: Vec<_> = entries
        .iter()
        .map(|e| (e.line, e.body_line, e.start, e.body.as_str()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (2, Some(1), Some(0), "First / Artist"),
            (4, Some(3), Some(240), "Second / Artist"),
            (6, Some(5), Some(480), "Third"),
        ]
    );
}

#[test]
fn tree_blocks() {
    let entries = parsed(
        "0:00 《10/2》\n├ First / Artist\n└ (fāsuto)\n5:00 【初】\n├ Second / Artist\n└ romaji\n\
         9:00 Third / Artist\n（読み）\n",
    );
    let rows: Vec<_> = entries
        .iter()
        .map(|e| (e.line, e.body_line, e.body.as_str(), e.aux.clone()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (1, Some(2), "First / Artist", vec![(3, "(fāsuto)".into())]),
            (4, Some(5), "Second / Artist", vec![(6, "romaji".into())]),
            (7, None, "Third / Artist", vec![(8, "（読み）".into())]),
        ]
    );
}

#[test]
fn untimed_lists() {
    let entries = parsed("セトリ\nFirst / Artist\n├ note\nSecond / Artist\n\nThird");
    let rows: Vec<_> = entries
        .iter()
        .map(|e| (e.line, e.start, e.body.as_str()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (2, None, "First / Artist"),
            (4, None, "Second / Artist"),
            (6, None, "Third"),
        ]
    );
    assert_eq!(entries[0].aux, vec![(3, "note".to_owned())]);
    // One timed line drops every untimed one.
    expect("First\nSecond\n0:00 Third", &[(3, Some(0), "Third")]);
}

#[test]
fn talk_sections_and_words() {
    let entries = parsed(
        "0:00 開始\n1:00 Song / Artist\n── TALK ──\n5:00 Topic one\n6:00 Song in talk / Artist\n\
         【セトリ】\n8:00 Back to songs\n9:00 💬 雑談\n10:00 【告知】 Merch\n11:00 明日も歌枠 21時から",
    );
    let talk: Vec<_> = entries.iter().map(|e| (e.body.as_str(), e.talk)).collect();
    assert_eq!(
        talk,
        vec![
            ("開始", Some(Talk::Word)),
            ("Song / Artist", None),
            ("Topic one", Some(Talk::Section)),
            ("Song in talk / Artist", Some(Talk::Section)),
            ("Back to songs", None),
            ("💬 雑談", Some(Talk::Marker)),
            ("【告知】 Merch", Some(Talk::Word)),
            ("明日も歌枠 21時から", Some(Talk::Word)),
        ]
    );
}

#[test]
fn korean_and_english_words() {
    let talk: Vec<_> =
        parsed("0:00 오프닝 토크\n1:00 START!!\n2:00 Ending\n3:00 잡담: 근황\n4:00 Talking Song")
            .into_iter()
            .map(|e| e.talk)
            .collect();
    assert_eq!(
        talk,
        vec![
            Some(Talk::Word),
            Some(Talk::Word),
            Some(Talk::Word),
            Some(Talk::Word),
            None
        ]
    );
}

#[test]
fn numbered_mc_and_opening_labels_match_only_the_whole_normalized_body() {
    assert_eq!(
        songs(
            "0:00 MC1\n1:00 MC 2\n2:00 MC①\n3:00 ｍｃ１０：\n4:00 配信開始\n\
             5:00 配信開始 ／ Stream Start\n6:00 声入り\n7:00 枠 START\n8:00 OP Start\n\
             9:00 画面入り ＆ 声入り\n10:00 音声開始\n11:00 開幕\n\
             12:00 MC1 Song\n13:00 開幕の歌\n14:00 MC-2\n15:00 声入り (live)"
        ),
        vec!["MC1 Song", "開幕の歌", "MC-2", "声入り (live)"]
    );
    let entries = parsed("MC1\n0:00\nFirst / Band\n1:00\nSecond / Band\n2:00");
    assert_eq!(entries[0].talk, Some(Talk::Label));
    assert_eq!(entries[1].body, "First / Band");
    assert_eq!(entries[2].body, "Second / Band");
}

#[test]
fn encores() {
    let entries =
        parsed("雑談\n0:00 Topic\n【アンコール】\n50:00 Encore Song / Artist\n55:00 アンコール");
    let talk: Vec<_> = entries.iter().map(|e| (e.body.as_str(), e.talk)).collect();
    assert_eq!(
        talk,
        vec![
            ("Topic", Some(Talk::Section)),
            ("Encore Song / Artist", None),
            ("アンコール", None),
        ]
    );
}

#[test]
fn stamps_strip_by_utf16_span() {
    // `🎵` is two UTF-16 units before the stamp. Talk marker spans stay.
    let text = "0:00 🎵STAMPSong / Artist\n1:00 💬 Talk\n2:00 Third‼";
    let units = |s: &str| s.encode_utf16().count();
    let stamp = |prefix: &str, part: &str| Stamp {
        start: units(prefix),
        end: units(prefix) + units(part),
    };
    let talk_at = text.find('💬').unwrap();
    let bang_at = text.find('‼').unwrap();
    let stamps = [
        stamp("0:00 🎵", "STAMP"),
        stamp(&text[..talk_at], "💬"),
        stamp(&text[..bang_at], "‼"),
    ];
    let entries = parse(text, &stamps, SourceKind::Comment);
    let bodies: Vec<_> = entries.iter().map(|e| (e.body.as_str(), e.talk)).collect();
    assert_eq!(
        bodies,
        vec![
            ("Song / Artist", None),
            ("💬 Talk", Some(Talk::Marker)),
            ("Third‼", None)
        ]
    );
    // A stamp right after a time leaves a time-only line, which never takes the greeting below.
    let text = "0:00 :_wave:\nありがとうございました\n1:00 Song\n2:00 Next";
    let entries = parse(text, &[stamp("0:00 ", ":_wave:")], SourceKind::Comment);
    assert_eq!(entries[0].body_line, None);
    assert_eq!(entries[0].talk, Some(Talk::Marker));
}

#[test]
fn body_cleanup_keeps_title_punctuation() {
    assert_eq!(
        songs(
            "0:00 ★Star☆Song♪ 🎤\n1:00 (0:00) Hello, World! |\n2:00 Up/Down /\n3:00 A//B //\n4:00 1️⃣ Keycap"
        ),
        vec![
            "★Star☆Song♪",
            "Hello, World!",
            "Up/Down",
            "A//B //",
            "Keycap"
        ]
    );
}

#[test]
fn a_header_above_time_only_lines_is_no_title() {
    let entries =
        parsed("【セトリ】\n0:00\nFirst / Artist\n4:00\nSecond / Artist\n8:00\nお疲れ様でした");
    let rows: Vec<_> = entries
        .iter()
        .map(|e| (e.line, e.body_line, e.body.as_str()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (2, Some(3), "First / Artist"),
            (4, Some(5), "Second / Artist"),
            (6, None, ""),
        ]
    );
    // A numeric title keeps its note, and a header below it still opens a section.
    let entries = parsed("0:00 1/2\n└ (romaji)\n4:00 Next\n【アンコール】\n8:00\nLast");
    assert_eq!(entries[0].body, "1/2");
    assert_eq!(entries[0].aux, vec![(2, "(romaji)".to_owned())]);
    assert_eq!(entries[2].body, "Last");
}

#[test]
fn colons_of_each_kind_stay_apart() {
    expect(
        "#1：0:00 First\nM2：05:30 Second\n1曲目：6:00 Third\nSTART:0:01:14",
        &[
            (1, Some(0), "First"),
            (2, Some(330), "Second"),
            (3, Some(360), "Third"),
            (4, Some(74), "START"),
        ],
    );
}

#[test]
fn ordinals_leave_names_and_punctuation_alone() {
    assert_eq!(
        songs(
            "0:00 M87／Artist\n1:00 No.1/Band//\n2:00 #1. 「Sora」Kumo\n3:00 1曲目：Song\n4:00 M1: Next"
        ),
        vec!["M87／Artist", "No.1/Band//", "「Sora」Kumo", "Song", "Next"]
    );
}

#[test]
fn untimed_songs_may_contain_header_words() {
    let bodies: Vec<_> = parsed("アンコール\nFirst / Band\nアンコール / Band\nEncore Song / Band")
        .into_iter()
        .map(|e| e.body)
        .collect();
    assert_eq!(
        bodies,
        vec!["First / Band", "アンコール / Band", "Encore Song / Band"]
    );
}

#[test]
fn a_wall_clock_range_in_a_note_is_no_entry() {
    let mut text: String = (0..5).map(|n| format!("{n}:00 Song {n}\n")).collect();
    text.push_str("明日のコラボ配信はなんと20:00~21:00予定です");
    assert_eq!(rows(&text).len(), 5);
}

#[test]
fn stamps_keep_title_symbols() {
    let text = "0:00 愛❤ / Artist\n1:00 B\n2:00 C";
    let at = text[..text.find('❤').unwrap()].encode_utf16().count();
    let entries = parse(
        text,
        &[Stamp {
            start: at,
            end: at + 1,
        }],
        SourceKind::Comment,
    );
    assert_eq!(entries[0].body, "愛❤ / Artist");
}

#[test]
fn an_ordinal_before_a_time_range_leaves_the_tree_line_as_the_song() {
    let text = "SETLIST 【012】──────── 3 Songs\nLive Singing | Some Theme Name\n\
                ～ a subtitle line ～\nStart 0:01:57\n\n01. 0:07:02 ~ 0:11:32\n\
                \u{3000}┗ Song A ／ Artist A\n02. 0:16:05 ~ 0:21:07\n\u{3000}┗ Song B ／ Artist B\n\
                03. 1:03:16 ~ 1:06:26\n\u{3000}┗ Song C ／ Artist C【初】\n\n───────────────────\n\
                0:35:27 【告知】Some announcement text"
        .replace('\n', "\r\n");
    let entries = parsed(&text);
    let rows: Vec<_> = entries
        .iter()
        .map(|e| (e.start, e.end, e.body.as_str(), e.talk))
        .collect();
    assert_eq!(
        rows,
        vec![
            (Some(117), None, "Start", Some(Talk::Word)),
            (Some(422), Some(692), "Song A ／ Artist A", None),
            (Some(965), Some(1267), "Song B ／ Artist B", None),
            (Some(3796), Some(3986), "Song C ／ Artist C【初】", None),
            (
                Some(2127),
                None,
                "【告知】Some announcement text",
                Some(Talk::Word)
            ),
        ]
    );
    assert!(entries.iter().all(|e| e.aux.is_empty()));
}

#[test]
fn every_kind_of_ordinal_or_tag_leaves_the_tree_line_as_the_song() {
    for lead in [
        "3. 0:10",
        "3 . 0:10",
        "３．0:10",
        "③ 0:10",
        "㉑ 0:10",
        "#3 0:10",
        "No.3 0:10",
        "十三. 0:10",
        "3曲目 0:10",
        "0:10 『3曲目 / 3rd Song 』",
        "0:10 《10/2》",
        "0:10 ※【new MV】",
        "0:10 （初披露）",
        "0:10 『アンコール / Encore』",
    ] {
        let entries = parsed(&format!("{lead}\n┗ Song / Artist\n5:00 Next / Artist"));
        assert_eq!(entries[0].body, "Song / Artist", "{lead}");
        assert_eq!(entries[0].body_line, Some(2), "{lead}");
    }
    for song in ["「Song」", "『Song』(Artist)", "【Song / Artist】"] {
        for lead in ["3. 0:10", "0:10 【初】", "0:10 No.3"] {
            let entries = parsed(&format!("{lead}\n└ {song}\n5:00 Next / Artist"));
            assert_eq!(entries[0].body, song, "{lead}");
        }
    }
    // The tree may hold the artist on a line of its own.
    for lead in ["0:10 【new MV】", "0:10 5"] {
        let entries = parsed(&format!("{lead}\n┣ Song\n┃／Artist\n5:00 Next / Artist"));
        assert_eq!(entries[0].body, "Song", "{lead}");
    }
    // A title keeps its note.
    for (title, below) in [
        ("39", "└ Artist"),
        ("No.1", "└ Artist"),
        ("【Song】", "└ Artist"),
        ("1/2", "┗ (half)"),
        ("22", "┗ (twenty two)"),
        ("1925", "┗ note"),
        ("「Song」", "┗ note"),
        ("【Song / Artist】", "┗ note"),
    ] {
        let entries = parsed(&format!("0:10 {title}\n{below}\n5:00 Next / Artist"));
        assert_eq!((entries[0].body.as_str(), entries[0].aux.len()), (title, 1));
    }
}

#[test]
fn an_ordinal_before_a_time_leaves_the_body() {
    assert_eq!(
        songs(
            "01. 0:10 - First\n05 1:00 Second\n3 . 2:00 Third\n７７：3:00：Fourth\n\
             05. 4:00 ~ Fifth\n十三. 5:00 Sixth\n(7) 6:00) Seventh\n39 7:00 / Artist\n\
             39 8:00 ~ 9:00 (初)"
        ),
        vec![
            "First",
            "Second",
            "Third",
            "Fourth",
            "Fifth",
            "Sixth",
            "Seventh",
            "39 / Artist",
            "39 (初)"
        ]
    );
}

#[test]
fn ordinals_after_a_time() {
    assert_eq!(
        songs(
            "0:00 3 . First\n1:00 ３：Second\n2:00 十三.Third\n3:00 ㉑Fourth\n4:00 05. ~ Fifth\n\
             5:00 05. ～Sixth～\n6:00 14.一つ星\n7:00 一、二、三\n8:00 三日月"
        ),
        vec![
            "First",
            "Second",
            "Third",
            "Fourth",
            "Fifth",
            "～Sixth～",
            "一つ星",
            "一、二、三",
            "三日月",
        ]
    );
}

#[test]
fn separators_before_a_title_go_and_its_own_punctuation_stays() {
    assert_eq!(
        songs(
            "0:00 - First\n1:00- Second\n2:00 -ERROR\n3:00 ■ Third\n4:00 *Fourth\n\
             5:00 \u{200b}Fifth\u{feff}\n6:00 】Sixth\n7:00 --Seventh"
        ),
        vec![
            "First", "Second", "-ERROR", "Third", "*Fourth", "Fifth", "Sixth", "Seventh"
        ]
    );
}

#[test]
fn a_time_after_a_bar_is_no_wall_clock() {
    let mut text: String = (0..5).map(|n| format!("{n}:00 Song {n}\n")).collect();
    text.push_str("A rather long title / Artist | 20:00 with note");
    assert_eq!(rows(&text)[5].1, Some(1200));
}

#[test]
fn a_song_named_like_a_header_is_paired_with_its_time() {
    let entries = parsed("0:00\nアンコール / Band\n4:00\n┗ Encore\n8:00\n【アンコール】\nLast");
    let bodies: Vec<_> = entries.iter().map(|e| e.body.as_str()).collect();
    assert_eq!(bodies, vec!["アンコール / Band", "Encore", ""]);
}

#[test]
fn parts_of_a_broadcast_are_talk_labels_only_as_the_whole_body() {
    let entries = parsed(
        "0:00 開幕～\n1:00 〜ED雑談〜\n2:00 【おまけ】\n3:00 〜声入り〜\n4:00 おまけの歌\n\
         5:00 感想 / Band\n6:00 おまけ「Song」",
    );
    let talk: Vec<_> = entries.iter().map(|e| e.talk).collect();
    assert_eq!(
        talk,
        vec![
            Some(Talk::Label),
            Some(Talk::Label),
            Some(Talk::Label),
            Some(Talk::Label),
            None,
            None,
            None
        ]
    );
}

#[test]
fn a_talk_header_may_be_ruled_and_noted() {
    for header in ["ーーー Talk ーーー", "── Talk (time is rough) ──"] {
        let entries = parsed(&format!("0:00 Song / Artist\n{header}\n5:00 Topic"));
        assert_eq!(entries[1].talk, Some(Talk::Section), "{header}");
    }
    // More than a note after the word is no header.
    for text in ["告知(10/2)のあとも歌います", "Talk (piano ver.) / Artist"] {
        let entries = parsed(&format!("0:00 Song / Artist\n{text}\n5:00 Next / Artist"));
        assert_eq!(entries[1].talk, None, "{text}");
    }
}

#[test]
fn titles_above_numbered_times_keep_the_readings_below_as_notes() {
    let entries =
        parsed("First / Artist\n01. 0:10\n└ fāsuto\nSecond / Artist\n02. 5:00\n└ sekando");
    let rows: Vec<_> = entries
        .iter()
        .map(|e| (e.body.as_str(), e.aux[0].1.as_str()))
        .collect();
    assert_eq!(
        rows,
        vec![("First / Artist", "fāsuto"), ("Second / Artist", "sekando")]
    );
}
