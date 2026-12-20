//! A chat replay while it is fetched, kept outside the Archive so a fetch that quitting, a crash
//! or a failure stopped continues from its last page.
//!
//! Each item has `<item>.jsonl`, the lines fetched so far, and `<item>.json`, the [`State`] of
//! the last page whose lines are on disk. Lines after that page, which a stop can leave, are cut
//! off when the spool opens again.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::archive::ItemId;
use crate::youtube::chat::{Checkpoint, Sink};

/// Where a fetch of one item's replay stopped.
#[derive(Serialize, Deserialize)]
struct State {
    /// The YouTube video, so a spool never continues another video's replay.
    video: String,
    /// Whether the fetch sent signed in. A fetch continues only in the context it began in.
    signed_in: bool,
    /// The length of the lines file at the checkpoint.
    bytes: u64,
    checkpoint: Checkpoint,
}

pub(super) struct Spool {
    lines: PathBuf,
    state: PathBuf,
    out: BufWriter<File>,
    video: String,
    signed_in: bool,
    /// Whether what the spool holds belongs to another fetch, which it keeps until this one
    /// writes, so a fetch that fails before its first page leaves it for the next attempt.
    stale: bool,
}

impl Spool {
    /// Opens the spool of `item` in `folder` for a fetch of `video`, and returns the checkpoint
    /// to continue from when an earlier fetch of the same video in the same context left one.
    /// Otherwise the spool starts empty once the fetch writes.
    pub(super) fn open(
        folder: &Path,
        item: ItemId,
        video: &str,
        signed_in: bool,
    ) -> io::Result<(Self, Option<Checkpoint>)> {
        fs::create_dir_all(folder)?;
        let (lines, state) = paths(folder, item);
        let kept = fs::read(&state)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<State>(&bytes).ok())
            .filter(|kept| kept.video == video && kept.signed_in == signed_in);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lines)?;
        let length = file.metadata()?.len();
        let resume = kept.filter(|kept| kept.bytes <= length);
        if let Some(kept) = &resume {
            file.set_len(kept.bytes)?;
        }
        let mut out = BufWriter::new(file);
        // Appends after what the checkpoint counted.
        io::Seek::seek(&mut out, io::SeekFrom::End(0))?;
        let spool = Self {
            lines,
            state,
            out,
            video: video.to_owned(),
            signed_in,
            stale: resume.is_none(),
        };
        Ok((spool, resume.map(|kept| kept.checkpoint)))
    }

    /// Drops everything fetched, for a fetch that starts over.
    pub(super) fn restart(&mut self) {
        self.stale = true;
    }

    /// Empties a spool that holds another fetch's lines, before this fetch writes.
    fn claim(&mut self) -> io::Result<()> {
        if self.stale {
            remove(&self.state)?;
            self.out.flush()?;
            self.out.get_mut().set_len(0)?;
            io::Seek::seek(&mut self.out, io::SeekFrom::Start(0))?;
            self.stale = false;
        }
        Ok(())
    }

    /// Writes out every line, and returns the file that holds them.
    pub(super) fn finish(mut self) -> io::Result<PathBuf> {
        self.claim()?;
        self.out.flush()?;
        self.out.get_ref().sync_all()?;
        Ok(self.lines.clone())
    }

    /// Removes the spool of `item`, after its replay was saved or its fetch will not continue.
    pub(super) fn discard(folder: &Path, item: ItemId) -> io::Result<()> {
        let (lines, state) = paths(folder, item);
        // The state goes first, so a spool is never left pointing past its lines.
        remove(&state)?;
        remove(&state.with_extension("json.part"))?;
        remove(&lines)
    }
}

impl Sink for Spool {
    fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        self.claim()?;
        self.out.write_all(line)
    }

    fn checkpoint(&mut self, checkpoint: &Checkpoint) -> io::Result<()> {
        self.claim()?;
        self.out.flush()?;
        let file = self.out.get_ref();
        file.sync_data()?;
        let state = State {
            video: self.video.clone(),
            signed_in: self.signed_in,
            bytes: file.metadata()?.len(),
            checkpoint: checkpoint.clone(),
        };
        let written = self.state.with_extension("json.part");
        {
            let mut out = File::create(&written)?;
            out.write_all(&serde_json::to_vec(&state).map_err(io::Error::other)?)?;
            out.sync_all()?;
        }
        fs::rename(&written, &self.state)
    }
}

fn paths(folder: &Path, item: ItemId) -> (PathBuf, PathBuf) {
    (
        folder.join(format!("{item}.jsonl")),
        folder.join(format!("{item}.json")),
    )
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}
