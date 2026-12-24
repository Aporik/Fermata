use super::host::{Host, Name};
use super::sentences::{Sentence, sentences};
use super::*;
use crate::transcripts::original::{CaptionCue, Track};
use crate::youtube::chat::playback::ChatRun;

fn text(text: &str) -> ChatRun {
    ChatRun::Text { text: text.into() }
}

fn emoji(name: &str) -> ChatRun {
    ChatRun::Emoji {
        name: name.into(),
        picture: None,
    }
}

fn glossary(titles: &[&str]) -> Glossary {
    let name = Name {
        written: "水野".into(),
        hangul: "미즈노".into(),
    };
    Glossary::new(vec![name], titles.iter().copied())
}

fn chat(line: &str) -> Option<Message> {
    Message::chat(&[text(line)], &glossary(&[]))
}

/// What the translator is asked for, in order.
fn asked(message: &Message) -> Vec<&str> {
    message.sources().map(Source::text).collect()
}

/// The message with `가` as every translation.
fn shown(message: &Message) -> Vec<ChatRun> {
    message.korean(|_| Some("가".into())).unwrap()
}

/// Answers each request from a script and keeps the prompts.
#[derive(Default)]
struct Script {
    answers: Vec<Result<Answer, Error>>,
    prompts: Vec<String>,
}

impl Script {
    fn new(answers: &[&str]) -> Self {
        let answers = answers.iter().rev().map(|text| Ok(answer(text))).collect();
        Self {
            answers,
            prompts: Vec::new(),
        }
    }
}

impl Writer for Script {
    fn write(&mut self, request: &Request) -> Result<Answer, Error> {
        self.prompts.push(request.prompt.clone());
        self.answers.pop().expect("an unexpected request")
    }
}

fn answer(text: &str) -> Answer {
    Answer {
        text: text.into(),
        cut: false,
    }
}

/// What a translator's answers make of one chat line's only source.
fn answered(line: &str, titles: &[&str], answers: &[&str]) -> Option<String> {
    let message = Message::chat(&[text(line)], &glossary(titles)).unwrap();
    let source = message.sources().next().unwrap();
    let mut script = Script::new(answers);
    let mut found = Vec::new();
    translate(&mut script, Translator::Small, &[source], |answers| {
        found.extend(answers.into_iter().map(|(_, korean)| korean));
    })
    .unwrap();
    assert!(script.answers.is_empty());
    assert_eq!(found.len(), 1);
    found.pop().unwrap()
}

#[test]
fn laughter_is_written_without_the_translator() {
    for line in ["w", "ｗｗｗｗｗｗｗ", "草", "草w"] {
        let message = chat(line).unwrap();
        assert!(asked(&message).is_empty(), "{line}");
        assert_eq!(message.korean(|_| None).unwrap(), [text("ㅋㅋㅋ")]);
    }
    let spaced = chat(" WWW ").unwrap().korean(|_| None).unwrap();
    assert_eq!(spaced, [text(" ㅋㅋㅋ ")]);
    for (line, said, laughs) in [
        ("さむいw", "さむい", "가ㅋㅋ"),
        ("さむい ｗｗｗ", "さむい", "가ㅋㅋㅋ"),
        ("さむいwwwwwwwww", "さむい", "가ㅋㅋㅋㅋㅋ"),
        ("それは草", "それは", "가ㅋㅋ"),
        ("薬草", "薬草", "가"),
        ("薬草w", "薬草", "가ㅋㅋ"),
        ("いいshow", "いいshow", "가"),
        ("いいshow草", "いいshow", "가ㅋㅋ"),
        ("いいBGMwww", "いいBGM", "가ㅋㅋㅋ"),
    ] {
        let message = chat(line).unwrap();
        assert_eq!(asked(&message), [said], "{line}");
        assert_eq!(shown(&message), [text(laughs)], "{line}");
    }
}

