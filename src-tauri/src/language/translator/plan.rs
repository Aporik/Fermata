//! What to ask for next, from the newest lists, and what the page was told.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fermata_core::archive::ItemId;
use fermata_core::transcripts::original::Track;
use fermata_core::translation::sentences::{Sentence, sentences};
use fermata_core::translation::{Glossary, Key, Message, Model, Source};
use fermata_core::youtube::chat::playback::{ChatMessage, ChatRun};

use super::commands::{
    KoreanMessage, KoreanSentence, TranslationEvent, WantedCaptions, WantedChat, WantedLines,
};
use super::lexicon::Search;
use super::{Engine, Translator};
use crate::chat::{Known, MOST_LINES, live};
use crate::media::{Library, lock};

/// A cue that starts this soon counts as on the screen, in seconds.
const SOON: f64 = 10.;
const CAPTIONS_AHEAD: f64 = 120.;
const CHAT_AHEAD: i32 = 60_000;
/// A corrected setlist or channel name applies after this long.
pub(super) const FRESH: Duration = Duration::from_secs(30);

/// The captions the page shows, and the sentences they are translated in.
pub(super) struct CaptionTrack {
    pub item: ItemId,
    /// Changes with anything that would put an answer on another cue.
    pub revision: String,
    pub track: Track,
    pub sentences: Vec<Sentence>,
}

impl CaptionTrack {
    pub fn new(item: ItemId, track: Track) -> Self {
        Self {
            item,
            // Two items can hold the same captions, or none.
            revision: format!("{item}-{}", track.revision()),
            sentences: sentences(&track),
            track,
        }
    }
}

/// Where an answer shows.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Place {
    Sentence {
        revision: Arc<str>,
        index: u32,
    },
    Message {
        /// `None` for chat that is still recorded.
        index: Option<u32>,
        line: u32,
        id: String,
    },
}

/// One message or sentence with everything it needs.
struct Line {
    place: Place,
    message: Message,
    keys: Vec<Key>,
    on_screen: bool,
    /// Its Korean may go into the Workspace.
    saves: bool,
    /// The page has it.
    told: bool,
}

impl Line {
    fn new(place: Place, message: Message, model: &Model, on_screen: bool) -> Self {
        Self {
            place,
            keys: message.sources().map(|source| source.key(model)).collect(),
            message,
            on_screen,
            saves: true,
            told: false,
        }
    }
}

pub(super) struct Job {
    pub source: Source,
    pub key: Key,
    on_screen: bool,
    /// The answer goes into the Workspace, not only to the page's online chat.
    pub saves: bool,
}

/// What a request is for.
pub(super) enum Work {
    Lines(Vec<Job>),
    /// The host's name, which waits for the lines on the screen.
    Name(Search),
}

#[derive(Default)]
pub(super) struct Plan {
    /// The version of the lists it follows, and when it was made.
    made: Option<(u64, Instant)>,
    /// Something else that it depends on changed.
    stale: bool,
    item: Option<ItemId>,
    /// In the order they are asked for.
    lines: Vec<Line>,
    queue: VecDeque<Job>,
    /// In requests now, and whether for the screen.
    busy: HashMap<Key, bool>,
    /// Of the lines above, `None` for a rejected one.
    answers: HashMap<Key, Option<String>>,
    /// What the page has, by the answers it was made of.
    told: HashMap<Place, Vec<Key>>,
    epoch: u64,
}

impl Plan {
    pub fn on_screen(&self) -> bool {
        self.busy.values().any(|on_screen| *on_screen)
            || self.queue.front().is_some_and(|job| job.on_screen)
    }

    pub fn answer(&mut self, key: Key, korean: Option<String>) {
        self.answers.insert(key, korean);
    }

    #[cfg(test)]
    pub fn follows(&self, version: u64) -> bool {
        !self.stale && self.made.is_some_and(|(made, _)| made == version)
    }

    #[cfg(test)]
    pub fn is_done(&self) -> bool {
        self.queue.is_empty() && self.busy.is_empty()
    }

