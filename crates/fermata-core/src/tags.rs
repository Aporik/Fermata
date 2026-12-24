//! An item's tags: the built-in ones, which its title and YouTube category suggest until the
//! person decides, and the person's own. A broadcast and an upload have their own built-in tags,
//! and a Short has none.
//!
//! A built-in tag goes by its key, and shows by its name. `singing` is the setlist's: its record
//! holds the person's choice, and `user.json` holds the others'.

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use crate::archive::music::Setlist;
use crate::archive::{Archive, Item, ItemId, Tab, UserWork};
use crate::index::{self, Workspace};
use crate::library::{fold, hiragana, lower};
use crate::youtube::setlists::lower_suggests_singing;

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

/// [`BUILT_IN`] with the names folded.
static FOLDED: LazyLock<[(&str, String); 6]> =
    LazyLock::new(|| BUILT_IN.map(|(key, name)| (key, fold(name))));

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
    (FOLDED.iter())
        .find(|(key, name)| *key == folded || (*key != SINGING && *name == folded))
        .map(|(key, _)| *key)
}

/// What search finds a tag by, folded: the key and name of a built-in one, or the text.
pub(crate) fn searched(tag: &str) -> Vec<Cow<'static, str>> {
    match FOLDED.iter().find(|(key, _)| *key == tag) {
        Some((key, name)) => vec![(*key).into(), name.as_str().into()],
        None => vec![fold(tag).into()],
    }
}

/// The folded `words` that [`searched`] can find in any tag, built-in or in `work`.
pub(crate) fn searchable<'a>(
    words: &[&'a str],
    work: &BTreeMap<ItemId, UserWork>,
) -> HashSet<&'a str> {
    let own: HashSet<&String> = work.values().flat_map(UserWork::tags).collect();
    let own: Vec<String> = own.into_iter().map(|tag| fold(tag)).collect();
    (words.iter().copied())
        .filter(|word| {
            (FOLDED.iter()).any(|(key, name)| key.contains(word) || name.contains(word))
                || own.iter().any(|tag| tag.contains(word))
        })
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

/// The built-in tags that the category and the title, as [`lower`] gives it, suggest.
fn suggested(kind: Tab, title: &str, gaming: bool) -> Vec<&'static str> {
    if kind == Tab::Shorts {
        return vec![];
    }
    let singing = kind == Tab::Live && lower_suggests_singing(title);
    let title = hiragana(title);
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

    /// As [`Self::of_archive`], for `items` alone.
    pub fn of_items(
        archive: &'a Archive,
        workspace: &Workspace,
        items: &[ItemId],
    ) -> index::Result<Self> {
        let catalog = archive.catalog();
        Ok(Self {
            work: &catalog.user_work,
            setlists: &catalog.music.setlists,
            gaming: workspace.gaming_of(items)?,
        })
    }

    /// The item's built-in tags in their order, then the person's own in theirs.
    pub fn of(&self, item: &Item, kind: Tab) -> Vec<String> {
        self.of_lower(item, kind, &lower(&item.title))
    }

    /// As [`Self::of`], given the item's title as [`lower`] gives it.
    pub(crate) fn of_lower(&self, item: &Item, kind: Tab, title: &str) -> Vec<String> {
        let id = item.id();
        let work = self.work.get(&id);
        let suggested = suggested(kind, title, self.gaming.contains(&id));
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