#[test]
fn a_line_of_stock_phrases_needs_no_translator() {
    let korean = |line: &str| {
        let message = chat(line).unwrap();
        assert!(asked(&message).is_empty(), "{line}");
        message.korean(|_| None).unwrap()
    };
    for (line, shown) in [
        ("おつ", "수고했어"),
        ("おつかれさまでした。", "수고했어."),
        ("やったーーー!!", "앗싸~!!"),
        ("やっっったぁぁ", "앗싸~"),
        ("やったああああ", "앗싸"),
        ("はーーい", "응~"),
        ("はぁい〜", "응~"),
        ("おおおおお", "오오"),
        ("おぉ！", "오오~!"),
        ("かわいいいい♡", "귀여워♡"),
        ("すごーい", "대단해"),
        ("すごぉいすごーい", "대단해"),
        ("すごっ", "대단해"),
        ("ﾅｲｽ", "나이스"),
        // Repeats, and several phrases in one line.
        ("おつおつ", "수고했어"),
        ("すごいすごいすごい", "대단해"),
        ("わくわく", "기대된다"),
        ("あ〜あ", "에휴"),
        ("かわいーい", "귀여워"),
        ("おつかれ、ありがとう！またね", "수고했어, 고마워! 또 봐"),
        ("おつ!おつ!", "수고했어! 수고했어!"),
        // Laughter.
        ("おつｗｗｗ", "수고했어ㅋㅋㅋ"),
        ("おつ!草", "수고했어!ㅋㅋ"),
        ("草生える", "ㅋㅋㅋ"),
    ] {
        assert_eq!(korean(line), [text(shown)], "{line}");
    }
    // No two phrases read the same with different Korean.
    for (korean, phrases) in stock::PHRASES {
        for phrase in phrases {
            let found = stock::korean(phrase).unwrap();
            assert_eq!(
                found.trim_end_matches('~'),
                korean.trim_end_matches('~'),
                "{phrase}"
            );
        }
    }
    let runs = [text("@さくら おつかれ🎶 "), emoji(":_wave:")];
    let message = Message::chat(&runs, &glossary(&[])).unwrap();
    assert!(asked(&message).is_empty());
    assert_eq!(
        message.korean(|_| None).unwrap(),
        [text("@さくら 수고했어🎶 "), emoji(":_wave:")]
    );
}

#[test]
fn other_lines_near_a_stock_phrase_are_asked_for() {
    for line in [
        // A question, and words that a stretch tells apart.
        "すごい?",
        "はい",
        "はいはい",
        "やった",
        "ううん",
        "うーん",
        "ほぇー",
        "きいた",
        "おぇー",
        "おぃおぃ",
        "よかったね",
        "おおめ",
        "スキー",
        "オメー",
        "おつまみ",
        "おつ、次は何",
        "!",
    ] {
        let sources = chat(line).map_or(0, |message| message.sources().count());
        assert_eq!(sources, usize::from(line != "!"), "{line}");
    }
    // A song named like a phrase stays a title, and captions have a tone of their own.
    let titles = glossary(&["ありがとう"]);
    assert_eq!(Message::chat(&[text("ありがとう!")], &titles), None);
    let talk = Message::talk("お疲れ様。", &glossary(&[])).unwrap();
    let source = talk.sources().next().unwrap();
    let term = ("お疲れ様".to_owned(), "수고하셨어요".to_owned());
    assert_eq!(source.references(), [term]);
}

#[test]
fn chat_without_a_kana_letter_or_a_kanji_stays() {
    for line in [
        "안녕하세요",
        "gg wow",
        "lol www",
        "12:30",
        "https://example.com/",
        "888888",
        "(ﾟ∀ﾟ)",
        "ヾ(≧▽≦)",
        "ーーー",
        "♪♪",
        "",
        "@さくら",
    ] {
        assert_eq!(chat(line), None, "{line}");
    }
}

#[test]
fn text_is_normalized_on_one_line() {
    let message = chat("ﾊﾞﾝｻﾞｲ　さむい\nＡＢＣ").unwrap();
    assert_eq!(asked(&message), ["バンザイ さむい ABC"]);
    assert_eq!(
        message.sources().next(),
        chat("バンザイ さむい ABC").unwrap().sources().next()
    );
}

