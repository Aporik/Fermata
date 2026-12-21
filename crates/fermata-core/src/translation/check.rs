//! Which answers pass. The checks catch broken output, never a fluent mistranslation.

use super::source::{is_hangul, is_kana, plain};
use super::{Answer, Source, Translator};

/// The Korean of each source, `None` where its answer is missing or rejected.
pub(super) fn read(
    translator: Translator,
    sources: &[&Source],
    answer: &Answer,
) -> Vec<Option<String>> {
    if translator != Translator::Api {
        let korean = accept(sources[0], &answer.text).filter(|_| !answer.cut);
        return vec![korean];
    }
    let mut found: Vec<Vec<&str>> = vec![Vec::new(); sources.len()];
    let mut last = None;
    // Some models reason in the answer itself.
    let text = (answer.text.rsplit_once("</think>")).map_or(&*answer.text, |(_, text)| text);
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some((number, korean)) = numbered(line) {
            last = (number.checked_sub(1)).filter(|&at| at < sources.len());
            if let Some(at) = last {
                found[at].push(korean);
            }
        } else if let Some(at) = last {
            // A line break inside a translation, which rejects it as a doubled number does.
            found[at].push(line);
        }
    }
    if answer.cut
        && let Some(at) = last
    {
        found[at].clear();
    }
    (sources.iter().zip(found))
        .map(|(source, found)| match found[..] {
            [korean] => accept(source, korean),
            _ => None,
        })
        .collect()
}

/// `3: text` as its number and text.
fn numbered(line: &str) -> Option<(usize, &str)> {
    let end = line.find(|c: char| !c.is_ascii_digit())?;
    let text = line[end..].strip_prefix([':', '.', ')', '：'])?;
    Some((line[..end].parse().ok()?, text.trim()))
}

fn accept(source: &Source, answer: &str) -> Option<String> {
    let korean = answer.trim();
    let longest = 3 * source.text().chars().count() + 20;
    let broken = korean.contains(['\n', '\r'])
        || korean.chars().any(is_kana)
        || !korean.chars().any(is_hangul)
        || korean.chars().count() > longest
        || !source.holds_each_token_once(korean);
    let numbers = numbers(korean);
    let lost = (self::numbers(source.text()).iter())
        .any(|number| number.bytes().any(|digit| digit != b'8') && !numbers.contains(number));
    (!broken && !lost).then(|| source.restored(korean))
}

/// Numbers of three or more digits, without the commas in them.
fn numbers(text: &str) -> Vec<String> {
    let text: Vec<char> = plain(text).chars().collect();
    let digit = |at: Option<usize>| {
        at.and_then(|at| text.get(at))
            .is_some_and(char::is_ascii_digit)
    };
    let joined: String = (text.iter().enumerate())
        .filter(|&(at, &c)| !(c == ',' && digit(at.checked_sub(1)) && digit(Some(at + 1))))
        .map(|(_, &c)| c)
        .collect();
    (joined.split(|c: char| !c.is_ascii_digit()))
        .filter(|number| number.len() >= 3)
        .map(str::to_owned)
        .collect()
}
