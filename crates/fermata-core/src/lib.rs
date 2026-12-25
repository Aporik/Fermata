#![deny(unsafe_code)]

pub mod archive;
pub mod channels;
pub mod clips;
pub mod deletion;
pub mod diagnostics;
pub mod discovery;
pub mod files;
pub mod import;
pub mod index;
mod introductions;
pub mod language;
pub mod library;
pub mod live;
pub mod loudness;
pub mod memory;
pub mod monitor;
pub mod music;
mod pcm;
pub mod process;
pub mod promotion;
pub mod queue;
pub mod rules;
pub mod speech;
pub mod summaries;
pub mod tags;
#[cfg(test)]
mod test_media;
pub mod timestamps;
pub mod transcripts;
pub mod translation;
pub mod youtube;

use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

#[track_caller]
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("mutex poisoned")
}

/// The bundled programs that `mise run setup` fetched. `tools/dev/run.mjs` names the folder.
#[cfg(test)]
pub(crate) fn test_tools() -> std::path::PathBuf {
    std::env::var_os("FERMATA_TOOLS")
        .expect("run tests through mise, which sets FERMATA_TOOLS")
        .into()
}

/// FNV-1a, which spreads polls and retries the same way on every run.
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Video,
    Audio,
}

impl MediaKind {
    /// Archive file extension without a leading dot.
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
    fn media_uses_matroska_extensions() {
        assert_eq!(MediaKind::Video.extension(), "mkv");
        assert_eq!(MediaKind::Audio.extension(), "mka");
    }
}

#[test]
fn planted() {
    panic!("planted");
}
