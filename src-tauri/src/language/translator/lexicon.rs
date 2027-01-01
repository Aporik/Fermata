//! What one item adds to its lines: the host's names, whose readings the model finds once, and
//! the titles of the shown setlist.

use std::cell::Cell;
use std::collections::HashSet;
use std::io::ErrorKind;
use std::time::{Instant, SystemTime};

use fermata_core::archive::{AttachmentKind, ItemId};
use fermata_core::captions::caption_files;
use fermata_core::captions::original::{CaptionCue, Track};
use fermata_core::music::On;
use fermata_core::translation::host::{Host, Name};
use fermata_core::translation::{Glossary, Key, Model, Writer};

use super::plan::{CaptionTrack, FRESH};
use super::{Engine, Translator};
use crate::language::Result;
use crate::media::captions::track_of;
use crate::media::{Library, lock};
use crate::music::setlists::{self, Played};

/// Lexicons kept for the items asked for last. The chats of a multiview take turns, and none
/// reads its captions again for that.
pub(super) const KEPT: usize = 8;

pub(super) struct Lexicon {
    pub(super) item: ItemId,
    model: Model,
    pub(super) read: Instant,
    origin: Origin,
    /// Every file that `origin` names could be read. Otherwise the next reading tries again.
    whole: bool,
    titles: Vec<String>,
    names: Vec<Name>,
    glossary: Glossary,
    /// Names the search for the host's names.
    pub(super) key: Key,
    /// A search that has not ended and is not in a request.
    host: Option<Host>,
}

/// All that [`Host::new`] is made of. An equal one gives the same names and the same search.
#[derive(PartialEq)]
struct Origin {
    channel: String,
    /// The revision of the captions on the page.
    shown: Option<String>,
    /// What the cues were read from in place of those.
    files: Option<Files>,
}

/// All that [`track_of`] reads.
#[derive(PartialEq)]
struct Files {
    played: Played,
    /// The size and modification time on disk of the caption files and of the `info.json` that
    /// tells the spoken language. `None` for a file that is not there.
    stamps: Vec<Option<(u64, Option<SystemTime>)>>,
    /// How many chunks this PC recognized of the versions that play.
    recognized: usize,
}

impl Files {
    /// Taken before the cues are read, so what changes meanwhile counts as changed.
    fn of(library: &Library, played: Played) -> Self {
        let record = &played.record;
        let folder = lock(&library.archive).item_folder(record.id());
        let info = (record.attachments().iter().rev())
            .find(|attachment| attachment.kind == AttachmentKind::Info);
        let stamps = (caption_files(record).chain(info))
            .map(|attachment| {
                let file = folder.as_ref().ok()?.join(&attachment.file);
                let found = std::fs::metadata(file).ok()?;
                Some((found.len(), found.modified().ok()))
            })
            .collect();
        let chunks = lock(&library.workspace).recognized_chunks(&played.placing().versions());
        let recognized = (chunks.iter().flat_map(|chunks| chunks.values()))
            .map(HashSet::len)
            .sum();
        Self {
            played,
            stamps,
            recognized,
        }
    }

    /// The captions, and whether every file that is there could be read.
    fn track(&self, library: &Library) -> (Track, bool) {
        let whole = Cell::new(true);
        let track = track_of(library, &self.played, None, |file| {
            let bytes = std::fs::read(file);
            if (bytes.as_ref()).is_err_and(|error| error.kind() != ErrorKind::NotFound) {
                whole.set(false);
            }
            bytes.ok()
        });
        match track {
            Ok(track) => (track, whole.get()),
            Err(_) => (Track::default(), false),
        }
    }
}

impl Origin {
    /// `shown` are the cues of [`Self::shown`]. Also returns whether every file could be read.
    fn host(&self, library: &Library, shown: &[CaptionCue]) -> (Host, bool) {
        let Some(files) = &self.files else {
            return (Host::new(&self.channel, shown), true);
        };
        let (track, whole) = files.track(library);
        (Host::new(&self.channel, &track.cues), whole)
    }
}

/// A search for the host's name that a request holds.
pub(super) struct Search {
    host: Host,
    key: Key,
}

impl Lexicon {
    /// The search ended with `names`.
    fn name(&mut self, names: Vec<Name>) {
        self.host = None;
        self.names = names;
        self.glossary = Glossary::new(self.names.clone(), self.titles.iter().map(String::as_str));
    }

