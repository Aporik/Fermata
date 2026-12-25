//! Sums up what a search found into a few claims that cite it, where the summary model is good and
//! fast enough for it. Only a question that the person asks to have answered does this.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fermata_core::archive::{Archive, ChannelId, ItemId};
use fermata_core::channels::kind_of;
use fermata_core::diagnostics::{Event, LanguageApi, RuntimeOutcome};
use fermata_core::import::Cancel;
use fermata_core::index::Workspace;
use fermata_core::language::{Error, Gemma, Model};
use fermata_core::memory::rag::{
    self, MAX_PASSAGES, NO_EVIDENCE_NOTE, RagAnswer, RagBullet, RagPassage,
};
use fermata_core::memory::{SearchFilter, Today};
use fermata_core::tags::Tags;
use serde::Serialize;
use specta::Type;

use super::songs;
use super::view::{self, MemoryHit, MemoryItemInfo};
use crate::language::choice::{Engine, ModelChoice, RAG_LOCAL_MODEL, RagTier};
use crate::language::embedder::Embedder;
use crate::media::{Library, error, lock};

/// Seconds of talk on each side of a hit that its passage holds.
const WINDOW: f64 = 25.0;
/// Hits of one broadcast this many seconds apart or less share most of their talk.
const SAME_TALK: f64 = 30.0;
const UNAVAILABLE: &str = "answer summary is unavailable";
const CANCELLED: &str = "answer summary was cancelled";

/// What answers questions about a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MemoryRagTier {
    Api,
    Local12b,
}

impl From<&RagTier> for MemoryRagTier {
    fn from(tier: &RagTier) -> Self {
        match tier {
            RagTier::Api { .. } => Self::Api,
            RagTier::Local12b { .. } => Self::Local12b,
        }
    }
}

/// Where one passage comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRagCitation {
    /// What [`RagBullet::cites`] calls it.
    pub n: u8,
    pub item: ItemId,
    #[serde(flatten)]
    pub info: MemoryItemInfo,
    /// The line that the search found, on the item's clock.
    pub start_s: f64,
    pub end_s: f64,
    pub quote: String,
    pub quote_ko: Option<String>,
    /// The song that the line follows, else the one it leads to.
    pub song_title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRagAnswer {
    pub has_evidence: bool,
    /// Empty without evidence.
    pub bullets: Vec<RagBullet>,
    pub note: String,
    /// Every passage found, in the order of `n`, cited or not.
    pub citations: Vec<MemoryRagCitation>,
    /// The model on this PC wrote it, which errs more than a service.
    pub estimated: bool,
}

/// The run of each channel. A new one ends the one before.
#[derive(Default)]
pub(crate) struct RagRuns(Mutex<HashMap<ChannelId, Cancel>>);

impl RagRuns {
    pub(super) fn start(&self, channel: ChannelId) -> Cancel {
        let cancel = Cancel::default();
        if let Some(earlier) = lock(&self.0).insert(channel, cancel.clone()) {
            earlier.cancel();
        }
        cancel
    }

    pub(super) fn cancel(&self, channel: ChannelId) {
        if let Some(running) = lock(&self.0).remove(&channel) {
            running.cancel();
        }
    }

    #[cfg_attr(test, expect(dead_code, reason = "only the app calls it"))]
    pub(crate) fn stop(&self) {
        for (_, running) in lock(&self.0).drain() {
            running.cancel();
        }
    }
}

/// What a run does with the loaded model.
pub(super) type Job<'a> = dyn FnMut(&mut dyn Model) -> Result<RagAnswer, Error> + 'a;

pub(super) trait RagEngine: Send + Sync {
    /// What would answer now, or `None` where nothing suits.
    fn tier(&self) -> Option<RagTier>;
    /// Loads the model of `tier` for `job`.
    fn run(&self, tier: &RagTier, cancel: &Cancel, job: &mut Job<'_>) -> Result<RagAnswer, String>;
}

pub(super) struct SummaryRagEngine {
    pub summary: Arc<ModelChoice>,
}

impl RagEngine for SummaryRagEngine {
    fn tier(&self) -> Option<RagTier> {
        self.summary.rag()
    }

    fn run(&self, tier: &RagTier, cancel: &Cancel, job: &mut Job<'_>) -> Result<RagAnswer, String> {
        let engine = match self.summary.open(cancel) {
            Ok(engine) => engine,
            Err(_) if cancel.is_cancelled() => return Err(CANCELLED.into()),
            Err(stopped) => return Err(format!("the summary model failed: {stopped:?}")),
        };
        let result = match (engine, tier) {
            (Engine::Local { opened, runtime }, RagTier::Local12b { memory })
                if opened.id == RAG_LOCAL_MODEL =>
            {
                (runtime.on_gpu(*memory))
                    .run(&opened.gguf, rag::CONTEXT_TOKENS, cancel, |session, _| {
                        job(&mut Gemma(session))
                    })
                    .map(|done| done.value)
            }
            (Engine::Api(mut session), RagTier::Api { .. }) => {
                let start = Instant::now();
                let result = job(&mut session);
                crate::diagnostics::emit(Event::LanguageApi(LanguageApi {
                    check: false,
                    requests: session.requests(),
                    duration_ms: start.elapsed().as_millis() as u64,
                    outcome: RuntimeOutcome::of(&result),
                }));
                result
            }
            // The person chose another model meanwhile.
            _ => return Err(UNAVAILABLE.into()),
        };
        result.map_err(failure)
    }
}

/// What the person is told of a run that failed.
pub(super) fn failure(error: Error) -> String {
    match error {
        Error::Unavailable => "the summary model needs more free video memory".into(),
        Error::Cancelled => CANCELLED.into(),
        other => format!("the summary model failed: {other:?}"),
    }
}

/// What the page asks: a search of a channel, whose query is the question.
pub(super) struct Question<'a> {
    pub channel: ChannelId,
    pub query: &'a str,
    pub filter: &'a SearchFilter,
    pub today: Today,
}

