//! What of a line stays as it is, and what the translator is asked for.

use icu_normalizer::ComposingNormalizerBorrowed;
use serde::Serialize;

use super::host::Name;
use super::prompt::unmarked;
use super::{Key, Kind, Model, stock};
use crate::youtube::chat::playback::ChatRun;

const NFKC: ComposingNormalizerBorrowed<'static> = ComposingNormalizerBorrowed::new_nfkc();
/// A shorter song title is likelier an ordinary word.
const SHORTEST_TITLE: usize = 3;

/// Words the models get wrong, with their Korean in chat and in talk.
const TERMS: [(&str, Option<&str>, Option<&str>); 31] = [
    ("初見", Some("처음 왔어요"), Some("처음 온 분")),
    ("こんばんは", Some("안녕"), Some("안녕하세요")),
    ("きちゃ", Some("왔다"), Some("왔다")),
    ("歌枠", Some("노래방송"), Some("노래방송")),
    ("歌ってみた", Some("커버곡"), Some("커버곡")),
    ("スパチャ", Some("슈퍼챗"), Some("슈퍼챗")),
    ("同接", Some("동시 시청자"), Some("동시 시청자")),
    ("推し", Some("최애"), Some("최애")),
    ("枠", Some("방송"), Some("방송")),
    ("草", Some("ㅋㅋㅋ"), None),
    ("ノシ", Some("안녕"), None),
    ("滅", Some("죽겠다"), None),
    ("了解", Some("알겠어"), None),
    ("こちらこそ", Some("나야말로"), None),
    ("こんばんわ", Some("안녕"), Some("안녕하세요")),
    ("お疲れ様", Some("수고했어"), Some("수고하셨어요")),
    ("お疲れさま", Some("수고했어"), Some("수고하셨어요")),
    ("おつかれ", Some("수고했어"), Some("수고하셨어요")),
    ("おかえり", Some("어서 와"), Some("어서 오세요")),
    ("いってらっしゃい", Some("잘 다녀와"), Some("다녀오세요")),
    ("はーい", Some("응~"), Some("네~")),
    ("やったー", Some("앗싸"), Some("앗싸")),
    ("ネタバレ", Some("스포"), Some("스포일러")),
    ("イケボ", Some("멋진 목소리"), Some("멋진 목소리")),
    ("神回", Some("레전드 방송"), Some("레전드 방송")),
    ("身バレ", Some("신상 노출"), Some("신상 노출")),
    ("飯テロ", Some("음식 테러"), Some("음식 테러")),
    ("切り抜き", Some("클립"), Some("클립")),
    ("リアタイ", Some("실시간 시청"), Some("실시간 시청")),
    ("ミュート", Some("음소거"), Some("음소거")),
    ("サムネ", Some("썸네일"), Some("썸네일")),
];

/// Other words that hold a term.
const LOOKALIKES: [&str; 8] = [
    "神回避",
    "神回答",
    "神回復",
    "リアタイヤ",
    "コミュート",
    "中身バレ",
    "はーいい",
    "何やったー",
];

/// NFKC on one line.
pub(super) fn plain(text: &str) -> String {
    let normal = NFKC.normalize(text);
    normal.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Prolonged sound, voicing and repeat marks also draw faces, so they are no letters.
pub(super) fn is_kana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ')
}

pub(super) fn is_kanji(c: char) -> bool {
    matches!(c, '㐀'..='䶿' | '一'..='鿿' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

pub(super) fn is_hangul(c: char) -> bool {
    matches!(c, '가'..='힣')
}

fn is_japanese(c: char) -> bool {
    is_kana(c) || is_kanji(c)
}

/// What an item adds to the prompts of its lines.
#[derive(Clone, Debug, Default)]
pub struct Glossary {
    names: Vec<Name>,
    /// Longest first, so a title inside another never splits it.
    titles: Vec<String>,
}

impl Glossary {
    /// `names` are the host's, from [`super::host`], and `titles` those of the shown setlist.
    pub fn new<'a>(mut names: Vec<Name>, titles: impl IntoIterator<Item = &'a str>) -> Self {
        let mut titles: Vec<String> = (titles.into_iter())
            .map(|title| unmarked(&plain(title)))
            .filter(|title| title.chars().count() >= SHORTEST_TITLE)
            .collect();
        titles.sort_by(|a, b| (b.chars().count().cmp(&a.chars().count())).then(a.cmp(b)));
        titles.dedup();
        names.sort_by(|a, b| a.written.cmp(&b.written));
        Self { names, titles }
    }
}

/// One text to translate, with only the names, terms and titles it holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    kind: Kind,
    /// Normalized, with a token in place of each song title.
    text: String,
    references: Vec<(String, String)>,
    /// Each token and its title.
    titles: Vec<(String, String)>,
}

