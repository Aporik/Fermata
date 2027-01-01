//! Caption files and their rows. Times place as setlist rows do.

pub mod file;
pub mod original;
#[cfg(test)]
pub(crate) mod tests;

use serde::{Deserialize, Serialize};

use crate::archive::music::{SetlistTime, Timebase};
use crate::archive::{Attachment, AttachmentKind, Item};
use crate::music::remote_version;
use file::Cue;

/// A caption file of an item, as the Workspace caches it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionFile {
    pub name: String,
    /// On the file's own seconds. Empty for a file that holds no captions.
    pub cues: Vec<Cue>,
}

/// One caption row.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub start: SetlistTime,
    pub end: SetlistTime,
    pub text: String,
}

/// The item's first caption file that `has_rows` holds for, publisher captions before automatic
/// ones.
pub fn preferred(item: &Item, has_rows: impl Fn(&str) -> bool) -> Option<&Attachment> {
    let first = |automatic: bool| {
        caption_files(item)
            .filter(|a| matches!(a.kind, AttachmentKind::AutomaticCaptions(_)) == automatic)
            .find(|a| has_rows(&a.file))
    };
    first(false).or_else(|| first(true))
}

/// The item's caption attachments in a format Fermata reads, in the item's order.
pub fn caption_files(item: &Item) -> impl Iterator<Item = &Attachment> {
    (item.attachments().iter()).filter(|attachment| {
        matches!(
            attachment.kind,
            AttachmentKind::Subtitles(_) | AttachmentKind::AutomaticCaptions(_)
        ) && file::Format::of(&attachment.file).is_some()
    })
}

/// The clock caption times count on. An item without saved media has no clock but the online
/// video's own seconds.
pub fn caption_clock(item: &Item) -> Timebase {
    let saved = !item.versions().is_empty() || !item.trash().is_empty();
    if saved && item.downloads().is_empty() && remote_version(item).is_none() {
        Timebase::Item
    } else {
        Timebase::RemoteVod
    }
}
