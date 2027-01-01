use super::{BLANK, Error, Token};
use crate::captions::file::Cue;
use serde::Deserialize;
use std::{fs::File, path::Path};

/// A cue ends before a silence of this many milliseconds.
const SILENCE: usize = 800;
/// A cue ends after a `、` once it has this many characters.
const CLAUSE: usize = 20;
/// A cue has at most this many characters, and the punctuation marks that follow them.
const LONGEST: usize = 40;
/// A cue ends this many milliseconds after its last letter, even if the next one starts before.
const LINGER: usize = 2000;

#[derive(Deserialize)]
struct Tokenizer {
    pieces: Vec<(String, f32, String)>,
}

enum Piece {
    Byte(u8),
    Text(String),
}

pub(super) struct Vocabulary {
    pieces: Vec<Piece>,
    punctuation: Vec<char>,
}

impl Vocabulary {
    pub(super) fn load(folder: &Path, punctuation: Vec<char>) -> Result<Self, Error> {
        let file = File::open(folder.join("tokenizer.json")).map_err(|_| Error::Model)?;
        let tokenizer: Tokenizer = serde_json::from_reader(file).map_err(|_| Error::Model)?;
        if tokenizer.pieces.len() != BLANK {
            return Err(Error::Model);
        }
        let mut pieces = Vec::with_capacity(BLANK);
        for (text, _, kind) in tokenizer.pieces {
            pieces.push(match kind.as_str() {
                "byte" => {
                    let hex = text
                        .strip_prefix("<0x")
                        .and_then(|s| s.strip_suffix('>'))
                        .ok_or(Error::Model)?;
                    Piece::Byte(u8::from_str_radix(hex, 16).map_err(|_| Error::Model)?)
                }
                "unknown" => Piece::Text(" ⁇ ".into()),
                "control" => Piece::Text(String::new()),
                "normal" => Piece::Text(text.replace('▁', " ")),
                _ => return Err(Error::Model),
            });
        }
        Ok(Self {
            pieces,
            punctuation,
        })
    }

    fn characters(&self, tokens: &[Token]) -> Vec<(char, usize)> {
        let mut chars = Vec::new();
        let mut bytes = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            let token = tokens[i];
            match &self.pieces[token.id] {
                Piece::Text(s) => {
                    chars.extend(s.chars().map(|c| (c, token.ms)));
                    i += 1;
                }
                Piece::Byte(_) => {
                    bytes.clear();
                    let mut at = i;
                    while let Some(t) = tokens.get(i)
                        && let Piece::Byte(b) = self.pieces[t.id]
                    {
                        bytes.push(b);
                        i += 1;
                    }
                    // SentencePiece emits one replacement per invalid byte.
                    for chunk in bytes.utf8_chunks() {
                        for c in chunk.valid().chars() {
                            chars.push((c, tokens[at].ms));
                            at += c.len_utf8();
                        }
                        for _ in chunk.invalid() {
                            chars.push(('�', tokens[at].ms));
                            at += 1;
                        }
                    }
                }
            }
        }
        let mut kept = Vec::new();
        for &(c, ms) in &chars {
            if self.punctuation.contains(&c)
                && matches!(kept.last(), Some((prev, _)) if char::is_whitespace(*prev))
            {
                kept.pop();
            }
            kept.push((c, ms));
        }
        kept
    }

    /// Cues from `tokens` of a chunk `length` milliseconds long, whose labels come `lag`
    /// milliseconds late. Joined, they are the chunk's text without the spaces between them. A
    /// cue can outlast the start of the next one, and the chunk.
    pub(super) fn cues(&self, tokens: &[Token], length: usize, lag: usize) -> Vec<Cue> {
        let mut chars = self.characters(tokens);
        for (_, ms) in &mut chars {
            *ms = ms.saturating_sub(lag).min(length - 1);
        }
        let mut cues: Vec<Timed> = Vec::new();
        let mut open: Option<Timed> = None;
        // Whether the open cue ends at the next character that is no punctuation mark.
        let mut due = false;
        for (c, ms) in chars {
            let mark = self.punctuation.contains(&c);
            if let Some(cue) = &open
                && !mark
                && !c.is_whitespace()
            {
                // A cue that starts in the same frame as the next one would not show.
                if (due || ms.saturating_sub(cue.voiced) >= SILENCE) && ms > cue.start {
                    cues.extend(open.take());
                }
                due = false;
            }
            if open.is_none() && c.is_whitespace() {
                continue;
            }
            let cue = open.get_or_insert_with(|| Timed {
                start: ms,
                voiced: ms,
                text: String::new(),
            });
            cue.text.push(c);
            if !mark && !c.is_whitespace() {
                cue.voiced = ms;
            }
            let count = cue.text.chars().count();
            due |= matches!(c, '。' | '！' | '？' | '!' | '?')
                || (c == '、' && count >= CLAUSE)
                || count >= LONGEST;
        }
        cues.extend(open);
        let seconds = |ms: usize| ms as f64 / 1000.0;
        (cues.iter())
            .map(|cue| Cue {
                start: seconds(cue.start),
                end: seconds(cue.voiced + LINGER),
                text: cue.text.trim_end().to_owned(),
            })
            .collect()
    }
}

