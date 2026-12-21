//! What one item adds to its lines: the host's names, whose readings the model finds once, and
//! the titles of the shown setlist.

use std::time::Instant;

use fermata_core::archive::ItemId;
use fermata_core::music::On;
use fermata_core::translation::host::{Host, Name};
use fermata_core::translation::{Glossary, Key, Model, Writer};

use super::plan::{CaptionTrack, FRESH};
use super::{Engine, Translator};
use crate::language::Result;
use crate::media::{Library, lock};
use crate::music::setlists;
use crate::speech::transcript::caption_track;

pub(super) struct Lexicon {
    item: ItemId,
    model: Model,
    read: Instant,
    titles: Vec<String>,
    names: Vec<Name>,
    glossary: Glossary,
    /// Names the search for the host's names.
    pub(super) key: Key,
    /// A search that has not ended and is not in a request.
    host: Option<Host>,
}

/// A search for the host's name that a request holds.
pub(super) struct Search {
    host: Host,
    key: Key,
}

impl Lexicon {
    fn is_of(&self, item: ItemId, model: &Model) -> bool {
        self.item == item && self.model == *model
    }

    fn name(&mut self, names: Vec<Name>) {
        self.names = names;
        self.glossary = Glossary::new(self.names.clone(), self.titles.iter().map(String::as_str));
    }

    /// `None` while the Archive cannot be read.
    fn read(
        library: &Library,
        item: ItemId,
        model: &Model,
        shown: Option<&CaptionTrack>,
        earlier: Option<&Self>,
    ) -> Option<Self> {
        let titles = setlists::titles(library, item).ok()?;
        let (_, channel) = crate::language::jobs::names(&lock(&library.archive), item)?;
        let host = match shown.filter(|shown| shown.item == item) {
            Some(shown) => Host::new(&channel, &shown.track.cues),
            None => {
                let track = caption_track(library, item, On::Item, None, None);
                Host::new(&channel, &track.unwrap_or_default().cues)
            }
        };
        let key = host.key(model);
        let (names, host) = match earlier.filter(|earlier| earlier.key == key) {
            Some(earlier) => (earlier.names.clone(), earlier.host.clone()),
            None => match lock(&library.workspace).host_names(key).ok().flatten() {
                Some(names) => (names, None),
                None => (host.names().to_vec(), Some(host).filter(Host::pending)),
            },
        };
        Some(Self {
            item,
            model: model.clone(),
            read: Instant::now(),
            glossary: Glossary::new(names.clone(), titles.iter().map(String::as_str)),
            titles,
            names,
            key,
            host,
        })
    }
}

impl Translator {
    /// `shown` are the captions on the page, which spare a read when they are the item's.
    pub(super) fn glossary(
        &self,
        library: &Library,
        engine: &Engine,
        item: ItemId,
        shown: Option<&CaptionTrack>,
    ) -> Glossary {
        let mut kept = lock(&self.lexicon);
        if kept
            .as_ref()
            .is_some_and(|kept| !kept.is_of(item, &engine.model))
        {
            *kept = None;
        }
        if kept
            .as_ref()
            .is_none_or(|kept| kept.read.elapsed() >= FRESH)
        {
            match Lexicon::read(library, item, &engine.model, shown, kept.as_ref()) {
                Some(fresh) => *kept = Some(fresh),
                // Without the Archive, lines keep what their saved answers were made with.
                None => {
                    if let Some(kept) = &mut *kept {
                        kept.read = Instant::now();
                    }
                }
            }
        }
        kept.as_ref()
            .map(|kept| kept.glossary.clone())
            .unwrap_or_default()
    }

    /// Whether the host's name in `item` is still to be asked for.
    pub(super) fn searches(&self, item: ItemId) -> bool {
        let kept = lock(&self.lexicon);
        (kept.as_ref()).is_some_and(|kept| kept.item == item && kept.host.is_some())
    }

    pub(super) fn search(&self, item: ItemId) -> Option<Search> {
        let mut kept = lock(&self.lexicon);
        let kept = kept.as_mut().filter(|kept| kept.item == item)?;
        let host = kept.host.take()?;
        Some(Search {
            host,
            key: kept.key,
        })
    }

    /// Sends one request of a search. The names count once it ends, and lines that hold one are
    /// then translated again.
    pub(super) fn read_name(
        &self,
        library: &Library,
        engine: &Engine,
        writer: &mut impl Writer,
        mut search: Search,
    ) -> Result<()> {
        let result = search.host.read(writer, engine.translator);
        let ended = !search.host.pending();
        if ended {
            let names = search.host.names();
            if let Err(error) = lock(&library.workspace).save_host_names(search.key, names) {
                eprintln!("translation: {error}");
            }
        }
        {
            let mut kept = lock(&self.lexicon);
            if let Some(kept) = kept.as_mut().filter(|kept| kept.key == search.key) {
                if ended {
                    kept.name(search.host.names().to_vec());
                } else {
                    kept.host = Some(search.host);
                }
            }
        }
        if ended {
            lock(&self.plan).again();
        }
        result
    }
}
