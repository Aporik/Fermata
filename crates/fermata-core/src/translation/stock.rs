//! Cries, greetings and thanks that fill whole chat lines, with Korean that needs no model.
//!
//! A phrase belongs here only when it means the same in any broadcast.

use std::collections::HashMap;
use std::sync::LazyLock;

/// What may stand around a phrase. `?` is none of them, since it changes what a phrase means.
const MARKS: [char; 12] = [
    ' ', '!', '.', ',', '。', '、', '・', '♪', '☆', '★', '♡', '♥',
];

/// What only stretches a phrase. At its end the Korean is drawn out too.
const DRAWN: [char; 8] = ['ー', '〜', '~', 'ぁ', 'ぃ', 'ぅ', 'ぇ', 'ぉ'];

/// Korean and the phrases it stands for. Stretched and repeated forms need no entry.
pub(super) const PHRASES: [(&str, &[&str]); 68] = [
    ("앗싸", &["やったー", "やったぜ", "ヤッター"]),
    ("응~", &["はーい"]),
    ("와아", &["わーい"]),
    ("우오오", &["うおー"]),
    ("꺄아", &["きゃー", "キャー"]),
    ("오", &["お"]),
    ("오오", &["おー"]),
    ("아", &["あ"]),
    ("아~", &["あー"]),
    ("에휴", &["あーあ"]),
    ("오호", &["ほう", "ほー", "ほほう", "ほほー"]),
    ("흠", &["ふむ", "ふむふむ"]),
    ("예이", &["いえーい", "イエーイ", "いえい"]),
    (
        "왔다",
        &["きた", "キタ", "来た", "きちゃ", "キタコレ", "きたこれ"],
    ),
    (
        "수고했어",
        &[
            "おつ",
            "おつです",
            "おつでした",
            "乙",
            "乙です",
            "乙でした",
            "おつかれ",
            "お疲れ",
            "おつかれさま",
            "おつかれさまです",
            "おつかれさまでした",
            "お疲れさま",
            "お疲れさまです",
            "お疲れさまでした",
            "お疲れ様",
            "お疲れ様です",
            "お疲れ様でした",
        ],
    ),
    (
        "좋은 아침",
        &["おはよう", "おはよ", "おは", "おはようございます"],
    ),
    (
        "안녕",
        &[
            "こんにちは",
            "こんにちわ",
            "こんちゃ",
            "こんばんは",
            "こんばんわ",
            "こんばんちゃ",
            "ばいばい",
            "バイバイ",
        ],
    ),
    ("또 봐", &["またね"]),
    ("빠르다", &["はやい", "はや", "早い", "早", "速い"]),
    ("잘 자", &["おやすみ", "おやすみなさい", "おやす"]),
    ("어서 와", &["おかえり", "おかえりなさい"]),
    ("다녀왔어", &["ただいま"]),
    (
        "잘 다녀와",
        &["いってらっしゃい", "いってら", "行ってらっしゃい"],
    ),
    ("만나서 반가워", &["はじめまして", "初めまして"]),
    ("처음 왔어요", &["初見です"]),
    ("오랜만이야", &["おひさ", "お久しぶり", "お久しぶりです"]),
    ("실례할게", &["お邪魔します", "おじゃまします"]),
    (
        "잘 부탁해",
        &["よろしく", "よろしくね", "よろしくお願いします"],
    ),
    (
        "고마워",
        &[
            "ありがとう",
            "ありがと",
            "ありがとうね",
            "ありがとうございます",
            "ありがとうございました",
            "あざす",
            "あざっす",
            "サンクス",
        ],
    ),
    ("고맙다", &["助かる", "たすかる"]),
    ("천만에", &["どういたしまして"]),
    (
        "축하해",
        &["おめでとう", "おめでと", "おめ", "おめでとうございます"],
    ),
    ("힘내", &["がんばれ", "頑張れ", "がんばって", "頑張って"]),
    ("파이팅", &["ファイト", "ふぁいと"]),
    ("나이스", &["ナイス", "ないす"]),
    ("나이스 슈퍼챗", &["ナイスパ", "ないすぱ", "ナイススパチャ"]),
    (
        "나이스 트라이",
        &["ナイストライ", "ないすとらい", "ナイトライ", "ないとらい"],
    ),
    ("괜찮아", &["どんまい", "ドンマイ"]),
    ("아깝다", &["惜しい", "おしい"]),
    ("장하다", &["えらい", "偉い", "えら"]),
    (
        "귀여워",
        &[
            "かわいい",
            "かわい",
            "可愛い",
            "カワイイ",
            "かわよ",
            "かわちい",
        ],
    ),
    (
        "대단해",
        &[
            "すごい",
            "すご",
            "すごいね",
            "すごいです",
            "凄い",
            "すげー",
            "スゲー",
            "すっご",
        ],
    ),
    (
        "너무 대단해",
        &["すごすぎ", "すごすぎる", "凄すぎ", "凄すぎる"],
    ),
    (
        "멋지다",
        &["かっこいい", "カッコいい", "カッコイイ", "かっこよ"],
    ),
    ("최고다", &["最高", "最高です", "さいこう"]),
    ("존귀해", &["尊い", "てぇてぇ"]),
    ("설렌다", &["メロい"]),
    ("감성 넘친다", &["エモい", "えもい"]),
    ("목소리 좋다", &["イケボ", "いけぼ"]),
    ("얼굴 천재", &["顔が良い", "顔がいい"]),
    (
        "좋네",
        &[
            "いいね",
            "いいですね",
            "いいやん",
            "いいじゃん",
            "ええやん",
            "ええね",
        ],
    ),
    (
        "좋아",
        &["好き", "すき", "好きだ", "すこ", "しゅき", "ちゅき"],
    ),
    ("너무 좋아", &["大好き", "だいすき", "だいしゅき"]),
    ("재밌다", &["おもろ", "おもろい", "面白い", "おもしろい"]),
    ("웃기다", &["ウケる", "ワロタ", "わろた"]),
    ("ㅋㅋㅋ", &["草生える", "草はえる", "大草原", "笑"]),
    (
        "기대된다",
        &["わくわく", "ワクワク", "楽しみ", "たのしみ", "楽しみです"],
    ),
    ("대기 중", &["待機"]),
    ("맛있겠다", &["美味しそう", "おいしそう"]),
    ("그렇구나", &["なるほど", "なるほどね", "そうなんだ"]),
    ("그러네", &["たしかに", "確かに", "そうだね", "そうね"]),
    (
        "그건 그렇지",
        &["それはそう", "それはそうだ", "そりゃそう", "そりゃそうだ"],
    ),
    ("인정", &["それな", "わかりみ"]),
    ("알겠어", &["りょ", "りょうかい", "了解", "了解です"]),
    ("오케이", &["おけ", "おっけー", "オッケー", "オーケー"]),
    (
        "어쩔 수 없지",
        &["しょうがない", "しゃーない", "しゃあない", "仕方ない"],
    ),
    (
        "잘 먹었어",
        &[
            "ごちそうさま",
            "ごちそうさまでした",
            "ご馳走様",
            "ご馳走様でした",
        ],
    ),
    ("몸조리 잘해", &["お大事に", "おだいじに"]),
];

