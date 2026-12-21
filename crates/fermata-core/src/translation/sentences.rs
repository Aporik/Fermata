//! Joins caption rows that break one sentence, so the translator reads it whole.

use std::ops::Range;

use super::source::{is_talk, laughter, plain};
use crate::transcripts::original::Track;

/// The longest pause inside a sentence, in seconds.
const PAUSE: f64 = 1.5;
/// Times closer than this touch.
const TOUCH: f64 = 0.001;

/// How long a joined sentence may grow.
struct Most {
    characters: usize,
    seconds: f64,
}

const PUNCTUATED: Most = Most {
    characters: 80,
    seconds: 12.0,
};
/// For a track whose rows seldom end a sentence, such as automatic captions.
const UNPUNCTUATED: Most = Most {
    characters: 40,
    seconds: 6.0,
};

/// Consecutive cues to translate as one, shown from the first one's start to the last one's end.
#[derive(Clone, Debug, PartialEq)]
pub struct Sentence {
    /// Indexes among the track's cues.
    pub cues: Range<usize>,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Every cue that is translated, alone or joined, in order. A cue that stays as it is belongs to
/// no sentence and parts its neighbours.
pub fn sentences(track: &Track) -> Vec<Sentence> {
    let cues = &track.cues;
    let texts: Vec<String> = cues.iter().map(|cue| plain(&cue.text)).collect();
    let ended = texts.iter().filter(|text| ends(text)).count();
    let most = if ended * 10 < texts.len() {
        UNPUNCTUATED
    } else {
        PUNCTUATED
    };
    let overlaps = overlaps(track);
    let mut found: Vec<Sentence> = Vec::new();
    let mut characters = 0;
    for (at, (cue, text)) in cues.iter().zip(&texts).enumerate() {
        if !is_talk(text) {
            continue;
        }
        let count = text.chars().count();
        if let Some(open) = found.last_mut()
            && open.cues.end == at
            && !ends(&texts[at - 1])
            && !track.parted[at]
            && !overlaps[at - 1]
            && !overlaps[at]
            && cue.start - open.end <= PAUSE
            && cue.end - open.start <= most.seconds
            && characters + count <= most.characters
        {
            open.cues.end = at + 1;
            open.end = cue.end;
            open.text.push(' ');
            open.text.push_str(text);
            characters += count;
            continue;
        }
        characters = count;
        found.push(Sentence {
            cues: at..at + 1,
            start: cue.start,
            end: cue.end,
            text: text.clone(),
        });
    }
    found
}

/// Whether normalized text ends a sentence, closing brackets aside. Laughter does too.
fn ends(text: &str) -> bool {
    laughter(text) > 0
        || (text.trim_end_matches(['」', '』', ')', '"'])).ends_with(['。', '!', '?', '.'])
}

/// For each cue, whether another one shows at the same time.
fn overlaps(track: &Track) -> Vec<bool> {
    let cues = &track.cues;
    let mut shown_until = f64::NEG_INFINITY;
    (cues.iter().enumerate())
        .map(|(at, cue)| {
            let before = cue.start < shown_until - TOUCH;
            let next = cues.get(at + 1);
            shown_until = shown_until.max(cue.end);
            before || next.is_some_and(|next| next.start < cue.end - TOUCH)
        })
        .collect()
}