/// A cue in milliseconds while it grows.
struct Timed {
    start: usize,
    /// When its last letter starts.
    voiced: usize,
    text: String,
}

#[cfg(test)]
mod tests {
    use super::super::FRAME;
    use super::*;

    fn vocabulary(pieces: &[&str]) -> Vocabulary {
        Vocabulary {
            pieces: (pieces.iter().map(|&piece| Piece::Text(piece.into()))).collect(),
            punctuation: "。、！？!?".chars().collect(),
        }
    }

    /// One token per piece, at these milliseconds.
    fn tokens(ms: &[usize]) -> Vec<Token> {
        let ms = ms.iter().copied().enumerate();
        ms.map(|(id, ms)| Token { id, ms }).collect()
    }

    /// The cues of `text` with one token per character, `silent` seconds of pause before the
    /// characters at these places and 80 ms between the others.
    fn spoken(text: &str, silent: &[(usize, f64)]) -> Vec<Cue> {
        let chars: Vec<String> = text.chars().map(String::from).collect();
        let pieces: Vec<&str> = chars.iter().map(String::as_str).collect();
        let vocab = vocabulary(&pieces);
        let mut ms = 0;
        let times: Vec<usize> = (0..pieces.len())
            .map(|index| {
                let pause = silent.iter().find(|(place, _)| *place == index);
                ms += pause.map_or(FRAME, |(_, seconds)| (seconds * 1000.0) as usize);
                ms
            })
            .collect();
        let cues = vocab.cues(&tokens(&times), ms + 1000, 0);
        let joined: String = cues.iter().map(|cue| cue.text.as_str()).collect();
        let bare = |text: &str| text.replace(' ', "");
        assert_eq!(bare(&joined), bare(text));
        cues
    }

    fn texts(cues: &[Cue]) -> Vec<&str> {
        cues.iter().map(|cue| cue.text.as_str()).collect()
    }

    #[test]
    fn a_cue_ends_after_a_sentence_and_before_a_silence() {
        for stop in ["。", "！", "？", "!", "?"] {
            let text = format!("はい{stop}そう です");
            let cues = spoken(&text, &[(3, 0.4)]);
            assert_eq!(texts(&cues), [&format!("はい{stop}"), "そう です"]);
        }
        assert_eq!(texts(&spoken("はいそう", &[(2, 0.72)])), ["はいそう"]);
        assert_eq!(texts(&spoken("はい そう", &[(3, 0.72)])), ["はい", "そう"]);
        assert!(spoken("", &[]).is_empty());
    }

