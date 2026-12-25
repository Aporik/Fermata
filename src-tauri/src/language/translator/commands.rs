//! What the captions and the chat of the watch page call.
//!
//! The page subscribes once, reads captions with [`translated_captions`] and chat with
//! [`translated_chat`] or [`translated_live_chat`], and says what it shows with [`want_captions`] and [`want_chat`] whenever
//! that changes. Korean that was not saved yet arrives as [`TranslationEvent`]s. A read and an
//! event can cross, so the page keeps both in one map by the place they name.

use std::sync::Arc;

use fermata_core::archive::{ItemId, VersionId};
use fermata_core::index::{CaptionMode, ChatMode, WatchModes};
use fermata_core::music::On;
use fermata_core::transcripts::original::CaptionCue;
use fermata_core::translation::{Glossary, Message};
use fermata_core::youtube::chat::playback::{ChatMessage, ChatRun};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel;

use super::plan::{CaptionTrack, known, text};
use super::{TRACKS, TranslationState, Translator};
use crate::chat::MOST_LINES;
use crate::chat::live::{self, ChatPlace};
use crate::media::{Library, Opened, blocking, lock, run_blocking};
use crate::speech::transcript::caption_track;

#[derive(Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TranslationEvent {
    /// Sent on subscribing and on every change.
    State { state: TranslationState },
    /// Korean for the captions of that revision. Another revision's no longer applies.
    Captions {
        revision: String,
        sentences: Vec<KoreanSentence>,
    },
    /// Korean for the chat lines of that index, or of the chat that is still recorded when null.
    Chat {
        index: Option<u32>,
        messages: Vec<KoreanMessage>,
    },
}

#[derive(Clone, Serialize, Type)]
pub struct KoreanSentence {
    /// Among [`TranslatedCaptions::sentences`].
    pub index: u32,
    pub text: String,
}

/// What replaces the runs of the message `id` on chat line `line`.
#[derive(Clone, Serialize, Type)]
pub struct KoreanMessage {
    pub line: u32,
    pub id: String,
    pub runs: Vec<ChatRun>,
}

/// The original captions, and the sentences that Korean is shown by.
#[derive(Serialize, Type)]
pub struct TranslatedCaptions {
    /// Names this list in [`want_captions`] and in events.
    revision: String,
    /// As `original_captions` gives them.
    cues: Vec<CaptionCue>,
    /// Cues that stay as they are belong to none.
    sentences: Vec<CaptionSentence>,
}

#[derive(Serialize, Type)]
pub struct CaptionSentence {
    /// The cues `from` up to but not including `to`.
    from: u32,
    to: u32,
    start: f64,
    end: f64,
    /// Null until it is translated, or when the original stays.
    korean: Option<String>,
}

/// The captions on the screen and those that come next.
#[derive(Clone, Deserialize, Type)]
pub struct WantedCaptions {
    pub(super) revision: String,
    /// Seconds of the clock that the captions were read for.
    pub(super) at: f64,
}

/// The chat on the screen and what comes next.
#[derive(Clone, Deserialize, Type)]
pub struct WantedChat {
    pub(super) item: ItemId,
    pub(super) lines: WantedLines,
}

/// The lines on the screen are `from` up to but not including `to`.
#[derive(Clone, Copy, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WantedLines {
    /// Of a saved chat, or one read online.
    Saved {
        /// The index that the lines were read from, as `item_chat_lines` names it.
        index: u32,
        from: u32,
        to: u32,
        /// Milliseconds on the broadcast clock, after which more shows.
        at: i32,
    },
    /// Of a broadcast that is still recorded, as `live_chat_after` places them.
    Live {
        from: ChatPlace,
        to: ChatPlace,
        /// Where the chat that arrived and shows next ends.
        end: ChatPlace,
    },
}

impl Translator {
    pub(super) fn captions(
        &self,
        library: &Library,
        item: ItemId,
        on: On,
        length: Option<f64>,
        alone: Option<VersionId>,
    ) -> Result<TranslatedCaptions, String> {
        let track = caption_track(library, item, on, length, alone)?;
        let track = Arc::new(CaptionTrack::new(item, track));
        {
            let tracks = &mut lock(&self.desk).tracks;
            tracks.retain(|kept| kept.revision != track.revision);
            tracks.push_front(track.clone());
            tracks.truncate(TRACKS);
        }
        let mut korean = vec![None; track.sentences.len()];
        if let Some(engine) = self.engine() {
            let glossary = self.glossary(library, &engine, item, Some(&track));
            let messages = (track.sentences.iter().enumerate())
                .filter_map(|(at, sentence)| Some((at, Message::talk(&sentence.text, &glossary)?)))
                .collect();
            for (at, runs) in known(library, &engine.model, messages)? {
                korean[at] = Some(text(runs));
            }
        }
        Ok(TranslatedCaptions {
            revision: track.revision.clone(),
            cues: track.track.cues.clone(),
            sentences: (track.sentences.iter().zip(korean))
                .map(|(sentence, korean)| CaptionSentence {
                    from: sentence.cues.start as u32,
                    to: sentence.cues.end as u32,
                    start: sentence.start,
                    end: sentence.end,
                    korean,
                })
                .collect(),
        })
    }

    /// The item's saved Korean sentences, each with its start and end on the item's clock, or on
    /// the online video's when nothing is saved of it. `None` without a model that tells which
    /// answers count. Asks for no translation.
    pub(crate) fn saved_captions(
        &self,
        library: &Library,
        item: ItemId,
        on: On,
    ) -> Option<Vec<(f64, f64, String)>> {
        let engine = self.engine()?;
        let track = CaptionTrack::new(item, caption_track(library, item, on, None, None).ok()?);
        let glossary = self.glossary(library, &engine, item, Some(&track));
        let messages = (track.sentences.iter())
            .filter_map(|sentence| {
                let place = (sentence.start, sentence.end);
                Some((place, Message::talk(&sentence.text, &glossary)?))
            })
            .collect();
        let known = known(library, &engine.model, messages).ok()?;
        Some(
            (known.into_iter())
                .map(|((start, end), runs)| (start, end, text(runs)))
                .collect(),
        )
    }