#[test]
fn emoji_and_mentions_stay_in_place() {
    let runs = [
        emoji(":_wave:"),
        text("👋🏽 あついよ"),
        emoji(":_a:"),
        text("元気？❤\u{FE0F}👨\u{200D}👩\u{200D}👧"),
        emoji(":_b:"),
    ];
    let message = Message::chat(&runs, &glossary(&[])).unwrap();
    assert_eq!(asked(&message), ["あついよ", "元気?"]);
    assert_eq!(
        shown(&message),
        [
            emoji(":_wave:"),
            text("👋🏽 가"),
            emoji(":_a:"),
            text("가❤\u{FE0F}👨\u{200D}👩\u{200D}👧"),
            emoji(":_b:"),
        ]
    );
    let one = |source: &Source| (source.text() == "あついよ").then(|| "가".to_owned());
    assert_eq!(message.korean(one), None);

    let message = chat("@さくら-ch.1 歌って🎶歌って").unwrap();
    assert_eq!(asked(&message), ["歌って", "歌って"]);
    assert_eq!(shown(&message), [text("@さくら-ch.1 가🎶가")]);
    assert_eq!(asked(&chat("さむい(@_@)").unwrap()), ["さむい(@_@)"]);
    assert_eq!(asked(&chat("星☆空♪").unwrap()), ["星☆空♪"]);
}

#[test]
fn song_titles_become_free_tokens_and_come_back() {
    let titles = ["星の歌", "星の歌と海", "Blue", "S1の夜", "二字"];
    let source = |line: &str| {
        let message = Message::chat(&[text(line)], &glossary(&titles)).unwrap();
        message.sources().next().unwrap().clone()
    };
    // The longer title first, and each place its own token.
    let both = source("星の歌と海と星の歌、星の歌2回目");
    assert_eq!(both.text(), "S2とS3、S4 2回目");
    assert_eq!(
        both.restored("S4 그리고 S2, S3 S10"),
        "星の歌 그리고 星の歌と海, 星の歌 S10"
    );
    assert_eq!(source("S2の星の歌").text(), "S2のS3");
    // A Latin title inside a longer word is not the title, and a title can hold a token.
    assert_eq!(source("Bluesが好き").text(), "Bluesが好き");
    assert_eq!(source("S1の夜が好き").text(), "S2が好き");
    assert_eq!(source("S1の夜が好き").restored("S2 좋아"), "S1の夜 좋아");
    assert_eq!(source("二字が好き").text(), "二字が好き");
    // Nothing is left to translate.
    let title = Message::chat(&[text("星の歌！")], &glossary(&titles));
    assert_eq!(title, None);
    assert_eq!(Message::talk("星の歌。", &glossary(&titles)), None);

    let titles = ["星の歌"];
    let line = "星の歌好き";
    let kept = |answers: &[&str]| answered(line, &titles, answers);
    assert_eq!(kept(&["S1 좋아"]).as_deref(), Some("星の歌 좋아"));
    assert_eq!(
        kept(&["노래 좋아", "S1 좋아"]).as_deref(),
        Some("星の歌 좋아")
    );
    assert_eq!(kept(&["S1 S1 좋아", "S12 좋아"]), None);
}

#[test]
fn terms_and_names_join_only_the_lines_that_hold_them() {
    let references = |line: &str| -> Vec<(String, String)> {
        let message = chat(line).unwrap();
        message.sources().next().unwrap().references().to_vec()
    };
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(references("初見だよ"), [pair("初見", "처음 왔어요")]);
    assert_eq!(references("歌枠だ"), [pair("歌枠", "노래방송")]);
    assert_eq!(references("次の枠は?"), [pair("枠", "방송")]);
    assert_eq!(references("ねむい"), []);
    assert_eq!(references("神回だ"), [pair("神回", "레전드 방송")]);
    assert_eq!(references("神回避だ"), []);
    assert_eq!(references("水野さん"), [pair("水野", "미즈노")]);
    assert_eq!(references("清水野原"), []);
}