    /// Whether no request runs.
    #[cfg(test)]
    pub fn is_free(&self) -> bool {
        self.busy.is_empty()
    }

    /// Something that the lines depend on changed.
    pub fn again(&mut self) {
        self.stale = true;
    }

    /// `jobs` are no longer in a request.
    pub fn end(&mut self, jobs: &[Job], failed: bool) {
        for job in jobs {
            self.busy.remove(&job.key);
        }
        self.stale |= failed;
    }

    /// Jobs on the screen come first and go alone, up to `most` of one kind.
    fn take(&mut self, most: usize) -> Vec<Job> {
        let Some(first) = self.queue.front() else {
            return Vec::new();
        };
        let (kind, on_screen) = (first.source.kind(), first.on_screen);
        let fits = |job: &Job| job.source.kind() == kind && job.on_screen == on_screen;
        let mut taken = Vec::new();
        // Lines of one kind and place stand together.
        while taken.len() < most && self.queue.front().is_some_and(fits) {
            taken.extend(self.queue.pop_front());
        }
        self.busy
            .extend(taken.iter().map(|job| (job.key, job.on_screen)));
        taken
    }

    /// What the page does not have yet of the finished lines.
    fn news(&mut self) -> [Option<TranslationEvent>; 2] {
        let mut sentences: (Option<Arc<str>>, Vec<KoreanSentence>) = Default::default();
        let mut messages: (Option<u32>, Vec<KoreanMessage>) = Default::default();
        for line in &mut self.lines {
            if line.told {
                continue;
            }
            let Some(runs) = korean(&line.message, &line.keys, &self.answers) else {
                continue;
            };
            line.told = true;
            self.told.insert(line.place.clone(), line.keys.clone());
            match &line.place {
                Place::Sentence { revision, index } => {
                    sentences.0 = Some(revision.clone());
                    sentences.1.push(KoreanSentence {
                        index: *index,
                        text: text(runs),
                    });
                }
                Place::Message { index, line, id } => {
                    messages.0 = *index;
                    messages.1.push(KoreanMessage {
                        line: *line,
                        id: id.clone(),
                        runs,
                    });
                }
            }
        }
        let captions = sentences.0.map(|revision| TranslationEvent::Captions {
            revision: revision.to_string(),
            sentences: sentences.1,
        });
        let chat = (!messages.1.is_empty()).then_some(TranslationEvent::Chat {
            index: messages.0,
            messages: messages.1,
        });
        [captions, chat]
    }
}

/// The message in Korean once each of its sources has an answer.
fn korean(
    message: &Message,
    keys: &[Key],
    answers: &HashMap<Key, Option<String>>,
) -> Option<Vec<ChatRun>> {
    // It asks for its sources in the order that gave the keys.
    let mut keys = keys.iter();
    message.korean(|_| answers.get(keys.next()?)?.clone())
}

/// A sentence's Korean, which holds no emoji.
pub(super) fn text(runs: Vec<ChatRun>) -> String {
    (runs.into_iter())
        .filter_map(|run| match run {
            ChatRun::Text { text } => Some(text),
            _ => None,
        })
        .collect()
}

/// What of one list is shown, and what comes next.
type Wanted = [Vec<Line>; 2];

