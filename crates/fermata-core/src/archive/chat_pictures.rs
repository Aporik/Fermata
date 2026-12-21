//! The pictures that a channel's chat shows, in `chat-pictures/` beside `channel.json`: its own
//! emoji, its membership badges, and paid stickers. Each file is kept once, named by its content,
//! and `index.json` tells which file shows each picture. Nothing here deletes or replaces a
//! picture that YouTube no longer serves.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::post::{image_extension, image_name, is_valid_image_name};
use super::record::{FolderRecord, Format, Record, RecordError};
use super::{
    Archive, At as _, ChannelId, Error, Result, Step, ensure_dir, folder_names, publish,
    read_record, serialize, write_synced,
};

/// The folder's name in a channel folder.
pub(super) const FOLDER: &str = "chat-pictures";

/// What the app's own page can show.
const EXTENSIONS: [&str; 3] = ["jpg", "png", "webp"];

/// Contents of `chat-pictures/index.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Index {
    format: Format,
    id: ChannelId,
    /// The file that shows each picture, by the part of its address that names it on YouTube.
    pictures: BTreeMap<String, String>,
}

impl FolderRecord for Index {
    const FILE: &str = "index.json";
}

impl Record for Index {
    type Id = ChannelId;

    fn id(&self) -> ChannelId {
        self.id
    }

    fn validate(&self) -> std::result::Result<(), RecordError> {
        let valid = (self.pictures.iter())
            .all(|(picture, file)| !picture.is_empty() && is_valid_image_name(file));
        if valid {
            Ok(())
        } else {
            Err(RecordError::ChatPictures)
        }
    }
}

impl Archive {
    /// The file that shows each picture of the channel's chat, by the picture's name on YouTube.
    /// A picture whose file is gone is left out.
    pub fn chat_pictures(&self, id: ChannelId) -> Result<BTreeMap<String, String>> {
        let folder = self.chat_picture_folder(id)?;
        self.verify_root()?;
        let Some((_, index)) = read_record::<Index>(&folder, id)? else {
            return Ok(BTreeMap::new());
        };
        let files = folder_names(&folder)?;
        let mut pictures = index.pictures;
        pictures.retain(|_, file| files.contains(file));
        Ok(pictures)
    }

    /// Where the picture `file` of the channel's chat lies, if `file` can name one.
    pub fn chat_picture_file(&self, id: ChannelId, file: &str) -> Option<PathBuf> {
        is_valid_image_name(file).then_some(())?;
        Some(self.chat_picture_folder(id).ok()?.join(file))
    }

    /// Keeps `bytes` as what shows `picture` in the channel's chat, and returns the file's name.
    /// Bytes of a format that the page cannot show are not kept.
    pub fn save_chat_picture(
        &mut self,
        id: ChannelId,
        picture: &str,
        bytes: &[u8],
    ) -> Result<Option<String>> {
        if picture.is_empty() || !EXTENSIONS.contains(&image_extension(bytes)) {
            return Ok(None);
        }
        let folder = self.chat_picture_folder(id)?;
        self.verify_root()?;
        ensure_dir(&folder)?;
        self.reached(Step::Folder)?;
        // An index that cannot be read stays as it is, and so does everything beside it.
        let mut index = match read_record::<Index>(&folder, id)? {
            Some((_, index)) => index,
            None => Index {
                format: Format,
                id,
                pictures: BTreeMap::new(),
            },
        };
        let file = image_name(bytes);
        let path = folder.join(&file);
        if !path.try_exists().at(&path)? {
            let temporary = folder.join("picture.tmp");
            write_synced(&temporary, bytes)?;
            publish(&temporary, &path)?;
        }
        self.reached(Step::Image(0))?;
        let shown = index.pictures.insert(picture.to_owned(), file.clone());
        if shown.as_ref() != Some(&file) {
            self.replace_record(&folder, Index::FILE, &serialize(&index))?;
        }
        Ok(Some(file))
    }

    fn chat_picture_folder(&self, id: ChannelId) -> Result<PathBuf> {
        let entry = (self.catalog.channels.get(&id)).ok_or(Error::UnknownChannel(id))?;
        Ok(self.root.join(&entry.folder).join(FOLDER))
    }
}
