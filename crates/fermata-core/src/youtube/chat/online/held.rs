//! The messages held of one chat, one to a line.

use std::collections::{HashSet, VecDeque};

use crate::youtube::chat::playback::{ChatMessage, next_index};

/// Most messages held. The oldest leave first.
const MOST: usize = 10_000;
/// The first line of a run within a chat, which leaves numbers for older ones.
const WITHIN: u32 = 1 << 30;
/// A page repeats messages only of the pages just before it, as a view that opens again does.
const REPEATED: usize = 1_000;

/// Lines `from` up to but not including `to`.
#[derive(Clone, Debug, PartialEq)]
pub struct Lines {
    pub index: u32,
    /// Past `to` while more can be read.
    pub total: u32,
    /// 0 when nothing older can be read.
    pub from: u32,
    pub to: u32,
    /// Broadcast milliseconds that these lines cover, silence around them included.
    pub first: i32,
    pub last: i32,
    pub messages: Vec<ChatMessage>,
}

/// A run of a chat without holes, in time order.
pub(super) struct Held {
    index: u32,
    /// The line of the first message.
    base: u32,
    /// Nothing older can be read.
    begins: bool,
    /// What left can be read again.
    reads_back: bool,
    messages: VecDeque<ChatMessage>,
    /// Broadcast milliseconds that the run covers.
    start: i32,
    end: i32,
}

impl Held {
    /// An empty run of a broadcast that is on, which serves nothing older again.
    pub fn live() -> Self {
        Self {
            reads_back: false,
            ..Self::replay(0)
        }
    }

    /// An empty run at broadcast millisecond `at` of a replay.
    pub fn replay(at: i32) -> Self {
        let begins = at <= 0;
        Self {
            index: next_index(),
            base: if begins { 0 } else { WITHIN },
            begins,
            reads_back: true,
            messages: VecDeque::new(),
            start: at,
            end: at,
        }
    }

    pub fn index(&self) -> u32 {
        self.index
    }

    pub fn begins(&self) -> bool {
        self.begins
    }

    pub fn from(&self) -> u32 {
        self.base
    }

    pub fn to(&self) -> u32 {
        #[expect(clippy::cast_possible_truncation, reason = "at most MOST")]
        let held = self.messages.len() as u32;
        self.base + held
    }

    pub fn start(&self) -> i32 {
        self.start
    }

    pub fn end(&self) -> i32 {
        self.end
    }

    /// Adds what follows. A message that comes with an earlier time stays where it arrived.
    pub fn append(&mut self, found: impl IntoIterator<Item = ChatMessage>) {
        let mut known: HashSet<String> = (self.messages.iter().rev().take(REPEATED))
            .map(|message| message.id.clone())
            .collect();
        for mut message in found {
            if !known.insert(message.id.clone()) {
                continue;
            }
            if self.messages.is_empty() {
                self.start = self.start.min(message.at);
            }
            self.end = self.end.max(message.at);
            message.at = self
                .messages
                .back()
                .map_or(message.at, |last| last.at.max(message.at));
            message.line = self.to();
            self.messages.push_back(message);
        }
        let spare = self.messages.len().saturating_sub(MOST);
        if spare > 0 {
            self.messages.drain(..spare);
            #[expect(clippy::cast_possible_truncation, reason = "one page")]
            let spare = spare as u32;
            self.base += spare;
            self.start = self.messages[0].at;
            self.begins = !self.reads_back;
        }
    }

    /// Puts what came before in front, of `found`, which overlaps the run. Nothing older there means
    /// that the run starts with the chat.
    pub fn prepend(&mut self, found: Vec<ChatMessage>) {
        let known: HashSet<&str> = (self.messages.iter().take(REPEATED))
            .map(|message| message.id.as_str())
            .collect();
        let older: Vec<_> = (found.into_iter())
            .filter(|message| message.at <= self.start && !known.contains(message.id.as_str()))
            .collect();
        self.begins = older.is_empty();
        for mut message in older.into_iter().rev() {
            if self.base == 0 {
                break;
            }
            self.base -= 1;
            self.start = self.start.min(message.at);
            message.line = self.base;
            self.messages.push_front(message);
        }
    }

    /// The first line after broadcast millisecond `at`.
    pub fn position(&self, at: i32) -> u32 {
        #[expect(clippy::cast_possible_truncation, reason = "at most MOST")]
        let before = self.messages.partition_point(|message| message.at <= at) as u32;
        self.base + before
    }

    /// The held lines of `from` up to `to`.
    pub fn lines(&self, from: u32, to: u32, more: bool) -> Lines {
        let from = from.clamp(self.base, self.to());
        let to = to.clamp(from, self.to());
        let at = |line: u32| (line - self.base) as usize;
        Lines {
            index: self.index,
            total: self.to() + u32::from(more),
            from: if self.begins && from == self.base {
                0
            } else {
                from
            },
            to,
            first: if from == self.base {
                self.start
            } else {
                self.messages[at(from) - 1].at
            },
            last: if to == self.to() {
                self.end
            } else {
                self.messages[at(to)].at
            },
            messages: self.messages.range(at(from)..at(to)).cloned().collect(),
        }
    }
}