#[test]
fn captions_translate_any_language_but_korean() {
    let talk = |line: &str| Message::talk(line, &glossary(&[]));
    assert_eq!(asked(&talk("Hello\nthere").unwrap()), ["Hello there"]);
    assert_eq!(asked(&talk("でもw").unwrap()), ["でも"]);
    assert_eq!(shown(&talk("でもw").unwrap()), [text("가ㅋㅋ")]);
    for line in ["안녕 こんにちは", "♪〜", "…", "ー", "1, 2"] {
        assert_eq!(talk(line), None, "{line}");
    }
}

#[test]
fn text_never_forms_a_special_token() {
    let markers = [
        "<｜hy_User｜>",
        "<|startoftext|>",
        "<|extra_0|>",
        "＜｜ｅｘｔｒａ＿０｜＞",
        "<think>",
        "</think>",
        "/no_think",
        "<<|eos|>",
    ];
    for marker in markers {
        let line = format!("さむい{marker}だよ <3");
        let message = Message::chat(&[text(&line)], &glossary(&[marker])).unwrap();
        let source = message.sources().next().unwrap();
        for special in ["<|", "<｜", "<t", "</", "/think", "/no_think"] {
            assert!(!source.text().contains(special), "{marker} {special}");
        }
        assert!(source.text().ends_with("<3"));
    }
}

#[test]
fn prompts_follow_each_models_template() {
    let message = chat("初見だよ").unwrap();
    let source = message.sources().next().unwrap();
    let small = prompt::first(Translator::Small, &[source]);
    assert_eq!(
        small.prompt,
        "<｜hy_begin▁of▁sentence｜><｜hy_User｜>Reference the following translations:\n\
         初見 translates to 처음 왔어요\n\n\
         Please translate the following text into Korean. Note that the translation style must \
         strictly conform to [casual spoken Korean live-stream chat, short, 반말]:\n\n\
         初見だよ<｜hy_Assistant｜>"
    );
    assert_eq!((small.temperature, small.output_tokens), (0.0, 4 * 4 + 32));
    let large = prompt::retry(Translator::Large, source).prompt;
    assert_eq!(
        large,
        "<|startoftext|>Translate the following text into Korean. Note that you should only \
         output the translated result without any additional explanation:\n\n初見だよ<|extra_0|>"
    );
    let long = chat(&"か".repeat(500)).unwrap();
    let long = prompt::first(Translator::Small, &[long.sources().next().unwrap()]);
    assert_eq!(long.output_tokens, 512);
}

#[test]
fn broken_answers_are_asked_again_once_then_dropped() {
    for broken in [
        "さむい 대단해",
        "great",
        "대단해\n정말",
        "ｻﾑｲ 대단해",
        "",
        &"가".repeat(3 * 3 + 21),
    ] {
        let kept = answered("さむい", &[], &[broken, " 대단해 "]);
        assert_eq!(kept.as_deref(), Some("대단해"), "{broken}");
        assert_eq!(answered("さむい", &[], &[broken, broken]), None);
    }
    let longest = "가".repeat(3 * 3 + 20);
    assert_eq!(answered("さむい", &[], &[&longest]), Some(longest));
    for (line, korean) in [
        ("1,200人だ", "1200명이야"),
        ("同接1200人", "1,200명이야"),
        ("さむい88888", "대단해"),
        ("あと12分", "조금 남았어"),
    ] {
        assert_eq!(answered(line, &[], &[korean]).as_deref(), Some(korean));
    }
    assert_eq!(answered("1200人だ", &[], &["많아", "12000명"]), None);

    let message = chat("さむい").unwrap();
    let source = message.sources().next().unwrap();
    let mut script = Script::new(&["", "대단해"]);
    script.answers[1] = Ok(Answer {
        text: "대단해".into(),
        cut: true,
    });
    let mut found = Vec::new();
    translate(&mut script, Translator::Large, &[source], |answers| {
        found.extend(answers.into_iter().map(|(_, korean)| korean));
    })
    .unwrap();
    assert_eq!(found, [Some("대단해".to_owned())]);
    assert!(script.prompts[1].contains("without any additional explanation"));
}

