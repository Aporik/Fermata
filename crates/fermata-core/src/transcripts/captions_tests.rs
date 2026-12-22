use serde_json::json;

use super::*;
use crate::archive::ItemId;
use crate::music::On;

use crate::transcripts::tests::cue as row;

fn cues(format: Format, text: &str, automatic: bool) -> Vec<Cue> {
    parse(format, text, automatic)
}

#[test]
fn every_format_reads_plain_text_in_time_order() {
    let expected = [row(1.0, 2.5, "はじめ"), row(3.0, 4.0, "Bold & red\nnext")];
    let files = [
        (
            Format::Srv3,
            r#"<?xml version="1.0" encoding="utf-8" ?><timedtext format="3"><head><pen id="1" b="1"/></head><body>
<p t="3000" d="1000"><s p="1">Bold</s> &amp; <s>red</s><br/>next</p>
<p t="1000" d="1500">はじめ</p>
</body></timedtext>"#,
        ),
        (
            Format::WebVtt,
            "WEBVTT\nKind: captions\n\nSTYLE\n::cue { color: red }\n\nNOTE out of order\n\n\
             b\n00:03.000 --> 00:04.000 align:start\n<v Host><b>Bold</b> &amp; <c.red>red</c>\nnext\n\n\
             a\n00:00:01.000 --> 00:00:02.500\nはじめ\n",
        ),
        (
            Format::SubRip,
            "\u{FEFF}2\r\n00:00:03,000 --> 00:00:04,000\r\n{\\an8}<b>Bold</b> & <font color=\"red\">red</font>\r\nnext\r\n\r\n\
             1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>はじめ</i>\r\n",
        ),
        (
            Format::Ass,
            "[Script Info]\nTitle: x\n\n[V4+ Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n\n\
             [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\b1}Bold{\\b0} & {\\c&H0000FF&}red\\Nnext\n\
             Comment: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,note\n\
             Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,はじめ\n",
        ),
        (
            Format::Lrc,
            "[ar:Someone]\n[00:03.00]<00:03.00>Bold & <00:03.50>red\n[00:01.00]はじめ\n[00:02.50]\n[00:04.00]\n",
        ),
    ];
    for (format, text) in files {
        let mut rows = cues(format, text, false);
        if format == Format::Lrc {
            // One line holds no break.
            rows[1].text += "\nnext";
        }
        assert_eq!(rows, expected, "{format:?}");
    }
}

#[test]
fn file_names_bytes_and_references_decode() {
    assert_eq!(Format::of("subtitles.ja.SRV3"), Some(Format::Srv3));
    assert_eq!(
        Format::of("automatic_captions.en.vtt"),
        Some(Format::WebVtt)
    );
    assert_eq!(Format::of("lyrics.ssa"), Some(Format::Ass));
    assert_eq!(Format::of("subtitles.json3"), None);
    assert_eq!(Format::of("vtt"), None);

    let srt = "1\n00:00:01,000 --> 00:00:02,000\nあ < b\n";
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(srt.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(decode(&utf16), srt);
    assert_eq!(
        cues(Format::SubRip, &decode(&utf16), false)[0].text,
        "あ < b"
    );
    let srt = "1\n00:00:01,000 --> 00:00:02,000\nI <3 you <i>so</i> {much}\n";
    assert_eq!(
        cues(Format::SubRip, srt, false)[0].text,
        "I <3 you so {much}"
    );

    let vtt = "WEBVTT\n\n00:01.000 --> 00:02.000\n&lt;b&gt; &#x41;&#66; &unknown; &\n";
    assert_eq!(
        cues(Format::WebVtt, vtt, false)[0].text,
        "<b> AB &unknown; &"
    );
}

#[test]
fn overlapping_cues_stay_unless_automatic_captions_roll() {
    let vtt = "WEBVTT\n\n00:01.000 --> 00:05.000\nfirst\n\n00:02.000 --> 00:03.000\nsecond\n\n\
               00:02.000 --> 00:04.000\nthird\n";
    assert_eq!(
        cues(Format::WebVtt, vtt, false),
        [
            row(1.0, 5.0, "first"),
            row(2.0, 3.0, "second"),
            row(2.0, 4.0, "third")
        ]
    );
    assert_eq!(
        cues(Format::WebVtt, vtt, true),
        [
            row(1.0, 2.0, "first"),
            row(2.0, 3.0, "second"),
            row(2.0, 4.0, "third")
        ]
    );
}

#[test]
fn rolling_automatic_captions_show_each_line_once() {
    // YouTube's rolling WebVTT: each cue repeats the line before it, with a short cue between.
    let vtt = "WEBVTT\nKind: captions\nLanguage: ja\n\n\
        00:00:00.320 --> 00:00:02.000 align:start position:0%\n \nおはよう<00:00:00.800><c> ございます</c>\n\n\
        00:00:02.000 --> 00:00:02.010 align:start position:0%\nおはよう ございます\n \n\n\
        00:00:02.010 --> 00:00:04.000 align:start position:0%\nおはよう ございます\nはい<00:00:03.000><c> はい</c>\n\n\
        00:00:04.000 --> 00:00:04.010 align:start position:0%\nはい はい\n \n\n\
        00:00:04.010 --> 00:00:06.000 align:start position:0%\nはい はい\nはい はい\n";
    assert_eq!(
        cues(Format::WebVtt, vtt, true),
        [
            row(0.32, 2.0, "おはよう ございます"),
            row(2.01, 4.0, "はい はい"),
            row(4.01, 6.0, "はい はい"),
        ]
    );
    // Publisher captions keep every cue as served.
    assert_eq!(cues(Format::WebVtt, vtt, false).len(), 5);

    // YouTube's srv3 lists each line once, so a phrase said twice stays twice. A line stays on
    // screen while the next one shows, and an appended blank paragraph holds no text.
    let srv3 = r#"<timedtext format="3"><body>
<p t="1000" d="4000" w="1"><s ac="0">はい</s></p>
<p t="2990" w="1" a="1">
</p>
<p t="3000" d="4000" w="1"><s ac="0">はい</s></p>
<p t="5000" d="1000" w="1"><s ac="0">では</s><s t="300" ac="0"> また</s></p>
</body></timedtext>"#;
    assert_eq!(
        cues(Format::Srv3, srv3, true),
        [
            row(1.0, 3.0, "はい"),
            row(3.0, 5.0, "はい"),
            row(5.0, 6.0, "では また")
        ]
    );
}

#[test]
fn a_bad_cue_leaves_the_others() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\nkept\n\n2\n00:00:xx,000 --> 00:00:03,000\nbad time\n\n\
               3\n00:00:05,000 --> 00:00:04,000\nbackwards\n\n4\n00:00:06,000 --> 00:00:07,000\n\n\
               5\n00:00:08,000 --> 00:00:09,000\nlast\n";
    assert_eq!(
        cues(Format::SubRip, srt, false),
        [row(1.0, 2.0, "kept"), row(8.0, 9.0, "last")]
    );

    let vtt = "WEBVTT\n\n00:01.000 --> \nno end\n\n00:02.000 --> 00:03.000\nkept\n";
    assert_eq!(cues(Format::WebVtt, vtt, false), [row(2.0, 3.0, "kept")]);

    let srv3 = r#"<timedtext><body><p t="1000">no length</p><p t="x" d="1">bad</p><p t="2000" d="500">kept</p></body></timedtext>"#;
    assert_eq!(cues(Format::Srv3, srv3, false), [row(2.0, 2.5, "kept")]);
    assert!(cues(Format::Srv3, "<timedtext><p", false).is_empty());

    let ass = "[Events]\nFormat: Start, End, Text\nDialogue: 0:00:0a.00,0:00:02.00,bad\n\
               Dialogue: 0:00:01.00,0:00:02.00,kept, with a comma\nDialogue: short\n";
    assert_eq!(
        cues(Format::Ass, ass, false),
        [row(1.0, 2.0, "kept, with a comma")]
    );
}