    #[test]
    fn a_long_cue_ends_after_a_comma_and_at_40_characters_at_the_latest() {
        let (short, long) = ("あ".repeat(18), "い".repeat(19));
        let text = format!("{short}、{long}、うえ");
        assert_eq!(
            texts(&spoken(&text, &[])),
            [&format!("{short}、{long}、"), "うえ"]
        );
        let text = format!("{long}、うえ");
        assert_eq!(texts(&spoken(&text, &[])), [&format!("{long}、"), "うえ"]);
        let text = "あ".repeat(95);
        let counts: Vec<_> = (spoken(&text, &[]).iter())
            .map(|cue| cue.text.chars().count())
            .collect();
        assert_eq!(counts, [40, 40, 15]);
    }

    #[test]
    fn a_punctuation_mark_joins_the_cue_before_it() {
        // After a pause, which then ends the cue as it would have without the mark.
        let cues = spoken("はい。そう", &[(2, 2.0)]);
        assert_eq!(texts(&cues), ["はい。", "そう"]);
        assert_eq!(
            texts(&spoken("はい、そう", &[(2, 1.0)])),
            ["はい、", "そう"]
        );
        // After 40 characters, and after another mark.
        let full = "あ".repeat(40);
        let text = format!("{full}。！うえ");
        assert_eq!(texts(&spoken(&text, &[])), [&format!("{full}。！"), "うえ"]);
        // With nothing before it, it stands alone.
        assert_eq!(texts(&spoken("。はい", &[])), ["。", "はい"]);
    }

    #[test]
    fn a_cue_ends_2_seconds_after_its_last_letter_whenever_the_next_one_starts() {
        let times = |cues: &[Cue]| -> Vec<_> { cues.iter().map(|c| (c.start, c.end)).collect() };
        let cues = spoken(
            "え。あ。いうえおかきくけこさしすせそた",
            &[(2, 3.0), (4, 0.4)],
        );
        assert_eq!(times(&cues), [(0.08, 2.08), (3.16, 5.16), (3.64, 6.76)]);
        // A mark does not move the end, however late it comes.
        let cues = spoken("はい。そう", &[(2, 2.0)]);
        assert_eq!(times(&cues), [(0.08, 2.16), (2.24, 4.32)]);
        // A mark alone counts from its own time.
        assert_eq!(times(&spoken("。はい", &[])), [(0.08, 2.08), (0.16, 2.24)]);
    }

    #[test]
    fn times_come_before_their_labels_by_the_lag_and_start_with_the_chunk() {
        let vocab = vocabulary(&["は。", "い", "う"]);
        // Both clamp to the chunk's start, where a cue of the first alone would not show.
        let cues = vocab.cues(&tokens(&[80, 160, 1600]), 1630, 240);
        let times: Vec<_> = cues.iter().map(|cue| (cue.start, cue.end)).collect();
        assert_eq!(texts(&cues), ["は。い", "う"]);
        assert_eq!(times, [(0.0, 2.0), (1.36, 3.36)]);
    }

    #[test]
    fn a_phrase_repeated_nine_times_stays() {
        let vocab = vocabulary(&["きゃあ"]);
        let repeated = [Token { id: 0, ms: 80 }; 9];
        let cues = vocab.cues(&repeated, 1000, 0);
        let text: String = cues.iter().map(|cue| cue.text.as_str()).collect();
        assert_eq!(text, "きゃあ".repeat(9));
    }

    #[test]
    fn byte_fallback_controls_and_punctuation() {
        let vocab = Vocabulary {
            pieces: vec![
                Piece::Text(" A ".into()),
                Piece::Text("!".into()),
                Piece::Text(String::new()),
                Piece::Byte(0xe3),
                Piece::Byte(0x81),
                Piece::Byte(0x82),
            ],
            punctuation: vec!['!'],
        };
        let ids = [0, 2, 1, 3, 4, 5, 3, 4];
        let tokens = ids.map(|id| Token { id, ms: 0 });
        assert_eq!(
            vocab
                .characters(&tokens)
                .iter()
                .map(|s| s.0)
                .collect::<String>(),
            " A!あ��"
        );
    }
}