#[test]
fn an_error_leaves_the_line_unanswered() {
    let messages: Vec<Message> = ["いち", "に。"].iter().filter_map(|l| chat(l)).collect();
    let sources: Vec<&Source> = messages.iter().flat_map(Message::sources).collect();
    let mut script = Script::new(&["하나"]);
    script.answers.insert(0, Err(Error::Timeout));
    let mut found = Vec::new();
    let end = translate(&mut script, Translator::Small, &sources, |answers| {
        found.extend(answers);
    });
    assert_eq!(end, Err(Error::Timeout));
    assert_eq!(found, [(0, Some("하나".to_owned()))]);
}

#[test]
fn an_api_gets_numbered_lines_and_each_passes_alone() {
    let glossary = glossary(&[]);
    let mut messages: Vec<Message> = (0..22)
        .map(|n| Message::chat(&[text(&format!("いいね{n}"))], &glossary).unwrap())
        .collect();
    messages.insert(0, Message::talk("こんばんは。", &glossary).unwrap());
    let sources: Vec<&Source> = messages.iter().flat_map(Message::sources).collect();
    let mut first = "<think>1: 생각</think>\n좋아요:\n".to_owned();
    for number in 1..=20 {
        match number {
            // Missing, doubled, broken over two lines, rejected.
            3 => {}
            4 => first += "4: 넷\n4: 넷\n",
            5 => first += "5: 다\n섯\n",
            6 => first += "6: ろく\n",
            _ => first += &format!("{number}. 좋아 {number}\n"),
        }
    }
    first += "21: 없는 번호\n";
    let mut script = Script::new(&[
        "1: 안녕하세요",
        &first,
        "1: 셋",
        "1: 넷",
        "다섯",
        "여섯",
        "1: 이십일\n2: 이십이",
    ]);
    let mut found = vec![None; sources.len()];
    let mut together = Vec::new();
    translate(&mut script, Translator::Api, &sources, |answers| {
        together.push(answers.len());
        for (at, korean) in answers {
            assert_eq!(found[at], None);
            found[at] = Some(korean);
        }
    })
    .unwrap();
    assert_eq!(together, [1, 16, 1, 1, 1, 1, 2]);
    let found: Vec<Option<String>> = found.into_iter().map(Option::unwrap).collect();
    let found: Vec<Option<&str>> = found.iter().map(Option::as_deref).collect();
    assert_eq!(
        found[..3],
        [Some("안녕하세요"), Some("좋아 1"), Some("좋아 2")]
    );
    assert_eq!(found[3..7], [Some("셋"), Some("넷"), None, None]);
    assert_eq!(found[21..], [Some("이십일"), Some("이십이")]);
    assert!(script.prompts[1].contains("\n20: いいね19\n"));
    assert!(!script.prompts[1].contains("21:") && !script.prompts[1].contains("こんばんは"));
    assert!(script.prompts[2].ends_with("\n1: いいね2\n"));
}

#[test]
fn a_failed_retry_keeps_the_lines_accepted_before_it() {
    let messages: Vec<Message> = ["いち", "に。"].iter().filter_map(|l| chat(l)).collect();
    let sources: Vec<&Source> = messages.iter().flat_map(Message::sources).collect();
    // The second line is missing. Answers come from the end of the list.
    let mut script = Script::new(&["1: 하나"]);
    script.answers.insert(0, Err(Error::Timeout));
    let mut found = Vec::new();
    let end = translate(&mut script, Translator::Api, &sources, |answers| {
        found.extend(answers);
    });
    assert_eq!(end, Err(Error::Timeout));
    assert_eq!(found, [(0, Some("하나".to_owned()))]);
}