/// Answers from the best hits of the same search that the page shows.
pub(super) fn summarize(
    library: &Library,
    embedder: &Embedder,
    engine: &dyn RagEngine,
    runs: &RagRuns,
    question: &Question<'_>,
) -> Result<MemoryRagAnswer, String> {
    let Some(tier) = engine.tier() else {
        return Err(UNAVAILABLE.into());
    };
    let &Question {
        channel,
        query,
        filter,
        today,
    } = question;
    let cancel = runs.start(channel);
    let found = view::search(library, embedder, channel, query, filter, today)?;
    let (passages, citations) = passages(library, found.hits)?;
    if cancel.is_cancelled() {
        return Err(CANCELLED.into());
    }
    let answer = if passages.is_empty() {
        RagAnswer {
            has_evidence: false,
            bullets: Vec::new(),
            note: NO_EVIDENCE_NOTE.to_owned(),
        }
    } else {
        let answer = engine.run(&tier, &cancel, &mut |model| {
            rag::answer(model, query, &passages)
        });
        if cancel.is_cancelled() {
            return Err(CANCELLED.into());
        }
        answer?
    };
    Ok(MemoryRagAnswer {
        has_evidence: answer.has_evidence,
        bullets: answer.bullets,
        note: answer.note,
        citations,
        estimated: matches!(tier, RagTier::Local12b { .. }),
    })
}

/// The talk around the best of `hits`, numbered from 1, each with what the page shows of it.
fn passages(
    library: &Library,
    hits: Vec<MemoryHit>,
) -> Result<(Vec<RagPassage>, Vec<MemoryRagCitation>), String> {
    let archive = lock(&library.archive);
    let workspace = lock(&library.workspace);
    let mut passages = Vec::new();
    let mut citations: Vec<MemoryRagCitation> = Vec::new();
    for MemoryHit {
        hit,
        info,
        song_title,
    } in hits
    {
        if passages.len() == MAX_PASSAGES {
            break;
        }
        let (item, line) = (hit.item, hit.line);
        let told = (citations.iter())
            .any(|one| one.item == item && (one.start_s - line.start_s).abs() <= SAME_TALK);
        if told {
            continue;
        }
        let lines = (workspace.item_memory_context(item, line.start_s, WINDOW)).map_err(error)?;
        let read_aloud = (workspace.item_memory_context_read_aloud(item, line.start_s, WINDOW))
            .map_err(error)?;
        let clean_text = rag::format_clean_passage(&lines, &read_aloud);
        if clean_text.is_empty() {
            continue;
        }
        // `song_title` can also be of the song that the line leads to.
        let after_song = match &line.after_song {
            Some(key) => (songs::of(&workspace, item)?.into_iter())
                .find(|song| song.key == *key)
                .map(|song| song.title),
            None => None,
        };
        let n = passages.len() as u8 + 1;
        passages.push(RagPassage {
            n,
            date: info.date.clone(),
            kind_label: kind_label(&archive, &workspace, item)?.to_owned(),
            after_song,
            clean_text,
        });
        citations.push(MemoryRagCitation {
            n,
            item,
            info,
            start_s: line.start_s,
            end_s: line.end_s,
            quote: line.text,
            quote_ko: line.text_ko,
            song_title,
        });
    }
    Ok((passages, citations))
}

/// The kind of broadcast that says most about whose words its talk holds.
fn kind_label(
    archive: &Archive,
    workspace: &Workspace,
    item: ItemId,
) -> Result<&'static str, String> {
    let Some(entry) = archive.catalog().items.get(&item) else {
        return Ok("방송");
    };
    let kind = kind_of(archive, workspace, entry).map_err(error)?;
    let tags = Tags::of_items(archive, workspace, &[item]).map_err(error)?;
    let tags = tags.of(&entry.record, kind);
    let tagged = |tag: &str| tags.iter().any(|one| one == tag);
    let marks = workspace.item_facts_of(&[item]).map_err(error)?.marks(item);
    Ok(if tagged("singing") {
        "노래방"
    } else if tagged("game") {
        "게임"
    } else if marks.collaboration {
        "콜라보"
    } else if tagged("chat") {
        "잡담"
    } else {
        "방송"
    })
}
