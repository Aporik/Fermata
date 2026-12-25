//! Sums up what a search found into a few claims that cite it, where the summary model is good and
//! fast enough for it. Only a question that the person asks to have answered does this.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use fermata_core::archive::{Archive, ChannelId, ItemId};
use fermata_core::channels::kind_of;
use fermata_core::import::Cancel;
use fermata_core::index::Workspace;
use fermata_core::language::{Error, Model};
use fermata_core::memory::rag::{self, MAX_PASSAGES, RagBullet, RagPassage};
use fermata_core::memory::{SearchFilter, Today};
use fermata_core::tags::Tags;
use serde::Serialize;
use specta::Type;

use super::songs;
use super::view::{self, MemoryHit, MemoryItemInfo};
use crate::language::api::ApiProblem;
use crate::language::choice::{Halt, ModelChoice, SummaryTier};
use crate::language::embedder::Embedder;
use crate::media::{Library, error, lock};

/// Seconds of talk on each side of a hit that its passage holds.
const WINDOW: f64 = 25.0;
/// Hits of one broadcast this many seconds apart or less share most of their talk.
const SAME_TALK: f64 = 30.0;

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
    pub quote: String,
    pub quote_ko: Option<String>,
}

/// How a summary ended.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum MemoryRagOutcome {
    Done {
        /// Empty when nothing found answers the question.
        bullets: Vec<RagBullet>,
        /// Every passage found, in the order of `n`, cited or not.
        citations: Vec<MemoryRagCitation>,
        /// The model on this PC wrote it, which errs more than a service.
        estimated: bool,
    },
    Cancelled,
    /// No model suits, or the person chose another meanwhile.
    Unavailable,
    LowVram,
    ApiError {
        problem: ApiProblem,
    },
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
pub(super) type Job<'a> = dyn FnMut(&mut dyn Model) -> Result<Vec<RagBullet>, Error> + 'a;

pub(super) trait RagEngine: Send + Sync {
    /// What would answer now, or `None` where nothing suits.
    fn tier(&self) -> Option<SummaryTier>;
    /// Loads the model of `tier` for `job`.
    fn run(
        &self,
        tier: &SummaryTier,
        cancel: &Cancel,
        job: &mut Job<'_>,
    ) -> Result<Vec<RagBullet>, Halt>;
}

pub(super) struct SummaryRagEngine {
    pub summary: Arc<ModelChoice>,
}

impl RagEngine for SummaryRagEngine {
    fn tier(&self) -> Option<SummaryTier> {
        self.summary.rag()
    }

    fn run(
        &self,
        tier: &SummaryTier,
        cancel: &Cancel,
        job: &mut Job<'_>,
    ) -> Result<Vec<RagBullet>, Halt> {
        (self.summary).run(tier, rag::CONTEXT_TOKENS, cancel, |model, _| job(model))
    }
}

/// What the page asks: a search of a channel, whose query is the question.
pub(super) struct Question<'a> {
    pub channel: ChannelId,
    pub query: &'a str,
    pub filter: &'a SearchFilter,
    pub today: Today,
}

/// Answers from the best hits of the same search that the page shows. `cancel` is from
/// [`RagRuns::start`].
pub(super) fn summarize(
    library: &Library,
    embedder: &Embedder,
    engine: &dyn RagEngine,
    cancel: &Cancel,
    question: &Question<'_>,
) -> Result<MemoryRagOutcome, String> {
    let Some(tier) = engine.tier() else {
        return Ok(MemoryRagOutcome::Unavailable);
    };
    let &Question {
        channel,
        query,
        filter,
        today,
    } = question;
    let found = view::search(library, embedder, channel, query, filter, today, cancel)?;
    let (passages, citations) = passages(library, found.hits)?;
    if cancel.is_cancelled() {
        return Ok(MemoryRagOutcome::Cancelled);
    }
    let answer = if passages.is_empty() {
        Ok(Vec::new())
    } else {
        engine.run(&tier, cancel, &mut |model| {
            rag::answer(model, query, &passages)
        })
    };
    Ok(match answer {
        _ if cancel.is_cancelled() => MemoryRagOutcome::Cancelled,
        Ok(bullets) => MemoryRagOutcome::Done {
            bullets,
            citations,
            estimated: matches!(tier, SummaryTier::Local { .. }),
        },
        Err(Halt::Cancelled) => MemoryRagOutcome::Cancelled,
        Err(Halt::Switched) => MemoryRagOutcome::Unavailable,
        Err(Halt::LowVram) => MemoryRagOutcome::LowVram,
        Err(Halt::Api(problem)) => MemoryRagOutcome::ApiError { problem },
        Err(Halt::Failed(failure)) => return Err(failure),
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
    for MemoryHit { hit, info, .. } in hits {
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
        // The `song_title` of a hit can also be of the song that the line leads to.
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
            quote: line.text,
            quote_ko: line.text_ko,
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