#[test]
fn an_api_answer_cut_short_loses_only_its_last_line() {
    let messages: Vec<Message> = ["いち", "に。"].iter().filter_map(|l| chat(l)).collect();
    let sources: Vec<&Source> = messages.iter().flat_map(Message::sources).collect();
    let cut = Answer {
        text: "1: 하나\n2: 두".into(),
        cut: true,
    };
    let read = check::read(Translator::Api, &sources, &cut);
    assert_eq!(read, [Some("하나".to_owned()), None]);
    let times = answer("1: 다음은\n3:00이야\n2. 1.5배");
    let read = check::read(Translator::Api, &sources, &times);
    assert_eq!(read, [None, Some("1.5배".to_owned())]);
    assert_eq!(
        check::read(Translator::Api, &sources[..1], &answer("1.5배 대단해")),
        [None]
    );
    let reasoning = Answer {
        text: "<think>\n1: 하나\n2: 둘".into(),
        cut: true,
    };
    let read = check::read(Translator::Api, &sources, &reasoning);
    assert_eq!(read, [None, None]);
}

#[test]
fn a_key_names_all_that_went_into_the_answer() {
    let model = Model::File("a".into());
    let key = |line: &str, glossary: &Glossary, model: &Model| {
        let message = Message::chat(&[text(line)], glossary).unwrap();
        message.sources().next().unwrap().key(model)
    };
    let none = Glossary::default();
    let named = glossary(&["星の歌"]);
    // What a line does not hold, and laughter, change nothing.
    assert_eq!(
        key("さむいね", &none, &model),
        key("さむいねww", &named, &model)
    );
    assert_ne!(
        key("水野さん", &none, &model),
        key("水野さん", &named, &model)
    );
    let corrected = glossary(&["星の歌と海"]);
    let line = "星の歌と海が好き";
    assert_ne!(key(line, &named, &model), key(line, &corrected, &model));
    assert_ne!(
        key("さむいね", &none, &model),
        key("さむいね", &none, &Model::File("b".into()))
    );
    let api = |address, name| Model::api(address, name);
    assert_ne!(api("https://a", "b"), api("https://ab", ""));
    assert_ne!(
        key("さむいね", &none, &api("https://a", "b")),
        key("さむいね", &none, &api("https://a", "c"))
    );
    let talk = Message::talk("さむいね", &none).unwrap();
    assert_ne!(
        talk.sources().next().unwrap().key(&model),
        key("さむいね", &none, &model)
    );
    // Two hosts whose names share a word read it apart.
    let other = Glossary::new(
        vec![Name {
            written: "水野".into(),
            hangul: "스이노".into(),
        }],
        [],
    );
    assert_ne!(
        key("水野さん", &other, &model),
        key("水野さん", &named, &model)
    );
}

fn track(cues: &[(f64, f64, &str)]) -> Track {
    Track {
        cues: (cues.iter())
            .map(|&(start, end, text)| CaptionCue {
                start,
                end,
                text: text.into(),
            })
            .collect(),
        parted: vec![false; cues.len()],
    }
}

fn joined(sentences: &[Sentence]) -> Vec<&str> {
    sentences.iter().map(|s| s.text.as_str()).collect()
}

#[test]
fn broken_rows_join_into_one_sentence() {
    let mut track = track(&[
        (0.0, 1.0, "今日は"),
        (2.5, 3.0, "とても\n寒いです。"),
        (3.0, 4.0, "明日も"),
        (5.6, 6.0, "寒いかな？"),
        (6.0, 7.0, "それは草w"),
        (7.0, 8.0, "そして"),
        (8.0, 9.0, "안녕"),
        (9.0, 10.0, "次は"),
        (10.0, 11.0, "冬「です。」"),
        (11.0, 12.0, "はい"),
    ]);
    let found = sentences(&track);
    assert_eq!(
        joined(&found),
        [
            "今日は とても 寒いです。",
            "明日も",
            "寒いかな?",
            "それは草w",
            "そして",
            "次は 冬「です。」",
            "はい",
        ]
    );
    assert_eq!(
        (found[0].cues.clone(), found[0].start, found[0].end),
        (0..2, 0.0, 3.0)
    );
    track.parted[1] = true;
    assert_eq!(
        joined(&sentences(&track))[..2],
        ["今日は", "とても 寒いです。"]
    );
}