    /// Reads the titles, and the cues unless `earlier` was made of the same ones. `None` while the
    /// Archive cannot be read.
    fn read(
        library: &Library,
        item: ItemId,
        model: &Model,
        shown: Option<&CaptionTrack>,
        earlier: Option<&Self>,
    ) -> Option<Self> {
        let played = setlists::played(library, item, On::Item, None).ok()?;
        let titles = setlists::titles(library, &played).ok()?;
        let channel = {
            let archive = lock(&library.archive);
            let catalog = archive.catalog();
            let owner = catalog.channels.get(&catalog.items.get(&item)?.owner);
            owner.map_or_else(String::new, |channel| channel.record.name.clone())
        };
        let shown = shown.filter(|shown| shown.item == item);
        let origin = Origin {
            channel,
            shown: shown.map(|shown| shown.revision.clone()),
            files: shown.is_none().then(|| Files::of(library, played)),
        };
        let same = earlier.filter(|earlier| earlier.whole && earlier.origin == origin);
        let (key, whole, names, host) = match same {
            Some(earlier) => {
                let (names, host) = (earlier.names.clone(), earlier.host.clone());
                (earlier.key, true, names, host)
            }
            None => {
                let cues = shown.map_or(&[][..], |shown| &shown.track.cues);
                let (host, whole) = origin.host(library, cues);
                let key = host.key(model);
                let (names, host) = match earlier.filter(|earlier| earlier.key == key) {
                    Some(earlier) => (earlier.names.clone(), earlier.host.clone()),
                    None => match lock(&library.workspace).host_names(key).ok().flatten() {
                        Some(names) => (names, None),
                        None => (host.names().to_vec(), Some(host).filter(Host::pending)),
                    },
                };
                (key, whole, names, host)
            }
        };
        Some(Self {
            item,
            model: model.clone(),
            read: Instant::now(),
            origin,
            whole,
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
        let mut kept = lock(&self.lexicons);
        kept.retain(|kept| kept.model == engine.model);
        let earlier = (kept.iter().position(|kept| kept.item == item)).map(|at| kept.remove(at));
        let lexicon = match earlier {
            Some(kept) if kept.read.elapsed() < FRESH => Some(kept),
            earlier => Lexicon::read(library, item, &engine.model, shown, earlier.as_ref())
                // Without the Archive, lines keep what their saved answers were made with.
                .or_else(|| {
                    earlier.map(|earlier| Lexicon {
                        read: Instant::now(),
                        ..earlier
                    })
                }),
        };
        let Some(lexicon) = lexicon else {
            return Glossary::default();
        };
        let glossary = lexicon.glossary.clone();
        kept.insert(0, lexicon);
        kept.truncate(KEPT);
        glossary
    }

    /// [`Self::glossary`] for work behind the page. It leaves the kept lexicons as they are.
    pub(super) fn glossary_aside(
        &self,
        library: &Library,
        engine: &Engine,
        item: ItemId,
        shown: &CaptionTrack,
    ) -> Glossary {
        let kept = (lock(&self.lexicons).iter())
            .find(|kept| kept.item == item && kept.model == engine.model)
            .map(|kept| (kept.read.elapsed() < FRESH, kept.glossary.clone()));
        match kept {
            Some((true, glossary)) => glossary,
            stale => Lexicon::read(library, item, &engine.model, Some(shown), None)
                .map(|lexicon| lexicon.glossary)
                .or(stale.map(|(_, glossary)| glossary))
                .unwrap_or_default(),
        }
    }

    /// Whether the host's name in `item` is still to be asked for.
    pub(super) fn searches(&self, item: ItemId) -> bool {
        let kept = lock(&self.lexicons);
        (kept.iter()).any(|kept| kept.item == item && kept.host.is_some())
    }

    pub(super) fn search(&self, item: ItemId) -> Option<Search> {
        let mut kept = lock(&self.lexicons);
        let kept = kept.iter_mut().find(|kept| kept.item == item)?;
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
        // Items of one channel can share a search, and the page can be at another item by now.
        for kept in (lock(&self.lexicons).iter_mut()).filter(|kept| kept.key == search.key) {
            if ended {
                kept.name(search.host.names().to_vec());
            } else {
                kept.host = Some(search.host.clone());
            }
        }
        if ended {
            lock(&self.plan).again();
        }
        result
    }
}