impl Source {
    fn of(kind: Kind, text: &str, glossary: &Glossary) -> Self {
        let (text, titles) = tokenized(unmarked(text), &glossary.titles);
        let names = (glossary.names.iter())
            .filter(|name| finds(&text, &name.written, true).next().is_some())
            .map(|name| (name.written.clone(), name.hangul.clone()));
        let own = (LOOKALIKES.iter()).fold(text.clone(), |text, word| text.replace(word, " "));
        let terms = TERMS.iter().filter_map(|&(term, chat, talk)| {
            let korean = match kind {
                Kind::Chat => chat,
                Kind::Talk => talk,
            }?;
            holds_term(&own, term).then(|| (term.to_owned(), korean.to_owned()))
        });
        let references = names.chain(terms).collect();
        Self {
            kind,
            text,
            references,
            titles,
        }
    }

    /// Whether the text needs a translator beside its titles.
    fn needed(&self) -> bool {
        match self.kind {
            Kind::Chat => self.text.contains(is_japanese),
            Kind::Talk => {
                let tokens = self.titles.iter().map(|(token, _)| token);
                is_talk(&tokens.fold(self.text.clone(), |text, token| text.replace(token, "")))
            }
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn references(&self) -> &[(String, String)] {
        &self.references
    }

    pub fn key(&self, model: &Model) -> Key {
        Key::of(model, self)
    }

    pub(super) fn holds_each_token_once(&self, korean: &str) -> bool {
        (self.titles.iter()).all(|(token, _)| finds(korean, token, false).count() == 1)
    }

    /// `korean` with the titles back in place of their tokens. A title can hold a token's
    /// letters, so all are placed in one pass.
    pub(super) fn restored(&self, korean: &str) -> String {
        let mut places: Vec<(usize, &str, &str)> = (self.titles.iter())
            .filter_map(|(token, title)| {
                Some((finds(korean, token, false).next()?, &**token, &**title))
            })
            .collect();
        places.sort_unstable();
        let mut text = String::new();
        let mut from = 0;
        for (at, token, title) in places {
            text.push_str(&korean[from..at]);
            text.push_str(title);
            from = at + token.len();
        }
        text + &korean[from..]
    }
}

/// Whether a normalized caption row is translated: it has letters and none of them is Hangul.
pub(super) fn is_talk(text: &str) -> bool {
    text.chars().any(|c| c.is_alphabetic() && c != 'ー') && !text.chars().any(is_hangul)
}

/// Where `word` stands in `text` as a word of its own: outside a longer Latin or katakana word,
/// and with `kanji` also not at the end of a longer kanji word.
fn finds<'a>(text: &'a str, word: &'a str, kanji: bool) -> impl Iterator<Item = usize> + 'a {
    let joins = |outer: Option<char>, edge: Option<char>| {
        let katakana = |c: char| matches!(c, 'ァ'..='ヺ' | 'ー');
        outer.zip(edge).is_some_and(|(outer, edge)| {
            (outer.is_ascii_alphanumeric() && edge.is_ascii_alphanumeric())
                || (katakana(outer) && katakana(edge))
        })
    };
    text.match_indices(word)
        .filter(move |&(at, _)| {
            let before = text[..at].chars().next_back();
            let after = text[at + word.len()..].chars().next();
            let first = word.chars().next();
            let compound = kanji && before.is_some_and(is_kanji) && first.is_some_and(is_kanji);
            !compound && !joins(before, first) && !joins(after, word.chars().next_back())
        })
        .map(|(at, _)| at)
}

/// A single kanji counts only outside a longer kanji word, as `枠` in `歌枠`.
fn holds_term(text: &str, term: &str) -> bool {
    let kanji = |c: Option<char>| c.is_some_and(is_kanji);
    let single = term.chars().count() == 1;
    text.match_indices(term).any(|(at, _)| {
        !single
            || !(kanji(text[..at].chars().next_back())
                || kanji(text[at + term.len()..].chars().next()))
    })
}

/// Puts a token in place of each title, with a space where a letter or digit would run into it.
fn tokenized(mut text: String, titles: &[String]) -> (String, Vec<(String, String)>) {
    let mut tokens: Vec<(String, String)> = Vec::new();
    let mut numbers = 1..;
    for title in titles {
        loop {
            let found = finds(&text, title, false).next();
            let Some(at) = found else { break };
            let token = (numbers.by_ref())
                .map(|number: u32| format!("S{number}"))
                .find(|token| {
                    !text.contains(token.as_str())
                        && !titles.iter().any(|title| title.contains(token.as_str()))
                })
                .expect("numbers never end");
            let (before, after) = (&text[..at], &text[at + title.len()..]);
            let gap = |c: Option<char>| match c {
                Some(c) if c.is_ascii_alphanumeric() => " ",
                _ => "",
            };
            let lead = gap(before.chars().next_back());
            let trail = gap(after.chars().next());
            text = format!("{before}{lead}{token}{trail}{after}");
            tokens.push((token, title.clone()));
        }
    }
    (text, tokens)
}

/// A chat message or a caption sentence in the pieces that stay and the pieces to translate.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Kept(ChatRun),
    /// The source, and the text that follows its Korean.
    Asked(Source, String),
}

impl Message {
    /// A caption sentence, whose Korean is one run of text. `None` leaves it as it is.
    pub fn talk(text: &str, glossary: &Glossary) -> Option<Self> {
        let (_, part) = piece_of(Kind::Talk, text.trim(), glossary)?;
        Some(Self { parts: vec![part] })
    }

