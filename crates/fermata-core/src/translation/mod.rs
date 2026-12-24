//! Korean for chat lines and caption sentences: what the translator is asked, which answers pass
//! and what the Workspace keeps. The app runs the translator and shows the result.
//!
//! A [`Message`] splits a line into what stays and its [`Source`]s. The app looks their keys up in
//! the Workspace, hands the missing ones to [`translate`] and saves the results of each answer as
//! they come.

mod check;
pub mod host;
mod prompt;
pub mod sentences;
mod source;
mod stock;
#[cfg(test)]
mod tests;

use std::fmt::{self, Write};

use serde::Serialize;
use sha2::{Digest, Sha256};

pub use crate::language::Error;
pub use source::{Glossary, Message, Source};

/// Part of every [`Key`]. Bump it after any change to what this module asks or accepts.
const PROMPT_VERSION: u32 = 2;
/// The most lines one request to an API holds.
pub const API_LINES: usize = 20;

/// Who said the line, which sets the Korean's tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Chat,
    Talk,
}

/// What answers the requests, which sets only how a prompt is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Translator {
    /// Hy-MT3 1.8B. Its prompts carry its chat template.
    Small,
    /// Hy-MT3 7B. Its prompts carry its chat template.
    Large,
    /// A model behind an API. Its prompts are the content of one user message.
    Api,
}

/// One completion as plain text.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub prompt: String,
    /// Room for the answer alone. A model that reasons first needs more.
    pub output_tokens: u32,
    /// 0 is greedy.
    pub temperature: f32,
    pub top_k: u32,
    pub top_p: f32,
    pub min_p: f32,
    pub seed: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub text: String,
    /// The answer ended at the output limit.
    pub cut: bool,
}

impl Answer {
    /// An answer that no check accepts, for a line that the model refuses.
    pub fn unanswered() -> Self {
        Self {
            text: String::new(),
            cut: true,
        }
    }
}

/// A loaded or connected translator. An error, unlike a rejected answer, says nothing about the
/// line, so nothing is saved for it.
pub trait Writer {
    fn write(&mut self, request: &Request) -> Result<Answer, Error>;
}

/// The model that answered, as part of a [`Key`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    /// The SHA-256 of a local model's file, in lowercase hex.
    File(String),
    /// The SHA-256 of a service's address and model name, in lowercase hex.
    Api(String),
}

impl Model {
    pub fn api(address: &str, name: &str) -> Self {
        let mut hex = String::new();
        for byte in digest(&(address, name)) {
            write!(hex, "{byte:02x}").expect("writing to a string");
        }
        Self::Api(hex)
    }
}

/// Names a saved answer by all that went into it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(pub(crate) [u8; 32]);

impl Key {
    fn of(model: &Model, asked: &impl Serialize) -> Self {
        Self(digest(&(PROMPT_VERSION, model, asked)))
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({:02x?})", &self.0[..4])
    }
}

fn digest(value: &impl Serialize) -> [u8; 32] {
    let bytes = serde_json::to_vec(value).expect("keys serialize");
    Sha256::digest(bytes).into()
}

/// Asks for every source in the order given and hands `done` what each answer settles, by the
/// sources' indexes: the Korean, or `None` once the retry is rejected too. Stops at the first
/// error, which leaves the rest unanswered. An API gets neighbours of one kind together.
pub fn translate(
    writer: &mut impl Writer,
    translator: Translator,
    sources: &[&Source],
    mut done: impl FnMut(Vec<(usize, Option<String>)>),
) -> Result<(), Error> {
    let lines = if translator == Translator::Api {
        API_LINES
    } else {
        1
    };
    let mut from = 0;
    for run in sources.chunk_by(|a, b| a.kind() == b.kind()) {
        for batch in run.chunks(lines) {
            let answer = writer.write(&prompt::first(translator, batch))?;
            let mut accepted = Vec::new();
            let mut rejected = Vec::new();
            for (at, korean) in check::read(translator, batch, &answer)
                .into_iter()
                .enumerate()
            {
                match korean {
                    Some(korean) => accepted.push((from + at, Some(korean))),
                    None => rejected.push(at),
                }
            }
            // Before the first retry, which can fail.
            if !accepted.is_empty() {
                done(accepted);
            }
            for at in rejected {
                let answer = writer.write(&prompt::retry(translator, batch[at]))?;
                let korean = check::read(translator, &[batch[at]], &answer).pop();
                done(vec![(from + at, korean.flatten())]);
            }
            from += batch.len();
        }
    }
    Ok(())
}
