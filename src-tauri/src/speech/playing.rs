//! What an item plays, as recognition reads it.

use std::path::{Path, PathBuf};

use fermata_core::archive::{Attachment, Item, ItemId, VersionId};
use fermata_core::captions::original::{Track, published};
use fermata_core::captions::recognized::{self, Lengths};
use fermata_core::music::On;
use fermata_core::music::tracks::Bar;
use fermata_core::speech::is_length;

use crate::media::Library;
use crate::media::captions::{place, recognized_track};
use crate::music::setlists::played;

pub(super) struct Playing {
    record: Item,
    /// Holds the item's files.
    folder: PathBuf,
    /// The publisher or automatic track that shows.
    pub published: Option<Track>,
    pub bar: Bar,
    pub lengths: Lengths,
}

impl Playing {
    /// The parameters are as `original_captions` takes them.
    pub fn read(
        library: &Library,
        item: ItemId,
        on: On,
        length: Option<f64>,
        alone: Option<VersionId>,
    ) -> Result<Self, String> {
        let played = played(library, item, on, length)?;
        let (bar, folder) = place(library, &played, alone)?;
        let read = |attachment: &Attachment| attached(&folder, attachment);
        let mut playing = Self {
            published: published(&played.record, &bar, alone, read),
            record: played.record,
            folder,
            bar,
            lengths: Lengths::new(),
        };
        playing.lengths = (playing.bar.versions().into_iter())
            .filter_map(|version| {
                let facts = library.facts(version, &playing.file(version)?)?;
                let length = facts
                    .length
                    .filter(|&length| facts.sound && is_length(length))?;
                Some((version, length))
            })
            .collect();
        Ok(playing)
    }

    pub fn file(&self, version: VersionId) -> Option<PathBuf> {
        let version = (self.record.versions().iter()).find(|known| known.id == version)?;
        Some(self.folder.join(version.file_name()))
    }

    pub fn recognizable(&self, recording: bool) -> bool {
        let Self { record, folder, .. } = self;
        let published = self.published.as_ref();
        let read = |attachment: &Attachment| attached(folder, attachment);
        recognized::recognizable(record, recording, &self.bar, &self.lengths, published, read)
    }

    /// Whether captions show that this PC made.
    pub fn recognized(&self, library: &Library) -> Result<bool, String> {
        Ok(self.published.is_none() && !recognized_track(library, &self.bar)?.cues.is_empty())
    }
}

fn attached(folder: &Path, attachment: &Attachment) -> Option<Vec<u8>> {
    std::fs::read(folder.join(&attachment.file)).ok()
}
