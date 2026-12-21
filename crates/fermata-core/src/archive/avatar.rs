//! A channel's profile image, `avatar.<ext>` beside `channel.json`. Replaced images stay in
//! `history/avatar/`.

use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use super::post::image_extension;
use super::{Archive, At as _, ChannelId, Error, Result, Step, ensure_dir, publish, write_synced};

/// Image formats by extension. A folder that somehow holds several shows the first.
const EXTENSIONS: [&str; 3] = ["jpg", "png", "webp"];

/// The image that a channel folder holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Avatar {
    pub file: String,
    /// Differs once another image takes its place.
    pub stamp: String,
}

/// The avatar in the channel folder `dir`.
pub(super) fn find(dir: &Path) -> Option<Avatar> {
    EXTENSIONS.iter().find_map(|extension| {
        let file = format!("avatar.{extension}");
        let found = fs::metadata(dir.join(&file)).ok()?;
        let modified = found.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let stamp = format!("{:x}-{:x}", modified.as_millis(), found.len());
        Some(Avatar { file, stamp })
    })
}

impl Archive {
    /// Saves `bytes` as the avatar of the channel `id`, unless it already is, and says whether it
    /// did. A replaced image moves to `history/avatar/` first, so after an interruption there the
    /// channel has none until the next call. Bytes of another format are not saved.
    pub fn save_avatar(&mut self, id: ChannelId, bytes: &[u8]) -> Result<bool> {
        let extension = image_extension(bytes);
        if !EXTENSIONS.contains(&extension) {
            return Ok(false);
        }
        let entry = self
            .catalog
            .channels
            .get(&id)
            .ok_or(Error::UnknownChannel(id))?;
        self.verify_root()?;
        let dir = self.root.join(&entry.folder);
        if let Some(current) = find(&dir)
            && fs::read(dir.join(&current.file)).at(&dir)? == bytes
        {
            return Ok(false);
        }
        let temporary = dir.join("avatar.tmp");
        write_synced(&temporary, bytes)?;
        self.reached(Step::RecordWritten)?;
        for replaced in EXTENSIONS {
            let path = dir.join(format!("avatar.{replaced}"));
            if !path.try_exists().at(&path)? {
                continue;
            }
            let mut history = dir.clone();
            for part in ["history", "avatar"] {
                history.push(part);
                ensure_dir(&history)?;
            }
            let revision = format!(
                "{:06}.{replaced}",
                last_revision(&history, &EXTENSIONS)? + 1
            );
            publish(&path, &history.join(revision))?;
            self.reached(Step::RevisionPublished)?;
        }
        publish(&temporary, &dir.join(format!("avatar.{extension}")))?;
        if let Some(entry) = self.catalog.channels.get_mut(&id) {
            entry.avatar = find(&dir);
        }
        self.reached(Step::RecordPublished)?;
        Ok(true)
    }
}

/// The highest number that names a file with one of `extensions` in `history`, or 0.
pub(super) fn last_revision(history: &Path, extensions: &[&str]) -> Result<u32> {
    let mut last = 0;
    for entry in fs::read_dir(history).at(history)? {
        let path = entry.at(history)?.path();
        let number = path.file_stem().and_then(|stem| stem.to_str());
        if path
            .extension()
            .is_some_and(|extension| extensions.iter().any(|kept| extension == *kept))
            && let Some(number) = number.and_then(|number| number.parse().ok())
        {
            last = last.max(number);
        }
    }
    Ok(last)
}
