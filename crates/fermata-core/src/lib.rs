#![forbid(unsafe_code)]

pub mod archive;
pub mod channels;
pub mod import;
pub mod index;
pub mod library;
pub mod youtube;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Video,
    Audio,
}

impl MediaKind {
    /// Archive file extension without a leading dot.
    ///
    /// ```
    /// use fermata_core::MediaKind;
    /// assert_eq!(MediaKind::Video.extension(), "mkv");
    /// ```
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Video => "mkv",
            Self::Audio => "mka",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MediaKind;

    #[test]
    fn audio_only_uses_matroska_audio() {
        assert_eq!(MediaKind::Audio.extension(), "mka");
    }
}
