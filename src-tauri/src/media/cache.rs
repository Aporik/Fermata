//! Files that the Workspace's cache keeps, each of which can be made again.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};

use fermata_core::channels::detect_image_mime;
use fermata_core::import::MediaTool;

use super::{Library, lock};

const IMAGES: &str = "thumbnails";

/// Where the cache keeps the image under `key`.
pub(crate) fn image_file(library: &Library, key: &str) -> PathBuf {
    library.cache_dir.join(IMAGES).join(key)
}

pub(crate) fn read_image(path: &Path) -> Option<(Vec<u8>, &'static str)> {
    let bytes = fs::read(path).ok()?;
    let mime = detect_image_mime(&bytes)?;
    Some((bytes, mime))
}

/// The image under `key`, or as `make` makes it, which the cache keeps.
pub(crate) fn made(
    library: &Library,
    key: &str,
    make: impl FnOnce(&MediaTool) -> Option<Vec<u8>>,
) -> Option<(Vec<u8>, &'static str)> {
    let file = image_file(library, key);
    if let Some(image) = read_image(&file) {
        return Some(image);
    }
    let tool = library.importer.as_ref().ok()?.tool();
    let image = {
        let _turn = Turn::wait();
        make(tool)?
    };
    let mime = detect_image_mime(&image)?;
    let _ = write(&file, &image);
    Some((image, mime))
}

/// Deletes the images whose key is one that `drops`.
pub(crate) fn forget(library: &Library, drops: impl Fn(&str) -> bool) {
    let images = fs::read_dir(library.cache_dir.join(IMAGES));
    for entry in images.into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(&drops) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// ffmpeg runs of [`made`] at a time. A screen asks for dozens at once.
const AT_ONCE: usize = 4;
static RUNNING: Mutex<usize> = Mutex::new(0);
static ENDED: Condvar = Condvar::new();

/// One of the [`AT_ONCE`] runs, given back when dropped.
struct Turn;

impl Turn {
    fn wait() -> Self {
        let mut running = ENDED
            .wait_while(lock(&RUNNING), |running| *running >= AT_ONCE)
            .unwrap_or_else(PoisonError::into_inner);
        *running += 1;
        Self
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *lock(&RUNNING) -= 1;
        ENDED.notify_one();
    }
}

/// Puts `bytes` at `path` whole or not at all.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    if let Err(err) = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path)) {
        let _ = fs::remove_file(temp);
        if err.kind() != io::ErrorKind::AlreadyExists {
            return Err(err);
        }
    }
    Ok(())
}
