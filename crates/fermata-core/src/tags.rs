//! An item's tags: the built-in ones, which its title and YouTube category suggest until the
//! person decides, and the person's own. A broadcast and an upload have their own built-in tags,
//! and a Short has none.
//!
//! A built-in tag goes by its key, and shows by its name. `singing` is the setlist's: its record
//! holds the person's choice, and `user.json` holds the others'.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use serde::Deserialize;

use crate::archive::music::Setlist;
use crate::archive::{Archive, AttachmentKind, Item, ItemId, Tab, UserWork};
use crate::channels::Listed;
use crate::index::{self, Workspace};
use crate::library::fold;
use crate::youtube::setlists::suggests_singing;

pub const SINGING: &str = "singing";
const CHAT: &str = "chat";
const GAME: &str = "game";
const ASMR: &str = "asmr";
const MV: &str = "mv";
const COVER: &str = "cover";

/// Keys and names, in the order they show.
const BUILT_IN: [(&str, &str); 6] = [
    (SINGING, "노래방송"),
    (CHAT, "잡담"),
    (GAME, "게임"),
    (ASMR, "ASMR"),
    (MV, "MV"),
    (COVER, "커버"),
];

// Title words, folded.
const CHAT_WORDS: [&str; 6] = [
    "雑談",
    "ざつだん",
    "잡담",
    "freetalk",
    "free talk",
    "chatting",
];
const GAME_WORDS: [&str; 7] = [
    "げーむ",
    "게임",
    "겜방",
    "game",
    "まいくら",
    "minecraft",
    "마인크래프트",
];
const COVER_WORDS: [&str; 2] = ["歌ってみた", "커버"];
const MV_WORDS: [&str; 7] = [
    "original song",
    "おりじなる曲",
    "오리지널곡",
    "music video",
    "muisc video",
    "뮤직비디오",
    "みゅーじっくびでお",
];

/// The key of the built-in tag that `tag` names, ignoring case, width, and kana script. The name
/// of `singing` stays a tag of the person's own, which only the setlist could take over.
pub fn built_in(tag: &str) -> Option<&'static str> {
    let folded = fold(tag);
    (BUILT_IN.into_iter())
        .find(|(key, name)| *key == folded || (*key != SINGING && fold(name) == folded))
        .map(|(key, _)| key)
}

/// The words that search finds a tag by, folded: its key and name, or its text.
pub(crate) fn searched(tag: &str) -> Vec<String> {
    let name = BUILT_IN.into_iter().find(|(key, _)| *key == tag);
    std::iter::once(fold(tag))
        .chain(name.map(|(_, name)| fold(name)))
        .collect()
}

/// The built-in tags that an item of `kind` can have suggested.
pub fn offered(kind: Tab) -> &'static [&'static str] {
    match kind {
        Tab::Live => &[SINGING, CHAT, GAME, ASMR],
        Tab::Videos => &[MV, COVER],
        Tab::Shorts => &[],
    }
}

/// The built-in tag that cannot be on together with `tag`.
pub(crate) fn excluded(tag: &str) -> Option<&'static str> {
    match tag {
        MV => Some(COVER),
        COVER => Some(MV),
        _ => None,
    }
}

/// The built-in tags that the title and category suggest.
fn suggested(kind: Tab, title: &str, gaming: bool) -> Vec<&'static str> {
    let singing = suggests_singing(title);
    let title = fold(title);
    let has = |words: &[&str]| words.iter().any(|word| title.contains(word));
    match kind {
        Tab::Live => [
            (SINGING, singing),
            (CHAT, has(&CHAT_WORDS)),
            (GAME, gaming || has(&GAME_WORDS)),
            (ASMR, has(&[ASMR])),
        ]
        .into_iter()
        .filter_map(|(tag, on)| on.then_some(tag))
        .collect(),
        Tab::Videos => {
            // Whole words, so `discover` and `AMV` do not count.
            let word = |word| {
                title
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|part| part == word)
            };
            if word(COVER) || has(&COVER_WORDS) {
                vec![COVER]
            } else if word(MV) || has(&MV_WORDS) {
                vec![MV]
            } else {
                vec![]
            }
        }
        Tab::Shorts => vec![],
    }
}

