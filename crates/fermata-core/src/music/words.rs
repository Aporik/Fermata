//! Parsing and matching vocabulary. Non-song words stay conservative: when unsure, keep the song.
//! The shared word lists below compare by `super::key`.

use std::collections::HashSet;
use std::sync::LazyLock;

use icu_normalizer::ComposingNormalizerBorrowed;

/// Keep punctuation inside these labels, including the bilingual opening's slash.
pub(super) fn talk_label(body: &str) -> bool {
    let mut label = ComposingNormalizerBorrowed::new_nfkc()
        .normalize(body)
        .to_ascii_lowercase();
    label.retain(|c| !c.is_whitespace());
    let label = label.trim_matches(['~', '〜', ':']);
    matches!(
        label,
        "配信開始/streamstart"
            | "声入り"
            | "枠start"
            | "opstart"
            | "画面入り&声入り"
            | "音声開始"
            | "開幕"
    ) || label
        .strip_prefix("mc")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Protect individual performances inside an otherwise unlabelled talk list.
pub(super) fn performance(line: &str) -> bool {
    let mut line = ComposingNormalizerBorrowed::new_nfkc()
        .normalize(line)
        .to_ascii_lowercase();
    if [
        "🎶",
        "🎤",
        "🎵",
        "アカペラ",
        "あかぺら",
        "替え歌",
        "一節",
        "歌唱",
        "弾き語り",
        "曲目",
        "サビ",
        "リテイク",
        "歌い直し",
    ]
    .iter()
    .any(|cue| line.contains(cue))
    {
        return true;
    }
    let boundary = |c: char| !c.is_alphanumeric();
    if line
        .split(boundary)
        .any(|word| matches!(word, "chorus" | "retake"))
        || ["take", "retake"].iter().any(|cue| {
            line.match_indices(cue).any(|(at, _)| {
                !line[..at].ends_with(char::is_alphanumeric)
                    && line[at + cue.len()..]
                        .trim_start()
                        .starts_with(|c: char| c.is_ascii_digit())
            })
        })
    {
        return true;
    }
    line.retain(|c| !c.is_whitespace());
    ["acapella", "acappella", "acapela", "acappela"]
        .iter()
        .any(|cue| line.contains(cue))
}

/// Whole bodies that are never songs, compared after removing outer arrows and bracketed parts.
pub const NON_SONGS: &[&str] = &[
    // Japanese
    "開始",
    "配信開始",
    "スタート",
    "終了",
    "配信終了",
    "エンディング",
    "オープニング",
    "トーク",
    "フリートーク",
    "オープニングトーク",
    "エンディングトーク",
    "アフタートーク",
    "雑談",
    "挨拶",
    "ご挨拶",
    "mc",
    "休憩",
    "待機",
    "告知",
    "お知らせ",
    "スパチャ",
    "スパチャ読み",
    "スーパーチャット",
    "乾杯",
    "スクショ",
    "じゃんけん",
    "途中から再開",
    "再開",
    "お疲れ様でした",
    "おつかれさまでした",
    "ありがとうございました",
    "締め",
    "おわり",
    "終わり",
    // Korean
    "시작",
    "방송시작",
    "종료",
    "방송종료",
    "오프닝",
    "엔딩",
    "토크",
    "프리토크",
    "오프닝토크",
    "엔딩토크",
    "잡담",
    "인사",
    "휴식",
    "대기",
    "공지",
    "슈퍼챗",
    "슈챗",
    "슈퍼챗읽기",
    "마무리",
    // English
    "start",
    "streamstart",
    "end",
    "streamend",
    "op",
    "ed",
    "opening",
    "ending",
    "talk",
    "freetalk",
    "openingtalk",
    "endingtalk",
    "chat",
    "break",
    "intermission",
    "announcement",
    "announcements",
    "superchat",
    "superchats",
    "superchatreading",
];

/// Whole bodies that name a part of the broadcast, compared as [`NON_SONGS`] are. A possible talk
/// list still counts them as lines, unlike [`NON_SONGS`].
pub const TALK_LABELS: &[&str] = &[
    "OP雑談",
    "ED雑談",
    "OPトーク",
    "EDトーク",
    "MCトーク",
    "OPスタート",
    "枠スタート",
    "配信スタート",
    "歌枠スタート",
    "配信start",
    "歌枠start",
    "画面入り",
    "告知タイム",
    "お知らせタイム",
    "スパチャタイム",
    "スパチャ読みタイム",
    "メン限告知",
    "宣伝",
    "あいさつ",
    "はじまり",
    "おまけ",
    "準備",
    "チューニング",
    "アンケート",
    "感想",
    "反省会",
    "お疲れ様",
    "おつかれさま",
    "ご視聴ありがとうございました",
];

/// Phrases that make any body a non-song.
pub const NON_SONG_PARTS: &[&str] = &["スクショタイム", "じゃんけんタイム"];

/// A leading word in brackets or before a colon that marks a talk or notice line.
pub const HEADER_WORDS: &[&str] = &[
    "告知",
    "宣伝",
    "お知らせ",
    "連絡",
    "雑談",
    "トーク",
    "mc",
    "スクショ",
    "休憩",
    "スパチャ",
    "공지",
    "토크",
    "잡담",
    "휴식",
    "talk",
    "notice",
    "announcement",
];

/// Next-stream announcements name a stream kind together with a schedule word.
pub const ANNOUNCED: &[&str] = &["歌枠", "ファンクラブ", "メン限"];
pub const SCHEDULE: &[&str] = &[
    "明日",
    "来週",
    "次回",
    "開催",
    "開設",
    "告知",
    "宣伝",
    "お知らせ",
    "時から",
];

/// Raw-line headers that reopen a song section. Matched by containment.
pub const SONG_HEADERS: &[&str] = &[
    "setlist",
    "songlist",
    "セットリスト",
    "セトリ",
    "アンコール",
    "encore",
    "세트리스트",
    "셋리스트",
    "셋리",
    "노래목록",
    "앵콜",
    "앙코르",
];
/// Bracketed tags on a time whose song is on the tree line below.
pub const ENCORES: &[&str] = &["アンコール", "encore", "アンコール / Encore"];
/// Contains a song header word but lists songs not sung.
pub const NOT_SONG_HEADERS: &[&str] = &["セトリ外"];

/// Raw-line headers that start a talk section. Matched whole, but decoration may surround them and a
/// note in parentheses may follow.
pub const TALK_HEADERS: &[&str] = &[
    "talk",
    "talks",
    "freetalk",
    "talktimestamp",
    "talktimestamps",
    "トーク",
    "フリートーク",
    "雑談",
    "mc",
    "アフタートーク",
    "エンディングトーク",
    "トークタイムスタンプ",
    "雑談タイムスタンプ",
    "告知",
    "お知らせ",
    "宣伝",
    "ライブ告知",
    "ワンマンライブ告知",
    "重大告知",
    "토크",
    "프리토크",
    "잡담",
    "공지",
];

/// Trailing labels that name a version of the same song, before an optional `ver` or `version`.
pub const VERSION_LABELS: &[&str] = &[
    "piano",
    "acoustic",
    "guitar",
    "short",
    "long",
    "full",
    "live",
    "cover",
    "selfcover",
    "instrumental",
    "inst",
    "offvocal",
    "karaoke",
    "originalkaraoke",
    "remix",
    "remaster",
    "remastered",
    "tv",
    "tvsize",
    "english",
    "fromthefirsttake",
    "thefirsttake",
    "弾き語り",
    "ピアノ",
    "アコースティック",
    "カラオケ",
    "オフボーカル",
];

/// Labels in a recording name that mark a performance other than the studio original.
pub const PERFORMANCE_LABELS: &[&str] = &[
    "live",
    "instrumental",
    "inst",
    "offvocal",
    "karaoke",
    "originalkaraoke",
    "カラオケ",
    "オフボーカル",
];

/// First-time marks, dropped before display with the brackets around them.
pub const FIRST_MARKS: &[&str] = &["初", "オケ初", "初見", "初歌唱", "初披露"];

/// Bracket pairs. Body cleanup, labels and promotion share them.
pub const BRACKETS: &[(char, char)] = &[
    ('(', ')'),
    ('（', '）'),
    ('[', ']'),
    ('［', '］'),
    ('【', '】'),
    ('「', '」'),
    ('『', '』'),
    ('〈', '〉'),
    ('《', '》'),
    ('〔', '〕'),
    ('<', '>'),
    ('＜', '＞'),
    ('{', '}'),
];

/// Characters that join a start and end time.
pub const RANGE: &[char] = &['~', '～', '〜', '-', '－', '–', '—', 'ー', '‐'];

/// Glyphs that draw a tree under a song.
pub const TREE: &[char] = &[
    '├', '└', '┗', '┣', '┠', '┃', '│', 'ㄴ', '┝', '┕', '╰', '┖', '┡', '┞',
];

/// Talk markers that stamps and emoji removal keep.
pub const TALK_EMOJI: &[char] = &['💬', '🗨', '📢', '📣'];

/// Symbols in the emoji ranges that real titles use.
pub const TITLE_SYMBOLS: &[char] = &[
    '★', '☆', '♡', '♥', '♪', '♫', '♬', '♭', '♯', '♀', '♂', '✿', '⚡', '❤', '✕', '✖', '♠', '♣', '♦',
    '♢', '♤', '♧', '♩', '☀', '☁', '☂', '☃', '☪', '☯', '✝', '✞', '❀', '❁', '✧', '✦',
];

/// Decoration skipped before an ordinal prefix.
pub const ORDINAL_DECORATION: &[char] = &['★', '☆', '♪', '♫', '♬', '♡', '♥', '❤', '♀', '♂'];

/// Separators of an artist into credited pieces. `+` stays inside names like `livetune+`. `・` both
/// separates names and joins one, so pieces are read either way.
pub const ARTIST_MARKS: &[char] = &[
    '×', '✕', ',', '，', '、', '·', '&', '＆', '／', '/', '=', '＝', '(', ')', '（', '）', '[',
    ']', '【', '】', '「', '」', '『', '』', '〈', '〉', '《', '》',
];
pub const ARTIST_WORDS: &[&str] = &["featuring", "feat", "ft", "starring", "with", "from", "cv"];

/// Word lists as comparison keys.
pub struct Keys {
    pub non_songs: HashSet<String>,
    pub talk_labels: HashSet<String>,
    pub non_song_parts: Vec<String>,
    pub header_words: HashSet<String>,
    pub announced: Vec<String>,
    pub schedule: Vec<String>,
    pub song_headers: Vec<String>,
    pub not_song_headers: Vec<String>,
    pub talk_headers: HashSet<String>,
    pub version_labels: HashSet<String>,
    pub performance_labels: Vec<String>,
    pub first_marks: HashSet<String>,
    pub encores: HashSet<String>,
}

pub static KEYS: LazyLock<Keys> = LazyLock::new(|| {
    fn keys<T: FromIterator<String>>(words: &[&str]) -> T {
        words.iter().map(|word| super::key(word)).collect()
    }
    Keys {
        non_songs: keys(NON_SONGS),
        talk_labels: keys(TALK_LABELS),
        non_song_parts: keys(NON_SONG_PARTS),
        header_words: keys(HEADER_WORDS),
        announced: keys(ANNOUNCED),
        schedule: keys(SCHEDULE),
        song_headers: keys(SONG_HEADERS),
        not_song_headers: keys(NOT_SONG_HEADERS),
        talk_headers: keys(TALK_HEADERS),
        version_labels: keys(VERSION_LABELS),
        performance_labels: keys(PERFORMANCE_LABELS),
        first_marks: keys(FIRST_MARKS),
        encores: keys(ENCORES),
    }
});