    pub(super) fn chat(
        &self,
        library: &Library,
        item: ItemId,
        index: u32,
        from: u32,
        to: u32,
    ) -> Result<Vec<KoreanMessage>, String> {
        let Some(kept) = crate::chat::known(library, item, index) else {
            return Ok(Vec::new());
        };
        let to = to.clamp(from, from.saturating_add(MOST_LINES));
        let messages = (kept.read(from..to)).map_err(|e| e.to_string())?;
        self.saved(library, item, messages)
    }

    /// The Korean already saved for `messages` of the item's chat.
    pub(super) fn saved(
        &self,
        library: &Library,
        item: ItemId,
        messages: Vec<ChatMessage>,
    ) -> Result<Vec<KoreanMessage>, String> {
        let Some(engine) = self.engine() else {
            return Ok(Vec::new());
        };
        let track = (lock(&self.desk).tracks.iter())
            .find(|track| track.item == item)
            .cloned();
        let glossary: Glossary = self.glossary(library, &engine, item, track.as_deref());
        let messages = (messages.into_iter())
            .filter_map(|message| {
                let korean = Message::chat(&message.runs, &glossary)?;
                Some(((message.line, message.id), korean))
            })
            .collect();
        let known = known(library, &engine.model, messages)?;
        Ok((known.into_iter())
            .map(|((line, id), runs)| KoreanMessage { line, id, runs })
            .collect())
    }
}

/// Reports to the latest subscriber alone, beginning with the state.
#[tauri::command]
#[specta::specta]
pub fn subscribe_translation(
    listener: Channel<TranslationEvent>,
    translator: State<'_, Arc<Translator>>,
) {
    translator.listen(listener);
}

/// `original_captions` with the Korean that is already saved.
#[tauri::command]
#[specta::specta]
pub async fn translated_captions(
    item: ItemId,
    on: On,
    length: Option<f64>,
    alone: Option<VersionId>,
    opened: State<'_, Opened>,
    translator: State<'_, Arc<Translator>>,
) -> Result<TranslatedCaptions, String> {
    let translator = translator.inner().clone();
    blocking(opened, move |library| {
        translator.captions(&library, item, on, length, alone)
    })
    .await
}

/// The Korean already saved for the chat lines `from` up to but not including `to` of an index.
/// Lines without it are left out. Empty once the index is another.
#[tauri::command]
#[specta::specta]
pub async fn translated_chat(
    item: ItemId,
    index: u32,
    from: u32,
    to: u32,
    opened: State<'_, Opened>,
    translator: State<'_, Arc<Translator>>,
) -> Result<Vec<KoreanMessage>, String> {
    let translator = translator.inner().clone();
    blocking(opened, move |library| {
        translator.chat(&library, item, index, from, to)
    })
    .await
}

/// The same for the chat of a broadcast that is still recorded, from byte `from` up to `to`.
#[tauri::command]
#[specta::specta]
pub async fn translated_live_chat(
    item: ItemId,
    from: ChatPlace,
    to: ChatPlace,
    opened: State<'_, Opened>,
    translator: State<'_, Arc<Translator>>,
) -> Result<Vec<KoreanMessage>, String> {
    let translator = translator.inner().clone();
    blocking(opened, move |library| {
        let messages = live::between(&library, item, from, to);
        translator.saved(&library, item, messages)
    })
    .await
}

/// Replaces the captions to translate. Null when no Korean captions show. Downloads the chosen
/// model if it is missing.
// Not async, so calls keep their order.
#[tauri::command]
#[specta::specta]
pub fn want_captions(wanted: Option<WantedCaptions>, translator: State<'_, Arc<Translator>>) {
    translator.want_captions(wanted);
}

/// Replaces the chat to translate. Null when no Korean chat shows. Downloads the chosen model if
/// it is missing.
#[tauri::command]
#[specta::specta]
pub fn want_chat(wanted: Option<WantedChat>, translator: State<'_, Arc<Translator>>) {
    translator.want_chat(wanted);
}

/// Downloads the chosen model if it is missing, for a Korean mode that is on at launch or that the
/// person just chose. Returns whether there is one to translate with now.
#[tauri::command]
#[specta::specta]
pub fn prepare_translation(translator: State<'_, Arc<Translator>>) -> bool {
    translator.prepare()
}

/// In which language captions and chat show, for every video of this Archive.
#[tauri::command]
#[specta::specta]
pub async fn watch_modes(opened: State<'_, Opened>) -> Result<WatchModes, String> {
    blocking(opened, |library| {
        let modes = lock(&library.workspace).watch_modes();
        modes.map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_caption_mode(mode: CaptionMode, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        let saved = lock(&library.workspace).set_caption_mode(mode);
        saved.map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_chat_mode(mode: ChatMode, opened: State<'_, Opened>) -> Result<(), String> {
    blocking(opened, move |library| {
        let saved = lock(&library.workspace).set_chat_mode(mode);
        saved.map_err(|error| error.to_string())
    })
    .await
}

/// Tries again now after a stop.
#[tauri::command]
#[specta::specta]
pub async fn retry_translation(translator: State<'_, Arc<Translator>>) -> Result<(), String> {
    let translator = translator.inner().clone();
    // Can touch the disk.
    run_blocking(move || translator.retry())
        .await?
        .map_err(|error| error.to_string())
}