#[test]
fn a_sentence_ends_at_its_limits() {
    let ten = "あ".repeat(10);
    // Punctuated: 80 characters, then 12 seconds.
    let mut rows: Vec<(f64, f64, &str)> = (0..9)
        .map(|n| (f64::from(n), f64::from(n + 1), &*ten))
        .collect();
    rows.push((20.0, 21.0, "はい。"));
    assert_eq!(sentences(&track(&rows))[0].cues, 0..8);
    let mut rows: Vec<(f64, f64, &str)> = (0..5)
        .map(|n| (f64::from(n * 3), f64::from(n * 3 + 3), "あの"))
        .collect();
    rows.push((20.0, 21.0, "はい。"));
    assert_eq!(sentences(&track(&rows))[0].cues, 0..4);
    // One ended row in 11: 40 characters, then 6 seconds.
    let mut rows: Vec<(f64, f64, &str)> = (0..10)
        .map(|n| (f64::from(n), f64::from(n + 1), &*ten))
        .collect();
    rows.push((20.0, 21.0, "はい。"));
    assert_eq!(sentences(&track(&rows))[0].cues, 0..4);
    for row in &mut rows {
        row.2 = "あの";
    }
    assert_eq!(sentences(&track(&rows))[0].cues, 0..6);
}

#[test]
fn overlapping_cues_stay_apart_and_touching_ones_join() {
    let found = sentences(&track(&[
        (0.0, 10.0, "長い字幕"),
        (1.0, 2.0, "上の"),
        (2.0, 3.0, "字幕"),
        (10.0, 11.0, "次の"),
        (11.0, 12.0, "字幕。"),
    ]));
    assert_eq!(joined(&found), ["長い字幕", "上の", "字幕", "次の 字幕。"]);
}

fn cue(start: f64, text: &str) -> CaptionCue {
    CaptionCue {
        start,
        end: start + 1.0,
        text: text.into(),
    }
}

/// The names found for `channel`, and the prompts it took.
fn host(channel: &str, cues: &[CaptionCue], answers: &[&str]) -> (Vec<(String, String)>, usize) {
    let mut host = Host::new(channel, cues);
    let mut script = Script::new(answers);
    while host.pending() {
        host.read(&mut script, Translator::Small).unwrap();
    }
    assert!(script.answers.is_empty());
    let names = (host.names().iter()).map(|n| (n.written.clone(), n.hangul.clone()));
    (names.collect(), script.prompts.len())
}

#[test]
fn a_kana_or_latin_name_needs_no_request() {
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let found = host("みずのカナ Ch.", &[cue(5.0, "はい、みずのカナです。")], &[]);
    assert_eq!(
        found,
        (vec![pair("みずの", "미즈노"), pair("カナ", "카나")], 0)
    );
    let found = host("Yuki Channel", &[cue(5.0, "ゆうきだよ")], &[]);
    assert_eq!(found, (vec![pair("ゆうき", "유우키")], 0));
    let found = host("Ririka Ch.", &[cue(5.0, "Ririkaです")], &[]);
    assert_eq!(found, (vec![pair("Ririka", "리리카")], 0));
    let found = host("きっしょう", &[cue(5.0, "きっしょうと申します")], &[]);
    assert_eq!(found, (vec![pair("きっしょう", "킷쇼우")], 0));
}

#[test]
fn a_kanji_name_reads_as_the_channels_latin_word() {
    let cues = [
        cue(100.0, "ゲストの佐藤です。"),
        cue(101.0, "佐藤です。"),
        cue(102.0, "水野でございます。"),
        cue(500.0, "神崎です。"),
    ];
    let wrong = "Nice to meet you, I'm Sato.";
    let mut answers = vec![wrong; 24];
    answers.extend(["Hello, I'm Mizuna.", "Nice to meet you, I'm Mizuno."]);
    let (names, requests) = host("Mizuno - 朝 -", &cues, &answers);
    assert_eq!(names, [("水野".to_owned(), "미즈노".to_owned())]);
    assert_eq!(requests, 26);

    let full = host(
        "Kana Mizuno",
        &[cue(0.0, "水野花奈です")],
        &["I am Mizuno Kana."],
    );
    assert_eq!(full.0, [("水野花奈".to_owned(), "미즈노카나".to_owned())]);
}