    /// `None` leaves the message as it is.
    pub fn chat(runs: &[ChatRun], glossary: &Glossary) -> Option<Self> {
        let mut parts = Vec::new();
        let mut changes = false;
        for run in runs {
            let ChatRun::Text { text } = run else {
                parts.push(Part::Kept(run.clone()));
                continue;
            };
            for (piece, stays) in pieces(text) {
                let part = if stays {
                    None
                } else {
                    piece_of(Kind::Chat, piece, glossary)
                };
                changes |= part.is_some();
                match part {
                    Some((lead, part)) => {
                        parts.push(kept(lead));
                        parts.push(part);
                    }
                    None => parts.push(kept(piece)),
                }
            }
        }
        changes.then_some(Self { parts })
    }

    pub fn sources(&self) -> impl Iterator<Item = &Source> {
        self.parts.iter().filter_map(|part| match part {
            Part::Asked(source, _) => Some(source),
            Part::Kept(_) => None,
        })
    }

    /// The message with the Korean of each source, or `None` while one is missing or rejected.
    pub fn korean(
        &self,
        mut answer: impl FnMut(&Source) -> Option<String>,
    ) -> Option<Vec<ChatRun>> {
        let mut runs: Vec<ChatRun> = Vec::new();
        for part in &self.parts {
            let next = match part {
                Part::Kept(run) => run.clone(),
                Part::Asked(source, after) => ChatRun::Text {
                    text: answer(source)? + after,
                },
            };
            match (runs.last_mut(), next) {
                (_, ChatRun::Text { text }) if text.is_empty() => {}
                (Some(ChatRun::Text { text }), ChatRun::Text { text: more }) => {
                    text.push_str(&more);
                }
                (_, next) => runs.push(next),
            }
        }
        Some(runs)
    }
}

fn kept(text: &str) -> Part {
    Part::Kept(ChatRun::Text {
        text: text.to_owned(),
    })
}

/// Text without emoji or mentions as its leading space and what replaces the rest. `None` for a
/// piece that stays.
fn piece_of<'a>(kind: Kind, piece: &'a str, glossary: &Glossary) -> Option<(&'a str, Part)> {
    let lead = &piece[..piece.len() - piece.trim_start().len()];
    let space = &piece[piece.trim_end().len()..];
    let text = plain(piece);
    let laughter = laughter(&text);
    let (said, laughs) = text.split_at(text.len() - laughter);
    if said.is_empty() && laughter > 0 {
        return Some((lead, kept(&format!("ㅋㅋㅋ{space}"))));
    }
    let source = Source::of(kind, said.trim_end(), glossary);
    if !source.needed() {
        return None;
    }
    let laughs = match laughs.chars().count() {
        0 => String::new(),
        count => "ㅋ".repeat(count.clamp(2, 5)),
    };
    // A title in the line is a token by now, so a song named like a phrase stays.
    if kind == Kind::Chat
        && let Some(korean) = stock::korean(&source.text)
    {
        return Some((lead, kept(&(korean + &laughs + space))));
    }
    Some((lead, Part::Asked(source, laughs + space)))
}