/// Works out the tags of items from the person's choices and what suggests the rest.
pub struct Tags<'a> {
    work: &'a BTreeMap<ItemId, UserWork>,
    setlists: &'a BTreeMap<ItemId, Setlist>,
    gaming: HashSet<ItemId>,
}

impl<'a> Tags<'a> {
    pub fn new(
        work: &'a BTreeMap<ItemId, UserWork>,
        setlists: &'a BTreeMap<ItemId, Setlist>,
        workspace: &Workspace,
    ) -> index::Result<Self> {
        Ok(Self {
            work,
            setlists,
            gaming: workspace.gaming()?,
        })
    }

    pub fn of_archive(archive: &'a Archive, workspace: &Workspace) -> index::Result<Self> {
        let catalog = archive.catalog();
        Self::new(&catalog.user_work, &catalog.music.setlists, workspace)
    }

    /// The item's built-in tags in their order, then the person's own in theirs.
    pub fn of(&self, item: &Item, kind: Tab) -> Vec<String> {
        let id = item.id();
        let work = self.work.get(&id);
        let suggested = suggested(kind, &item.title, self.gaming.contains(&id));
        let on = |key: &str| {
            let choice = match key {
                SINGING => (self.setlists.get(&id)).and_then(|setlist| setlist.singing),
                _ => work.and_then(|work| work.choice(key)),
            };
            choice.unwrap_or_else(|| suggested.contains(&key))
        };
        (BUILT_IN.into_iter())
            .filter(|(key, _)| on(key))
            .map(|(key, _)| key.to_owned())
            .chain(
                (work.map_or(&[][..], UserWork::tags).iter())
                    .filter(|tag| built_in(tag).is_none())
                    .cloned(),
            )
            .collect()
    }
}

/// Reads whether YouTube files each broadcast under gaming from its newest `info.json`, once a
/// file, and keeps the answer in the Workspace. The category of an upload suggests nothing, so its
/// file, often several MB, is left alone. Holds neither lock while it reads a file. A file that
/// cannot be read now waits for the next call.
pub fn read_categories(
    archive: &Mutex<Archive>,
    workspace: &Mutex<Workspace>,
    stopping: impl Fn() -> bool,
) -> index::Result<()> {
    let unread: Vec<_> = {
        let archive = lock(archive);
        let read = lock(workspace).info_files()?;
        let catalog = archive.catalog();
        let listed: BTreeMap<_, _> = (catalog.channels.iter())
            .map(|(id, channel)| (id, Listed::index(&channel.record)))
            .collect();
        (catalog.items.iter())
            .filter_map(|(&id, entry)| {
                let info = (entry.record.attachments().iter().rev())
                    .find(|attachment| attachment.kind == AttachmentKind::Info)?;
                let broadcast = listed.get(&entry.owner)?.kind(&entry.record, None) == Tab::Live;
                (broadcast && read.get(&id) != Some(&info.file)).then(|| {
                    let path = archive.root().join(&entry.folder).join(&info.file);
                    (id, info.file.clone(), path)
                })
            })
            .collect()
    };
    for (id, file, path) in unread {
        if stopping() {
            break;
        }
        if let Ok(bytes) = std::fs::read(path) {
            let gaming = names_gaming(&bytes);
            lock(workspace).save_info(id, &file, gaming)?;
        }
    }
    Ok(())
}

/// Damaged JSON names no category.
fn names_gaming(info: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Info {
        categories: Option<Vec<String>>,
    }
    serde_json::from_slice::<Info>(info)
        .ok()
        .and_then(|info| info.categories)
        .is_some_and(|categories| categories.iter().any(|category| category == "Gaming"))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}
