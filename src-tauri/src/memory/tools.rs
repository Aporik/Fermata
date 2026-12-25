//! What indexing and fetching work with.

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use super::fetcher::{Remotes, SPACING, YtDlpFetcher};
use super::rag::{RagEngine, SummaryRagEngine};
use super::song_talk::{SummaryTalker, Talker};
use super::sync::ReadKorean;
use crate::account::Account;
use crate::background::Background;
use crate::language::choice::ModelChoice;
use crate::language::embedder::Embedder;
use crate::language::translator::Translator;
use crate::media::Library;
use crate::youtube::download::Downloads;

#[derive(Clone)]
pub(super) struct Tools {
    pub library: Arc<Library>,
    pub embedder: Arc<Embedder>,
    pub korean: Arc<ReadKorean<'static>>,
    pub talker: Arc<dyn Talker>,
    pub rag: Arc<dyn RagEngine>,
    pub remotes: Arc<Remotes>,
}

impl Tools {
    pub fn new(app: &AppHandle, library: &Arc<Library>) -> Self {
        fn of<T: Send + Sync + 'static>(app: &AppHandle) -> Arc<T> {
            app.state::<Arc<T>>().inner().clone()
        }
        let (reader, translator) = (library.clone(), of::<Translator>(app));
        let downloads = of::<Downloads>(app);
        let account = of::<Account>(app);
        let (pacer, backoff) = of::<Background>(app).innertube();
        let fetcher = YtDlpFetcher {
            yt_dlp: of(app),
            account: account.clone(),
            signed_in: of(app),
            pacer,
            backoff,
        };
        let summary = of::<ModelChoice>(app);
        let talker = SummaryTalker {
            summary: summary.clone(),
            downloads: downloads.clone(),
            translator: translator.clone(),
        };
        Self {
            library: library.clone(),
            embedder: of(app),
            korean: Arc::new(move |item, on| translator.saved_captions(&reader, item, on)),
            talker: Arc::new(talker),
            rag: Arc::new(SummaryRagEngine { summary }),
            remotes: Arc::new(Remotes {
                fetcher: Box::new(fetcher),
                writing: Box::new(move || downloads.writing()),
                signed_in: Box::new(move || account.owner.signed_in()),
                spacing: SPACING,
            }),
        }
    }
}