/// Bytes of the `w` and `草` that end the text. A `草` after another kanji belongs to a word, and
/// so does a `w` or two after a Latin letter.
pub(super) fn laughter(text: &str) -> usize {
    let said = text.trim_end_matches(['w', 'W', '草']);
    let mut laughs = &text[said.len()..];
    let before = said.chars().next_back();
    if before.is_some_and(is_kanji) {
        laughs = laughs.strip_prefix('草').unwrap_or(laughs);
    }
    let after = laughs.trim_start_matches(['w', 'W']);
    if before.is_some_and(|c| c.is_ascii_alphabetic()) && laughs.len() - after.len() < 3 {
        laughs = after;
    }
    laughs.len()
}

/// Splits text at emoji and mentions, which stay.
fn pieces(text: &str) -> Vec<(&str, bool)> {
    let mut pieces = Vec::new();
    let mut from = 0;
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let stays = emoji(&text[at..]).max(mention(&text[from..], at - from));
        if stays == 0 {
            at += c.len_utf8();
            continue;
        }
        if from < at {
            pieces.push((&text[from..at], false));
        }
        pieces.push((&text[at..at + stays], true));
        at += stays;
        from = at;
    }
    if from < at {
        pieces.push((&text[from..], false));
    }
    pieces
}

/// Bytes of the emoji that `text` starts with, 0 for none. Characters that show as text by
/// default, such as `♪` and `☆`, are part of titles and stay in the text.
fn emoji(text: &str) -> usize {
    const VARIATION: char = '\u{FE0F}';
    let mut characters = text.char_indices().peekable();
    let Some((_, first)) = characters.next() else {
        return 0;
    };
    let styled = characters.peek().is_some_and(|&(_, c)| c == VARIATION);
    if !styled && !is_emoji(first) {
        return 0;
    }
    let mut joined = false;
    for (at, c) in characters {
        let continues = joined
            || matches!(c, VARIATION | '\u{20E3}' | '\u{200D}')
            || matches!(c, '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}');
        if !continues {
            return at;
        }
        joined = c == '\u{200D}';
    }
    text.len()
}

/// Whether a character shows as an emoji by default.
fn is_emoji(c: char) -> bool {
    matches!(c, '\u{1F000}'..='\u{1FAFF}'
        | '\u{231A}'..='\u{231B}' | '\u{23E9}'..='\u{23EC}' | '\u{23F0}' | '\u{23F3}'
        | '\u{25FD}'..='\u{25FE}' | '\u{2614}'..='\u{2615}' | '\u{2648}'..='\u{2653}'
        | '\u{267F}' | '\u{2693}' | '\u{26A1}' | '\u{26AA}'..='\u{26AB}'
        | '\u{26BD}'..='\u{26BE}' | '\u{26C4}'..='\u{26C5}' | '\u{26CE}' | '\u{26D4}'
        | '\u{26EA}' | '\u{26F2}'..='\u{26F3}' | '\u{26F5}' | '\u{26FA}' | '\u{26FD}'
        | '\u{2705}' | '\u{270A}'..='\u{270B}' | '\u{2728}' | '\u{274C}' | '\u{274E}'
        | '\u{2753}'..='\u{2755}' | '\u{2757}' | '\u{2795}'..='\u{2797}' | '\u{27B0}'
        | '\u{27BF}' | '\u{2B1B}'..='\u{2B1C}' | '\u{2B50}' | '\u{2B55}')
}

/// Bytes of the `@` mention at `at` in a piece without emoji, up to the next space, 0 for none.
fn mention(text: &str, at: usize) -> usize {
    let Some(name) = text[at..].strip_prefix(['@', '＠']) else {
        return 0;
    };
    // An address or a face such as `(@_@)` is no mention.
    let before = text[..at].chars().next_back();
    let opens = before.is_none_or(|c| c.is_whitespace() || is_japanese(c));
    if !opens || !name.starts_with(char::is_alphanumeric) {
        return 0;
    }
    let sign = text.len() - at - name.len();
    sign + name.find(char::is_whitespace).unwrap_or(name.len())
}
