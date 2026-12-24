//! Generated media that test processes share through the build folder. nextest runs every test in
//! a process of its own, so memory cannot hold what several of them need.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

/// The file `name` of the cache, which `make` writes the first time any test asks for it. `name`
/// must change with everything that shapes the content. Tests only read the file, or copy it.
pub(super) fn file(name: &str, make: impl FnOnce(&Path)) -> PathBuf {
    file_in(&folder(), name, make)
}

fn file_in(folder: &Path, name: &str, make: impl FnOnce(&Path)) -> PathBuf {
    let path = folder.join(name);
    if path.exists() {
        return path;
    }
    fs::create_dir_all(folder).unwrap();
    // Other tests that need the file wait here instead of making it too.
    let lock = File::create(folder.join(format!("{name}.lock"))).unwrap();
    lock.lock().unwrap();
    if !path.exists() {
        // Only a whole file gets the name, so a test that is killed leaves none that looks done.
        let partial = tempfile::Builder::new()
            .suffix(name)
            .tempfile_in(folder)
            .unwrap()
            .into_temp_path();
        make(&partial);
        partial.persist(&path).unwrap();
    }
    path
}

/// Beside the build that holds this test executable, so whatever deletes the build deletes it.
fn folder() -> PathBuf {
    let executable = std::env::current_exe().unwrap();
    // Cargo's layouts put it in `debug/deps/` or below `debug/build/`.
    let inside = (executable.ancestors())
        .find(|folder| folder.ends_with("build") || folder.ends_with("deps"))
        .expect("Cargo built this test");
    inside.with_file_name("test-media")
}

#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::*;

    #[test]
    fn tests_that_ask_at_once_share_one_making() {
        let dir = tempfile::tempdir().unwrap();
        let made = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let path = file_in(dir.path(), "sound.mka", |partial| {
                        made.fetch_add(1, Ordering::Relaxed);
                        fs::write(partial, "whole").unwrap();
                    });
                    assert_eq!(fs::read(path).unwrap(), b"whole");
                });
            }
        });
        assert_eq!(made.into_inner(), 1);
    }

    #[test]
    fn a_making_that_fails_leaves_nothing_to_share() {
        let dir = tempfile::tempdir().unwrap();
        let failed = catch_unwind(|| {
            file_in(dir.path(), "sound.mka", |partial| {
                fs::write(partial, "part").unwrap();
                panic!("ffmpeg could not write it");
            })
        });
        assert!(failed.is_err());
        let path = file_in(dir.path(), "sound.mka", |partial| {
            fs::write(partial, "whole").unwrap();
        });
        assert_eq!(fs::read(path).unwrap(), b"whole");
        // The file and its lock.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
