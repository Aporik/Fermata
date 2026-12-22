//! Names of folders and media files for people browsing the Archive. Fermata picks a name once and
//! never reads anything back from it: records are found by the permanent IDs inside them.
//!
//! Windows counts UTF-16 units, and Linux file systems count UTF-8 bytes, so names fit both.

use std::path::Path;

use icu_normalizer::ComposingNormalizerBorrowed;
use jiff::tz::Offset;
use unicode_segmentation::UnicodeSegmentation;

use super::record::{Item, Origin, Published};

/// Holds items that never had media, each in a folder named by its ID.
pub const CATALOG: &str = "catalog";
/// Other programs open a path this long. Fermata itself opens longer ones.
const PATH: usize = 240;
/// The longest name in bytes that Linux file systems and most NAS keep.
const BYTES: usize = 255;
/// The longest that a media file's name usually gets past its folder's: a label and an extension.
const LABEL: usize = " (recording 99)".len() + ".mkv".len();
/// Room for the number that [`free_folder`] adds.
const NUMBER: usize = " (999)".len();
const CHANNEL: usize = 40;
const COMPONENT: usize = 200;

/// The folders of a channel that hold no items. Every other one does, so a person can rename one
/// or add their own.
pub const RESERVED: [&str; 3] = ["posts", "history", "chat-pictures"];

/// `YYYY-MM-DD` at UTC+09:00, so a name is the same on every PC, or `undated`.
fn date(item: &Item) -> String {
    let day = |at| Offset::constant(9).to_datetime(at).date().to_string();
    match (item.started(), &item.published) {
        (Some(started), _) => day(started),
        (None, Some(Published::Exact { at })) => day(*at),
        (None, Some(Published::Day { on })) => on.to_string(),
        _ => "undated".to_owned(),
    }
}

/// The YouTube video ID, else the start of the Fermata ID.
fn tag(item: &Item) -> String {
    match item.source() {
        Some(source) => clean(&source.id),
        None => item.id().to_string()[..8].to_owned(),
    }
}

/// The parts that are not empty, one space apart.
fn join<const N: usize>(parts: [&str; N]) -> String {
    let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(" ")
}

/// A saved item's folder, `<date> <title> [<tag>]`, with a title short enough that its media
/// opens in other programs from a folder below `shelf`, an absolute path.
pub fn item_folder(item: &Item, shelf: &Path) -> String {
    let above = units(&shelf.to_string_lossy());
    // The name repeats in the file name, after two separators.
    let room = (PATH.saturating_sub(above + 2 + LABEL) / 2).min(COMPONENT);
    let (head, tail) = (date(item), format!("[{}]", tag(item)));
    let room = room.saturating_sub(units(&head) + units(&tail) + 2);
    let bytes = BYTES.saturating_sub(head.len() + tail.len() + 2 + LABEL + NUMBER);
    join([&head, &cut(&clean(&item.title), room, bytes), &tail])
}

/// `name`, or `name (2)` and so on while it is taken.
pub fn free_folder(name: &str, taken: impl Fn(&str) -> bool) -> String {
    first_free(
        |n| match n {
            1 => name.to_owned(),
            _ => format!("{name} ({n})"),
        },
        taken,
    )
}

/// The first of the names for 1, 2, and so on that is not taken.
fn first_free(name: impl Fn(u32) -> String, taken: impl Fn(&str) -> bool) -> String {
    (1..)
        .map(name)
        .find(|name| !taken(name))
        .expect("numbers do not end")
}

/// A media file in `folder`, whose name it takes. What a live capture made says so before the ID,
/// so the name still ends in the ID, which an import reads.
pub fn media_file(
    item: &Item,
    folder: &str,
    origin: Origin,
    extension: &str,
    taken: impl Fn(&str) -> bool,
) -> String {
    let label = match origin {
        Origin::Recording => "recording",
        Origin::PostLive => "post-live",
        Origin::Excerpt => "excerpt",
        Origin::Vod | Origin::Download | Origin::Import => "",
    };
    let tag = format!("[{}]", tag(item));
    // A person can rename the folder.
    let (head, tag) = match folder.strip_suffix(&tag) {
        Some(head) => (head, tag.as_str()),
        None => (folder, ""),
    };
    let head = clean(head);
    let name = |n| {
        let label = match (label, n) {
            ("", 1) => String::new(),
            ("", n) => format!("({n})"),
            (label, 1) => format!("({label})"),
            (label, n) => format!("({label} {n})"),
        };
        let rest = join([&label, tag]);
        let bytes = BYTES.saturating_sub(rest.len() + extension.len() + 2);
        let head = cut(&head, COMPONENT, bytes);
        format!("{}.{extension}", join([&head, &rest]))
    };
    first_free(name, taken)
}