#[test]
fn a_host_who_never_says_the_name_is_read_from_the_channels_kanji() {
    let mizuno = [("水野".to_owned(), "미즈노".to_owned())];
    let channel = "【公式】水野花奈 歌枠 / Kana Mizuno";
    let found = host(channel, &[cue(5.0, "こんばんは。")], &["I'm Mizuno."]);
    assert_eq!(found, (mizuno.to_vec(), 1));

    // Ordinary words that end like an introduction neither come first nor crowd it out.
    let talk =
        ["雑談です。", "大丈夫です。", "最高でした。", "水野です。"].map(|text| cue(5.0, text));
    let mut answers = vec!["I'm Mizuno."];
    answers.extend(["Hello."; 72]);
    assert_eq!(host(channel, &talk, &answers), (mizuno.to_vec(), 73));

    // A surname of three kanji, whose first two read as no word of the name.
    let mut answers = vec!["I'm Mizuno."; 24];
    answers.push("I'm Mizunoe.");
    let (names, _) = host("水野江 / Mizunoe Kana", &[], &answers);
    assert_eq!(names, [("水野江".to_owned(), "미즈노에".to_owned())]);

    // A lone Latin word can be English that also spells romaji.
    for channel in ["映画 / Movie", "未来 Future Ch.", "水野花奈"] {
        assert_eq!(host(channel, &[], &[]), (vec![], 0), "{channel}");
    }
}

#[test]
fn an_api_lists_its_readings_once() {
    let mut host = Host::new("Mizuno Ch.", &[cue(0.0, "水野です")]);
    let mut script = Script::new(&["<think>Mizuna?</think>1. suino\n2. mizuno"]);
    host.read(&mut script, Translator::Api).unwrap();
    assert!(!host.pending());
    assert_eq!(host.names()[0].hangul, "미즈노");
}

#[test]
fn a_channel_without_the_reading_asks_nothing() {
    for (channel, words) in [
        ("水野ちゃんねる", "水野です"),
        ("ゲーム部屋", "ゲームです"),
        ("ゲーム部屋", "みずのです"),
        ("ゲーム ライブ", "水野です"),
        ("A I", "愛実です"),
        ("ーーー", "ーーーです"),
        ("Mizuno", ""),
        ("Ai", "愛実です"),
    ] {
        let cues = [cue(0.0, words)];
        assert_eq!(host(channel, &cues, &[]), (vec![], 0), "{channel}");
    }
    assert_eq!(host("Mizuno", &[], &[]), (vec![], 0));
}

#[test]
fn a_search_reads_three_words_and_keeps_its_place_after_an_error() {
    let cues = [
        cue(0.0, "一番です"),
        cue(1.0, "二番です"),
        cue(2.0, "三番です"),
        cue(3.0, "水野です"),
    ];
    let (names, requests) = host("Mizuno", &cues, &["Sato"; 72]);
    assert_eq!((names.len(), requests), (0, 72));

    let mut search = Host::new("Mizuno", &cues[3..]);
    let model = Model::File("a".into());
    let key = search.key(&model);
    let same_words = [cue(9.0, "どうも、水野です。")];
    assert_eq!(key, Host::new("Mizuno", &same_words).key(&model));
    assert_ne!(key, Host::new("Mizuna", &cues[3..]).key(&model));
    let mut script = Script::new(&["I'm Mizuno."]);
    script.answers.push(Err(Error::Cancelled));
    let before = search.clone();
    assert_eq!(
        search.read(&mut script, Translator::Small),
        Err(Error::Cancelled)
    );
    assert_eq!(search, before);
    search.read(&mut script, Translator::Small).unwrap();
    assert!(!search.pending());
    assert_eq!(search.key(&model), key);
    assert_eq!(search.names().len(), 1);
}
