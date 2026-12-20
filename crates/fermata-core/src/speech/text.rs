use super::{BLANK, Error, Token};
use crate::archive::{Segment, TranscriptSpan, VersionId};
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

    pub(super) fn segments(
        &self,
        tokens: &[Token],
        version: VersionId,
        offset: usize,
        length: usize,
        lag: usize,
    ) -> Vec<Segment> {
        let mut chars = self.characters(tokens);
        if looping(&chars) {
            return Vec::new();
        }
        for (_, ms) in &mut chars {
            *ms = ms.saturating_sub(lag).min(length - 1);
        }
        let mut result = Vec::new();
        let mut text = String::new();
        let mut start = 0;
        let seconds = |ms| (offset + ms) as f64 / 1000.0;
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
                let span = TranscriptSpan::new(seconds(start), seconds(end), Some(version));
                result.push(Segment::new(span, text.trim_end()));
                text.clear();
            }
        }
        result
    }
}

// Nine adjacent copies have eight periods' worth of matching character pairs.
fn looping(chars: &[(char, usize)]) -> bool {
    (1..=20.min(chars.len() / 9)).any(|period| {
        let mut matches = 0;
        chars.iter().zip(&chars[period..]).any(|(a, b)| {
            matches = if a.0 == b.0 { matches + 1 } else { 0 };
            matches >= 8 * period
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lag_clamps_to_chunk_and_stops_at_punctuation_gaps_and_chunk_end() {
        let version = "00000000-0000-4000-8000-000000000001".parse().unwrap();
        for stop in ["。", "！", "？", "!", "?"] {
            let vocab = Vocabulary {
                pieces: ["あ", stop, "い", "う", "え"]
                    .map(|s| Piece::Text(s.into()))
                    .into(),
                punctuation: vec![],
            };
            let tokens: Vec<_> = [80, 320, 320, 1040, 1840]
                .into_iter()
                .enumerate()
                .map(|(id, ms)| Token { id, ms })
                .collect();
            let rows = vocab.segments(&tokens, version, 12_000, 1630, 240);
            let expected = |start, end, text: &str| {
                Segment::new(TranscriptSpan::new(start, end, Some(version)), text)
            };
            assert_eq!(
                rows,
                [
                    expected(12.0, 12.08, &format!("あ{stop}")),
                    expected(12.08, 12.88, "いう"),
                    expected(13.6, 13.63, "え"),
                ]
            );
            assert!(vocab.segments(&[], version, 0, 1000, 240).is_empty());
            let repeated = [Token { id: 0, ms: 80 }; 9];
            assert!(vocab.segments(&repeated, version, 0, 1000, 240).is_empty());
        }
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

    #[test]
    fn only_nine_or_more_consecutive_copies_drop_the_whole_chunk() {
        for (phrase, drop) in [
            ("あ", true),
            ("猫です", true),
            ("abcdefghijklmnopqrst", true),
            ("abcdefghijklmnopqrstu", false),
        ] {
            let repeated = |n| {
                looping(
                    &format!("前{}後", phrase.repeat(n))
                        .chars()
                        .map(|c| (c, 0))
                        .collect::<Vec<_>>(),
                )
            };
            assert!(!repeated(8));
            assert_eq!(repeated(9), drop);
        }
    }
}