impl Translator {
    /// Plans again when the lists or anything under them changed, and shows what is already
    /// known. Returns the version of the lists that it followed.
    pub(super) fn refresh(&self, library: &Library, engine: &Engine) -> u64 {
        let mut plan = lock(&self.plan);
        let (version, epoch, captions, chat, track) = {
            let desk = lock(&self.desk);
            let track = (desk.captions.as_ref()).and_then(|wanted| {
                let mut tracks = desk.tracks.iter();
                tracks.find(|track| track.revision == wanted.revision)
            });
            (
                desk.version,
                desk.epoch,
                desk.captions.clone(),
                desk.chat.clone(),
                track.cloned(),
            )
        };
        let old = |made: Instant| made.elapsed() >= FRESH && (captions.is_some() || chat.is_some());
        if !plan.stale && (plan.made).is_some_and(|(seen, made)| seen == version && !old(made)) {
            return version;
        }
        plan.made = Some((version, Instant::now()));
        plan.stale = false;
        if plan.epoch != epoch {
            plan.epoch = epoch;
            plan.told.clear();
        }
        plan.item =
            (track.as_ref().map(|track| track.item)).or(chat.as_ref().map(|chat| chat.item));
        let glossary = plan
            .item
            .map(|item| self.glossary(library, engine, item, track.as_deref()));
        let [cues, later] = match (&captions, &track, &glossary) {
            (Some(wanted), Some(track), Some(glossary)) => {
                sentences_at(wanted, track, glossary, &engine.model)
            }
            _ => Wanted::default(),
        };
        // While the page moves to another item, its two lists can name different ones.
        let chat = chat.filter(|chat| plan.item == Some(chat.item));
        let [shown, ahead] = match (&chat, &glossary) {
            (Some(wanted), Some(glossary)) => messages_at(library, wanted, glossary, &engine.model),
            _ => Wanted::default(),
        };
        plan.lines = [cues, shown, later, ahead].into_iter().flatten().collect();
        self.fill(library, &mut plan);
        let told = self.tell(&mut plan);
        lock(&self.counts).1.cached += told;
        self.mark(&plan, engine);
        version
    }

    /// Finds what the Workspace has and queues the rest, each distinct text once.
    fn fill(&self, library: &Library, plan: &mut Plan) {
        let Plan {
            lines,
            queue,
            busy,
            answers,
            told,
            ..
        } = plan;
        let wanted: HashSet<Key> = lines
            .iter()
            .flat_map(|line| line.keys.iter().copied())
            .collect();
        answers.retain(|key, _| wanted.contains(key));
        let missing: Vec<Key> = (wanted.into_iter())
            .filter(|key| !answers.contains_key(key))
            .collect();
        match answers_of(library, &missing) {
            Ok(found) => answers.extend(found),
            Err(error) => eprintln!("translation: {error}"),
        }
        queue.clear();
        let mut queued = HashSet::new();
        for line in lines {
            line.told = told.get(&line.place) == Some(&line.keys);
            for (source, key) in line.message.sources().zip(&line.keys) {
                if !answers.contains_key(key) && !busy.contains_key(key) && queued.insert(*key) {
                    queue.push_back(Job {
                        source: source.clone(),
                        key: *key,
                        on_screen: line.on_screen,
                        saves: line.saves,
                    });
                }
            }
        }
    }

    /// Sends the page what it does not have yet. Returns how many lines that were. Nothing is
    /// sent for lists that were replaced meanwhile, as the next plan covers what stayed.
    pub(super) fn tell(&self, plan: &mut Plan) -> u32 {
        let listener = {
            let desk = lock(&self.desk);
            if plan.made.is_none_or(|(version, _)| version != desk.version) {
                return 0;
            }
            desk.listener.clone()
        };
        let news = plan.news();
        let mut told = 0;
        for event in news.into_iter().flatten() {
            told += match &event {
                TranslationEvent::Captions { sentences, .. } => sentences.len(),
                TranslationEvent::Chat { messages, .. } => messages.len(),
                TranslationEvent::State { .. } => 0,
            } as u32;
            if let Some(listener) = &listener {
                let _ = listener.send(event);
            }
        }
        told
    }

    /// Whether anything waits for the model.
    pub(super) fn waits(&self) -> bool {
        let plan = lock(&self.plan);
        !plan.queue.is_empty() || plan.item.is_some_and(|item| self.searches(item))
    }

    /// The next request: up to `most` lines on the screen, else the host's name, else lines
    /// ahead.
    pub(super) fn take(&self, engine: &Engine, most: usize) -> Option<Work> {
        let mut plan = lock(&self.plan);
        let ahead = !plan.queue.front().is_some_and(|job| job.on_screen);
        if ahead && let Some(search) = plan.item.and_then(|item| self.search(item)) {
            return Some(Work::Name(search));
        }
        let jobs = plan.take(most);
        self.mark(&plan, engine);
        (!jobs.is_empty()).then_some(Work::Lines(jobs))
    }
}