/// A channel or playlist folder: the name, with the start of the ID when another folder has it.
pub fn owner_folder(
    name: &str,
    id: impl std::fmt::Display,
    taken: impl Fn(&str) -> bool,
) -> String {
    let id = id.to_string();
    let name = device_safe(cut(&clean(name), CHANNEL, BYTES));
    let tagged = |id: &str| join([&name, &format!("[{id}]")]);
    [name.clone(), tagged(&id[..8])]
        .into_iter()
        .find(|name| !name.is_empty() && !taken(name))
        .unwrap_or_else(|| tagged(&id))
}

/// How two names compare on a file system that ignores case.
pub fn folded(name: &str) -> String {
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(name)
        .to_lowercase()
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Ported from OshiArchive's `path_policy.rs`.
fn clean(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .filter_map(|c| match c {
            '<' => Some('＜'),
            '>' => Some('＞'),
            ':' => Some('：'),
            '"' => Some('＂'),
            '/' => Some('／'),
            '\\' => Some('＼'),
            '|' => Some('｜'),
            '?' => Some('？'),
            '*' => Some('＊'),
            '\n' | '\r' | '\t' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                Some(' ')
            }
            c if c.is_control() || invisible(c) => None,
            c => Some(c),
        })
        .collect();
    let kept = ComposingNormalizerBorrowed::new_nfc().normalize(&kept);
    let words: Vec<&str> = kept.split(' ').filter(|word| !word.is_empty()).collect();
    trim(&words.join(" ")).to_owned()
}

/// Joiners stay, since scripts and emoji need them.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
        | '\u{FFF9}'..='\u{FFFB}' | '\u{FDD0}'..='\u{FDEF}')
        || (c as u32 & 0xFFFE) == 0xFFFE
}

fn trim(text: &str) -> &str {
    text.trim_start()
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
}

/// The start of `text` in at most `most` units and `bytes` bytes, never ending inside what a
/// person sees as one character, such as an emoji sequence.
fn cut(text: &str, most: usize, bytes: usize) -> String {
    let (mut used, mut end) = (0, 0);
    for (at, character) in text.grapheme_indices(true) {
        used += units(character);
        if used > most || at + character.len() > bytes {
            break;
        }
        end = at + character.len();
    }
    trim(&text[..end]).to_owned()
}

