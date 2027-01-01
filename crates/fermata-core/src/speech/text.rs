use super::{BLANK, Error, Token};
use crate::captions::file::Cue;
use serde::Deserialize;
use std::{fs::File, path::Path};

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
    /// milliseconds late.
    pub(super) fn cues(&self, tokens: &[Token], length: usize, lag: usize) -> Vec<Cue> {
        let mut chars = self.characters(tokens);
        for (_, ms) in &mut chars {
            *ms = ms.saturating_sub(lag).min(length - 1);
        }
        let mut result = Vec::new();
        let mut text = String::new();
        let mut start = 0;
        let seconds = |ms| ms as f64 / 1000.0;
        for (i, &(c, ms)) in chars.iter().enumerate() {
            if text.is_empty() {
                if c.is_whitespace() {
                    continue;
                }
                start = ms;
            }
            text.push(c);
            let next = chars.get(i + 1).map(|&(_, time)| time);
            if let Some(time) = next
                && !matches!(c, '。' | '！' | '？' | '!' | '?')
                && time - ms < 800
            {
                continue;
            }
            let end = (ms + 80).min(next.unwrap_or(length));
            // A punctuation mark and the next word can share the very first
            // frame. Keep them together if a split would create an empty span.
            if end > start {
                result.push(Cue {
                    start: seconds(start),
                    end: seconds(end),
                    text: text.trim_end().to_owned(),
                });
                text.clear();
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocabulary(pieces: &[&str]) -> Vocabulary {
        Vocabulary {
            pieces: (pieces.iter().map(|&piece| Piece::Text(piece.into()))).collect(),
            punctuation: vec![],
        }
    }

    /// One token per piece, at these milliseconds.
    fn tokens(ms: &[usize]) -> Vec<Token> {
        let ms = ms.iter().copied().enumerate();
        ms.map(|(id, ms)| Token { id, ms }).collect()
    }

    #[test]
    fn lag_clamps_to_chunk_and_stops_at_punctuation_gaps_and_chunk_end() {
        for stop in ["。", "！", "？", "!", "?"] {
            let vocab = vocabulary(&["あ", stop, "い", "う", "え"]);
            let cues = vocab.cues(&tokens(&[80, 320, 320, 1040, 1840]), 1630, 240);
            let expected = |start, end, text: &str| Cue {
                start,
                end,
                text: text.into(),
            };
            assert_eq!(
                cues,
                [
                    expected(0.0, 0.08, &format!("あ{stop}")),
                    expected(0.08, 0.88, "いう"),
                    expected(1.6, 1.63, "え"),
                ]
            );
            assert!(vocab.cues(&[], 1000, 240).is_empty());
        }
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
