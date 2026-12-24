//! Where a collection keeps what arrives: the item's realtime chat in the Archive.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use jiff::Timestamp;

use crate::archive::{
    self, Archive, Attachment, AttachmentKind, ChatMode, ChatSource, ChatView, Gap, ItemId, Pin,
};
use crate::import::sidecar::Names;
use crate::index::Workspace;
use crate::lock;

/// The Archive that a collection writes to, such as the app's open library.
pub trait Store: Send + Sync {
    fn archive(&self) -> &Mutex<Archive>;
    fn workspace(&self) -> &Mutex<Workspace>;
}

/// Why a collection could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Archive(#[from] archive::Error),
    #[error("the item's realtime chat is being collected or reduced")]
    Busy,
}

/// Items whose realtime chat a collection or a reduction is using.
static CLAIMED: Mutex<Vec<ItemId>> = Mutex::new(Vec::new());

/// The sole use of an item's realtime chat, until dropped.
pub(super) struct Claim(ItemId);

impl Claim {
    /// `None` while a collection or a reduction of `item` runs.
    pub(super) fn take(item: ItemId) -> Option<Self> {
        let mut claimed = lock(&CLAIMED);
        if claimed.contains(&item) {
            return None;
        }
        claimed.push(item);
        Some(Self(item))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        lock(&CLAIMED).retain(|item| *item != self.0);
    }
}

/// Where a collection keeps its lines and gaps.
pub(crate) trait Sink: Send {
    /// What earlier collections of the item wrote, and the gaps they saved.
    fn existing(&mut self) -> Result<(Vec<u8>, Vec<Gap>), String>;

    /// Appends complete lines durably, and lists the file with `gaps` when it is new.
    fn append(&mut self, lines: &[u8], gaps: &[Gap], at: Timestamp) -> Result<(), String>;

    /// Saves `gaps` once the file is listed.
    fn save(&mut self, gaps: &[Gap], at: Timestamp) -> Result<(), String>;
}

/// The item's realtime chat in the Archive. It is written in the item folder, since it cannot be
/// fetched again, and listed before its first line.
pub(super) struct ArchiveSink {
    store: Arc<dyn Store>,
    item: ItemId,
    file: String,
    path: PathBuf,
    listed: bool,
    /// What the first listing tried, so a retry lists the same.
    listing: Option<Attachment>,
    gaps: Vec<Gap>,
    _claim: Claim,
    /// Keeps `path` there while lines arrive.
    _pin: Pin,
}

impl ArchiveSink {
    const NAME: &str = "live_chat.realtime";

    pub(super) fn open(store: Arc<dyn Store>, item: ItemId) -> Result<Self, StartError> {
        let claim = Claim::take(item).ok_or(StartError::Busy)?;
        let (path, file, listed, gaps, pin) = {
            let archive = lock(store.archive());
            let (folder, pin) = archive.pin_folder(item)?;
            let record = &archive.catalog().items[&item].record;
            let listed = record.attachments().iter().find_map(|attachment| {
                let chat = attachment.chat.as_ref()?;
                (chat.mode == ChatMode::Realtime).then_some((attachment, chat))
            });
            let (file, listed, gaps) = match listed {
                Some((attachment, chat)) => (attachment.file.clone(), true, chat.gaps.clone()),
                None => {
                    let occupied = archive::folder_names(&folder)?;
                    let base = format!("{}.json", Self::NAME);
                    let unlisted = !(record.attachments().iter())
                        .any(|listed| listed.file.eq_ignore_ascii_case(&base));
                    // A crash can leave the first lines unlisted, which the next run takes up.
                    let file = if unlisted && occupied.contains(&base) {
                        base
                    } else {
                        let taken = (occupied.iter().map(String::as_str))
                            .chain(record.attachments().iter().map(|a| a.file.as_str()));
                        Names::taken(taken).next_named(Self::NAME, "json")
                    };
                    (file, false, Vec::new())
                }
            };
            (folder.join(&file), file, listed, gaps, pin)
        };
        Ok(Self {
            store,
            item,
            file,
            path,
            listed,
            listing: None,
            gaps,
            _claim: claim,
            _pin: pin,
        })
    }

    fn source(gaps: &[Gap], at: Timestamp) -> ChatSource {
        ChatSource {
            mode: ChatMode::Realtime,
            view: ChatView::Full,
            at,
            gaps: gaps.to_vec(),
        }
    }

    /// Lists the file, which exists by now, then saves `gaps` if a retry listed older ones.
    fn list(&mut self, gaps: &[Gap], at: Timestamp) -> Result<(), String> {
        let attachment = self
            .listing
            .get_or_insert_with(|| Attachment {
                file: self.file.clone(),
                kind: AttachmentKind::LiveChat,
                chat: Some(Self::source(gaps, at)),
            })
            .clone();
        let _: archive::Saved = lock(self.store.archive())
            .list_attachment(self.item, &attachment, &mut lock(self.store.workspace()))
            .map_err(|error| error.to_string())?;
        self.listed = true;
        self.gaps = attachment.chat.map(|chat| chat.gaps).unwrap_or_default();
        if self.gaps != gaps {
            self.save(gaps, at)?;
        }
        Ok(())
    }
}

impl Sink for ArchiveSink {
    fn existing(&mut self) -> Result<(Vec<u8>, Vec<Gap>), String> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok((bytes, self.gaps.clone())),
            Err(error) if error.kind() == io::ErrorKind::NotFound && !self.listed => {
                Ok((Vec::new(), Vec::new()))
            }
            Err(error) => Err(at_path(&self.path)(error)),
        }
    }

    fn append(&mut self, lines: &[u8], gaps: &[Gap], at: Timestamp) -> Result<(), String> {
        let mut file = File::options()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(at_path(&self.path))?;
        // Listed before its first line, so a failed listing writes nothing twice.
        if !self.listed {
            self.list(gaps, at)?;
        }
        write_synced(&mut file, lines).map_err(at_path(&self.path))
    }

    fn save(&mut self, gaps: &[Gap], at: Timestamp) -> Result<(), String> {
        if !self.listed {
            return Ok(());
        }
        let mut listed = false;
        let _: archive::Saved = lock(self.store.archive())
            .update_item(
                self.item,
                None,
                &[],
                &mut lock(self.store.workspace()),
                |item| listed = item.set_chat(&self.file, Self::source(gaps, at)),
            )
            .map_err(|error| error.to_string())?;
        if !listed {
            return Err(format!("the item no longer lists {}", self.file));
        }
        self.gaps = gaps.to_vec();
        Ok(())
    }
}

fn write_synced(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_data()
}

fn at_path(path: &Path) -> impl FnOnce(io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}