/// Windows keeps these names for devices, whatever follows a dot. An item's name starts with its
/// date, so only a channel or a playlist can have one.
fn device_safe(name: String) -> String {
    let base = name.split('.').next().unwrap_or_default().trim_end();
    let upper = base.to_ascii_uppercase();
    let numbered = (upper.strip_prefix("COM"))
        .or_else(|| upper.strip_prefix("LPT"))
        .is_some_and(|n| {
            n.chars().count() == 1 && n.contains(|c: char| "0123456789¹²³".contains(c))
        });
    if numbered || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&upper.as_str()) {
        format!("{base}_{}", &name[base.len()..])
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::SourceId;

    fn item(title: &str, video: Option<&str>, published: Option<Published>) -> Item {
        let mut item = Item::new(title, video.map(SourceId::youtube));
        item.published = published;
        item
    }
    fn exact(at: &str) -> Option<Published> {
        Some(Published::Exact {
            at: at.parse().unwrap(),
        })
    }

    #[test]
    fn a_saved_item_is_named_by_date_title_and_id() {
        let shelf = Path::new(r"D:\Archive\channels\Hoshi\videos");
        let late = item(
            "노래: 1/2?",
            Some("a1B2c3D4e5F"),
            exact("2026-03-14T16:00:00Z"),
        );
        let name = item_folder(&late, shelf);
        assert_eq!(name, "2026-03-15 노래： 1／2？ [a1B2c3D4e5F]");
        let none = |_: &str| false;
        assert_eq!(
            media_file(&late, &name, Origin::Vod, "mkv", none),
            format!("{name}.mkv")
        );
        let first = "2026-03-15 노래： 1／2？ (recording) [a1B2c3D4e5F].mkv";
        assert_eq!(
            media_file(&late, &name, Origin::Recording, "mkv", none),
            first
        );
        assert_eq!(
            media_file(&late, &name, Origin::Recording, "mkv", |n| n == first),
            "2026-03-15 노래： 1／2？ (recording 2) [a1B2c3D4e5F].mkv"
        );
        let local = item("...", None, None);
        let id = &local.id().to_string()[..8];
        assert_eq!(item_folder(&local, shelf), format!("undated [{id}]"));
        // A folder that a person renamed gives its name to later files.
        assert_eq!(
            media_file(&late, "Mine", Origin::Vod, "mka", none),
            "Mine.mka"
        );
    }

    /// Titles of characters that take several code points and up to 25 bytes.
    const LONG: [&str; 6] = [
        "가",
        "a. ",
        "👨\u{200D}👩\u{200D}👧\u{200D}👦",
        "🇯🇵",
        "👋🏽",
        "か\u{3099}゜ﾟ",
    ];

    #[test]
    fn long_titles_fit() {
        let deep = Path::new(r"E:\Some folder\Archive\channels")
            .join("채".repeat(40))
            .join("shorts");
        for (shelf, character) in [Path::new(r"D:\A\channels\H\videos"), &deep]
            .into_iter()
            .flat_map(|shelf| LONG.map(|character| (shelf, character)))
        {
            let item = item(
                &character.repeat(300),
                Some("-_abcdefghi"),
                exact("2026-03-14T01:00:00Z"),
            );
            let name = item_folder(&item, shelf);
            let file = media_file(&item, &name, Origin::Recording, "mkv", |n| {
                !n.contains("recording 99")
            });
            let path = shelf.join(&name).join(&file);
            let length = units(&path.to_string_lossy());
            assert!(length <= PATH && file.len() <= BYTES, "{length} {path:?}");
            assert!(length > PATH - 40 || file.len() > BYTES - 40, "{path:?}");
            let title = name.strip_prefix("2026-03-14 ").unwrap();
            let title = title.strip_suffix(" [-_abcdefghi]").unwrap();
            let whole = clean(&character.repeat(300));
            let ends: Vec<_> = whole.grapheme_indices(true).map(|(at, _)| at).collect();
            assert!(whole.starts_with(title));
            assert!(ends.contains(&title.len()) || character == "a. ", "{title}");
            assert_eq!(
                file,
                format!("2026-03-14 {title} (recording 99) [-_abcdefghi].mkv")
            );

            let numbered = free_folder(&name, |n| !n.ends_with(" (999)"));
            let file = media_file(&item, &numbered, Origin::Recording, "mkv", |n| {
                !n.contains("recording 99")
            });
            assert_eq!(file, format!("{numbered} (recording 99).mkv"));
            assert!(file.len() <= BYTES, "{file}");
        }
    }

    #[test]
    fn every_other_name_fits_too() {
        let id = "3b1f0c22-0000-4000-8000-000000000000";
        for character in LONG {
            let long = character.repeat(300);
            let taken = |name: &str| !name.contains(id);
            assert!(owner_folder(&long, id, taken).len() <= BYTES);
            // A folder that a person gave a long name on another file system.
            let file = media_file(
                &item("", Some("-_abcdefghi"), None),
                &format!("{long} [-_abcdefghi]"),
                Origin::PostLive,
                "mka",
                |n| !n.contains("123456"),
            );
            assert!(file.len() <= BYTES, "{file}");
            assert!(
                file.ends_with(" (post-live 123456) [-_abcdefghi].mka"),
                "{file}"
            );
        }
    }

    #[test]
    fn owners_get_an_id_only_when_their_name_is_taken() {
        let id = "3b1f0c22-0000-4000-8000-000000000000";
        assert_eq!(owner_folder("Hoshi Ch.", id, |_| false), "Hoshi Ch");
        assert_eq!(
            owner_folder("Hoshi", id, |n| n == "Hoshi"),
            "Hoshi [3b1f0c22]"
        );
        assert_eq!(owner_folder("...", id, |_| false), "[3b1f0c22]");
        assert_eq!(owner_folder("con", id, |_| false), "con_");
        assert_eq!(owner_folder("aux.live", id, |_| false), "aux_.live");
        assert_eq!(folded("CAFE\u{301}"), folded("café"));
    }
}
