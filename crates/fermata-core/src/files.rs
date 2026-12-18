//! File names and places Fermata writes outside the Archive.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

/// Names Windows keeps for devices, whatever the extension after them.
const DEVICES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// `text` as a file name Windows takes: without the characters it refuses, at most `most`
/// characters, never a device name, and `Fermata` when nothing is left.
pub fn stem(text: &str, most: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let stem: String = words.join(" ").chars().take(most).collect();
    let stem = stem.trim_end_matches(['.', ' ']);
    let base = stem.split('.').next().unwrap_or_default().trim_end();
    if stem.is_empty() {
        "Fermata".to_owned()
    } else if DEVICES
        .iter()
        .any(|device| device.eq_ignore_ascii_case(base))
    {
        format!("_{stem}")
    } else {
        stem.to_owned()
    }
}

/// Creates `<name>.<extension>` in `folder`, or `<name> (2).<extension>` and on when that exists.
/// Never opens a file that was already there.
pub fn claim_new(folder: &Path, name: &str, extension: &str) -> io::Result<(File, PathBuf)> {
    for n in 1..1000 {
        let path = match n {
            1 => folder.join(format!("{name}.{extension}")),
            n => folder.join(format!("{name} ({n}).{extension}")),
        };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("too many files share this name"))
}

/// Whether `path` resolves inside `root`, comparing names as Windows does, without case.
pub fn inside(path: &Path, root: &Path) -> io::Result<bool> {
    let path = path.canonicalize()?;
    let root = root.canonicalize()?;
    let mut path = path.components();
    Ok(root
        .components()
        .all(|part| path.next().is_some_and(|other| same(part, other))))
}

fn same(a: Component<'_>, b: Component<'_>) -> bool {
    let (a, b) = (
        a.as_os_str().to_string_lossy(),
        b.as_os_str().to_string_lossy(),
    );
    a == b || a.to_lowercase() == b.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stem_takes_out_what_windows_refuses() {
        assert_eq!(stem("A: <B>  \"C\"?. ", 80), "A B C");
        assert_eq!(stem("...", 80), "Fermata");
        assert_eq!(stem(&"가".repeat(200), 120).chars().count(), 120);
        assert_eq!(stem("aux.live talk", 80), "_aux.live talk");
        assert_eq!(stem("Con", 80), "_Con");
        assert_eq!(stem("Console", 80), "Console");
    }

    #[test]
    fn claim_new_never_opens_a_file_that_was_there() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("Song.mkv"), b"kept").unwrap();
        let (_, path) = claim_new(folder.path(), "Song", "mkv").unwrap();
        assert_eq!(path, folder.path().join("Song (2).mkv"));
        assert_eq!(
            std::fs::read(folder.path().join("Song.mkv")).unwrap(),
            b"kept"
        );
    }

    #[test]
    fn inside_ignores_case() {
        let root = tempfile::tempdir().unwrap();
        let below = root.path().join("Channels");
        std::fs::create_dir(&below).unwrap();
        let shouted = PathBuf::from(root.path().to_string_lossy().to_uppercase()).join("channels");
        assert!(inside(&shouted, root.path()).unwrap());
        assert!(inside(root.path(), root.path()).unwrap());
        assert!(!inside(root.path(), &below).unwrap());
    }
}