/// The sentences on the screen or about to be, then those further ahead.
fn sentences_at(
    wanted: &WantedCaptions,
    track: &CaptionTrack,
    glossary: &Glossary,
    model: &Model,
) -> Wanted {
    let revision: Arc<str> = track.revision.as_str().into();
    let mut lines = Wanted::default();
    for (index, sentence) in track.sentences.iter().enumerate() {
        if sentence.end < wanted.at || sentence.start > wanted.at + CAPTIONS_AHEAD {
            continue;
        }
        let Some(message) = Message::talk(&sentence.text, glossary) else {
            continue;
        };
        let place = Place::Sentence {
            revision: revision.clone(),
            index: index as u32,
        };
        let later = sentence.start > wanted.at + SOON;
        lines[usize::from(later)].push(Line::new(place, message, model, !later));
    }
    lines
}

/// The messages that the page shows, newest first, then those that come next.
fn messages_at(
    library: &Library,
    wanted: &WantedChat,
    glossary: &Glossary,
    model: &Model,
) -> Wanted {
    let (index, saves, shown, ahead) = match wanted.lines {
        WantedLines::Saved {
            index,
            from,
            to,
            at,
        } => {
            let Some(kept) = crate::chat::known(library, wanted.item, index) else {
                return Wanted::default();
            };
            let (Some(next), Some(end)) = (
                kept.position(at),
                kept.position(at.saturating_add(CHAT_AHEAD)),
            ) else {
                return Wanted::default();
            };
            let next = next.max(to);
            (
                Some(index),
                kept.is_saved(),
                read(&kept, from.max(to.saturating_sub(MOST_LINES))..to),
                read(&kept, next..end.min(next.saturating_add(MOST_LINES))),
            )
        }
        WantedLines::Live { from, to, end } => {
            let read = |from, to| live::between(library, wanted.item, from, to);
            (None, true, read(from, to), read(to, end))
        }
    };
    let lines = |on_screen| {
        move |message: ChatMessage| {
            let korean = Message::chat(&message.runs, glossary)?;
            let place = Place::Message {
                index,
                line: message.line,
                id: message.id,
            };
            Some(Line {
                saves,
                ..Line::new(place, korean, model, on_screen)
            })
        }
    };
    let shown = (shown.into_iter()).rev().filter_map(lines(true));
    [
        shown.collect(),
        ahead.into_iter().filter_map(lines(false)).collect(),
    ]
}

/// A line that cannot be read stays as the page shows it.
fn read(chat: &Known, lines: std::ops::Range<u32>) -> Vec<ChatMessage> {
    chat.read(lines.start..lines.end.max(lines.start))
        .unwrap_or_default()
}

/// What the Workspace has of `keys`, or the page's online chat, which saves nothing.
fn answers_of(
    library: &Library,
    keys: &[Key],
) -> fermata_core::index::Result<HashMap<Key, Option<String>>> {
    let mut found = lock(&library.workspace).translations(keys)?;
    found.extend(library.online.korean(keys));
    Ok(found)
}

/// The Korean of `messages` that is known now.
pub(super) fn known<T>(
    library: &Library,
    model: &Model,
    messages: Vec<(T, Message)>,
) -> Result<Vec<(T, Vec<ChatRun>)>, String> {
    let keyed: Vec<_> = (messages.into_iter())
        .map(|(place, message)| {
            let keys: Vec<Key> = message.sources().map(|source| source.key(model)).collect();
            (place, message, keys)
        })
        .collect();
    let keys: Vec<Key> = keyed
        .iter()
        .flat_map(|(.., keys)| keys.iter().copied())
        .collect();
    let answers = answers_of(library, &keys).map_err(|e| e.to_string())?;
    Ok((keyed.into_iter())
        .filter_map(|(place, message, keys)| Some((place, korean(&message, &keys, &answers)?)))
        .collect())
}
