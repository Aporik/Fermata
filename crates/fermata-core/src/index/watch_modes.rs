//! In which language Watch shows captions and chat, for every video.
use serde::{Deserialize, Serialize};

use super::{Result, Workspace};

const CAPTIONS: &str = "caption_mode";
const CHAT: &str = "chat_mode";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum CaptionMode {
    #[default]
    Off,
    Original,
    Korean,
    /// The original above the Korean.
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ChatMode {
    #[default]
    Original,
    Korean,
    /// The original above the Korean.
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct WatchModes {
    pub captions: CaptionMode,
    pub chat: ChatMode,
}

impl Workspace {
    pub fn watch_modes(&self) -> Result<WatchModes> {
        let (captions, chat) = (self.setting(CAPTIONS)?, self.setting(CHAT)?);
        Ok(WatchModes {
            captions: captions.and_then(read).unwrap_or_default(),
            chat: chat.and_then(read).unwrap_or_default(),
        })
    }

    pub fn set_caption_mode(&mut self, mode: CaptionMode) -> Result<()> {
        self.set_setting(CAPTIONS, &written(mode))
    }

    pub fn set_chat_mode(&mut self, mode: ChatMode) -> Result<()> {
        self.set_setting(CHAT, &written(mode))
    }
}

/// `None` for a mode that only another version of the app knows.
fn read<T: for<'a> Deserialize<'a>>(saved: String) -> Option<T> {
    serde_json::from_value(saved.into()).ok()
}

fn written(mode: impl Serialize) -> String {
    let value = serde_json::to_value(mode).expect("a mode serializes");
    value.as_str().expect("as its name").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_modes_last_and_an_unknown_one_reads_as_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.sqlite");
        let mut w = Workspace::open(&path).unwrap();
        assert_eq!(w.watch_modes().unwrap(), WatchModes::default());
        w.set_caption_mode(CaptionMode::Both).unwrap();
        w.set_chat_mode(ChatMode::Korean).unwrap();
        drop(w);
        let mut w = Workspace::open(&path).unwrap();
        let saved = WatchModes {
            captions: CaptionMode::Both,
            chat: ChatMode::Korean,
        };
        assert_eq!(w.watch_modes().unwrap(), saved);
        w.set_setting(CAPTIONS, "sideways").unwrap();
        let modes = w.watch_modes().unwrap();
        assert_eq!(modes.captions, CaptionMode::Off);
        assert_eq!(modes.chat, ChatMode::Korean);
    }
}