#[test]
fn lyrics_last_until_the_next_line_at_most_ten_seconds() {
    let lrc = "[offset:+500]\n[00:01.50][00:30.50]chorus\n[00:05.5]verse\n[bad]x\n[00:59.999]end\n";
    assert_eq!(
        cues(Format::Lrc, lrc, false),
        [
            row(1.0, 5.0, "chorus"),
            row(5.0, 15.0, "verse"),
            row(30.0, 40.0, "chorus"),
            row(59.499, 69.499, "end"),
        ]
    );
}

#[test]
fn caption_attachments_place_through_a_cut_vod() {
    let recording = uuid::Uuid::new_v4().to_string();
    // The VOD lost 30 seconds of the broadcast at its 100th second.
    let item: Item = serde_json::from_value(json!({
        "format": 1,
        "id": uuid::Uuid::new_v4().to_string().parse::<ItemId>().unwrap(),
        "title": "Stream",
        "versions": [
            {
                "id": recording, "file": format!("{recording}.mkv"), "kind": "video", "origin": "recording",
                "map": [{ "at": 0.0, "broadcast": 0.0, "length": 1000.0 }],
            },
            {
                "id": uuid::Uuid::new_v4().to_string(), "file": "vod.mkv", "kind": "video", "origin": "vod",
                "map": [
                    { "at": 0.0, "broadcast": 0.0, "length": 100.0 },
                    { "at": 100.0, "broadcast": 130.0, "length": 500.0 },
                ],
            },
        ],
        "representative": recording,
        "live": "settled",
    }))
    .unwrap();
    let attachment = |file: &str, kind| Attachment {
        file: file.to_owned(),
        kind,
        chat: None,
    };
    let srv3 = br#"<timedtext format="3"><body><p t="150000" d="2000">after</p><p t="50000" d="2000">before</p></body></timedtext>"#;
    let automatic = attachment(
        "automatic_captions.ja.srv3",
        AttachmentKind::AutomaticCaptions("ja".into()),
    );
    let lines = read(&item, &automatic, srv3).unwrap();
    let placed: Vec<_> = (lines.iter())
        .map(|line| (line.text.as_str(), line.placed(&item, On::Item)))
        .collect();
    assert_eq!(
        placed,
        [
            ("before", Some((50.0, 52.0))),
            ("after", Some((180.0, 182.0)))
        ]
    );
    assert_eq!(lines[1].placed(&item, On::Remote), Some((150.0, 152.0)));
    assert!(
        lines
            .iter()
            .all(|line| line.kind == super::super::LineKind::Caption)
    );

    let publisher = attachment("subtitles.ja.vtt", AttachmentKind::Subtitles(None));
    let vtt = b"WEBVTT\n\n01:40.000 --> 01:41.000\n\xE5\xBE\x8C\n";
    let lines = read(&item, &publisher, vtt).unwrap();
    assert_eq!(lines[0].placed(&item, On::Item), Some((130.0, 131.0)));
    assert_eq!(lines[0].text, "後");

    let other = attachment("thumbnail.vtt", AttachmentKind::Thumbnail);
    assert!(read(&item, &other, vtt).is_none());
    let json3 = attachment("subtitles.ja.json3", AttachmentKind::Subtitles(None));
    assert!(read(&item, &json3, vtt).is_none());
}