static KOREAN: LazyLock<HashMap<String, &str>> = LazyLock::new(|| {
    let phrases = PHRASES.iter();
    phrases
        .flat_map(|&(korean, phrases)| phrases.iter().map(move |phrase| (pressed(phrase), korean)))
        .collect()
});

/// The Korean of a normalized line that holds nothing but stock phrases and marks.
pub(super) fn korean(line: &str) -> Option<String> {
    let mut korean = String::new();
    for part in line.split_inclusive(MARKS) {
        let phrase = part.trim_end_matches(MARKS);
        if !phrase.is_empty() {
            if korean.ends_with(|c| c != ' ') {
                korean.push(' ');
            }
            korean.push_str(phrase_in_korean(phrase)?);
            if phrase.ends_with(DRAWN) && !korean.ends_with('~') {
                korean.push('~');
            }
        }
        korean.extend(part[phrase.len()..].chars().map(|mark| match mark {
            '。' | '・' => '.',
            '、' => ',',
            mark => mark,
        }));
    }
    Some(korean)
}

/// The Korean of the phrase as it is stretched, or without the marks and small vowels that
/// stretch it. A whole vowel inside a word stays, since `きいた` is not `きた`.
fn phrase_in_korean(phrase: &str) -> Option<&'static str> {
    let mut before = ' ';
    let mut bare = phrase.to_owned();
    bare.retain(|c| {
        let stays = !(DRAWN.contains(&c) && stretches(before, c));
        if stays {
            before = c;
        }
        stays
    });
    known(&pressed(phrase)).or_else(|| known(&pressed(&bare)))
}

/// The Korean of the phrase itself, or of the one it repeats.
fn known(pressed: &str) -> Option<&'static str> {
    let find = |phrase: &str| {
        let korean = KOREAN.get(phrase);
        korean.or_else(|| KOREAN.get(phrase.strip_suffix('ー')?))
    };
    let units = pressed
        .char_indices()
        .skip(1)
        .map(|(end, _)| &pressed[..end]);
    let repeated = || {
        units
            .filter(|unit| pressed.replace(unit, "").is_empty())
            .find_map(find)
    };
    find(pressed).or_else(repeated).copied()
}

/// Kana by vowel. A small or repeated vowel after a kana of its row stretches it.
const VOWELS: [&str; 5] = [
    "あかがさざただなはばぱまやらわぁゃアカガサザタダナハバパマヤラワァャ",
    "いきぎしじちぢにひびぴみりぃイキギシジチヂニヒビピミリィ",
    "うくぐすずつづぬふぶぷむゆるぅゅウクグスズツヅヌフブプムユルゥュ",
    "えけげせぜてでねへべぺめれぇエケゲセゼテデネヘベペメレェ",
    "おこごそぞとどのほぼぽもよろをぉょオコゴソゾトドノホボポモヨロヲォョ",
];

/// Whether `c` only draws out the sound of `before`, as in `きたぁ` and `すごーい`.
fn stretches(before: char, c: char) -> bool {
    matches!(c, 'ー' | '〜' | '~')
        || ("あいうえおぁぃぅぇぉアイウエオァィゥェォ".contains(c)
            && VOWELS
                .iter()
                .any(|row| row.contains(before) && row.contains(c)))
}

/// `phrase` with every stretch as one `ー`, so `おおお` and `おぉ〜` both read `おー`. A whole
/// vowel after a `ー` is said anew, as in `あーあ`.
fn pressed(phrase: &str) -> String {
    let mut pressed = String::new();
    // The kana that the stretch draws out.
    let mut drawn = ' ';
    let mut before = ' ';
    for c in phrase.chars() {
        let anew = DRAWN.contains(&before) && !DRAWN.contains(&c);
        if stretches(drawn, c) && !anew {
            if !pressed.ends_with('ー') {
                pressed.push('ー');
            }
        } else if !(drawn == c && matches!(c, 'っ' | 'ッ')) {
            pressed.push(c);
            drawn = c;
        }
        before = c;
    }
    pressed.truncate(pressed.trim_end_matches(['っ', 'ッ']).len());
    pressed
}
