//! Turns each part of a recording into a version of its item.
//!
//! A part is remuxed with ffmpeg into a staged `<version-id>.mkv`, or `.mka` for audio alone,
//! which then joins the item with origin `recording` and its span on the broadcast clock. The
//! part's record names the staged version before the item is saved, so a part that an
//! interruption left behind after its version was saved is only removed. A part that cannot be
//! finalized keeps its bytes in `recording/`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::part::{self, Part};
use crate::MediaKind;
use crate::archive::{ItemId, Live, Origin, Pin, Span, VersionId};
use crate::lock;
use crate::process::{Process, bundled, command};
use crate::youtube::chat::live::Store;

/// What finalizing one part did.
#[derive(Clone, Debug, PartialEq)]
pub struct Finalized {
    pub part: u32,
    pub outcome: Result<Saved, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub version: VersionId,
    /// Where it falls on the broadcast clock, when known.
    pub span: Option<Span>,
}

/// Finalizes every part in `item`'s `recording/` folder, oldest first. `tools` holds `ffmpeg` and
/// `ffprobe`. Locks the Archive before the Workspace, only while it stages and saves.
pub fn finalize(
    store: &dyn Store,
    tools: &Path,
    item: ItemId,
    kind: MediaKind,
) -> io::Result<Vec<Finalized>> {
    let numbers: Vec<_> = (part::list(&recording(store, item)?.0)?.iter())
        .map(|part| part.number)
        .collect();
    let mut finalized = Vec::new();
    for number in numbers {
        // The first version that a part saves moves the item folder.
        let (folder, pin) = recording(store, item)?;
        let Some(part) = (part::list(&folder)?.into_iter()).find(|part| part.number == number)
        else {
            continue;
        };
        if part.size == 0 {
            part::remove(&folder, number)?;
            continue;
        }
        let outcome = finalize_part(store, tools, item, kind, &folder, pin, part);
        finalized.push(Finalized {
            part: number,
            outcome,
        });
    }
    Ok(finalized)
}

/// The item's `recording/` folder, which no other save moves while the pin is held.
fn recording(store: &dyn Store, item: ItemId) -> io::Result<(PathBuf, Pin)> {
    let pinned = lock(store.archive()).pin_folder(item);
    let (folder, pin) = pinned.map_err(io::Error::other)?;
    Ok((folder.join(part::FOLDER), pin))
}

fn finalize_part(
    store: &dyn Store,
    tools: &Path,
    item: ItemId,
    kind: MediaKind,
    folder: &Path,
    pin: Pin,
    mut part: Part,
) -> Result<Saved, String> {
    let media = part.media.clone().ok_or("the part has no media")?;
    if let Some(version) = part.record.version {
        let listed = {
            let archive = lock(store.archive());
            let record = &archive
                .catalog()
                .items
                .get(&item)
                .ok_or("the item is gone")?
                .record;
            let trashed = record.trash().iter().map(|t| &t.version);
            record
                .versions()
                .iter()
                .chain(trashed)
                .find(|listed| listed.id == version)
                .map(|listed| listed.map.first().copied())
        };
        if let Some(span) = listed {
            part::remove(folder, part.number).map_err(|error| error.to_string())?;
            return Ok(Saved { version, span });
        }
    }
    let ffmpeg = bundled(tools, "ffmpeg").ok_or("ffmpeg is missing")?;
    let ffprobe = bundled(tools, "ffprobe").ok_or("ffprobe is missing")?;
    let mut staged = lock(store.archive())
        .stage_media(kind, Origin::Recording)
        .map_err(|error| error.to_string())?;
    let version = staged.version().id;
    part.record.version = Some(version);
    let result = (|| {
        part::write(folder, part.number, &part.record).map_err(|error| error.to_string())?;
        remux(&ffmpeg, &media, staged.path(), kind)?;
        let length = duration(&ffprobe, staged.path())?;
        // A read that failed partway, as on a drive that went away, can still exit cleanly.
        if let Some(received) = part.record.received
            && length + (received * 0.05).max(10.0) < received
        {
            return Err(format!(
                "the remuxed part holds {length:.0} of the {received:.0} seconds received"
            ));
        }
        let span = part.record.broadcast_at().map(|broadcast| Span {
            at: 0.0,
            broadcast,
            length,
            estimated: part.record.wall_clock(),
        });
        staged.set_map(span.into_iter().collect());
        staged.flush().map_err(|error| error.to_string())?;
        let mut archive = lock(store.archive());
        let mut workspace = lock(store.workspace());
        // The item's first version moves its folder.
        drop(pin);
        let _ = archive
            .update_item(item, Some(&staged), &[], &mut workspace, |item| {
                item.live.get_or_insert(Live::Provisional);
                if let Some(start) = part.record.stream_start {
                    item.keep_started(start);
                }
            })
            .map_err(|error| error.to_string())?;
        let _ = workspace.transcript_media(item);
        let _ = workspace.transcript_due(&archive, item);
        Ok(span)
    })();
    match result {
        Ok(span) => {
            let removed = recording(store, item)
                .and_then(|(folder, _pin)| part::remove(&folder, part.number));
            removed.map_err(|error| error.to_string())?;
            Ok(Saved { version, span })
        }
        Err(error) => {
            let _ = fs::remove_file(staged.path());
            Err(error)
        }
    }
}

/// Copies the part's streams into Matroska. A part cut mid-frame by a kill ends in a broken
/// packet, which `+discardcorrupt` drops instead of failing the whole file.
fn remux(ffmpeg: &Path, part: &Path, target: &Path, kind: MediaKind) -> Result<(), String> {
    let mut command = command(ffmpeg);
    command
        .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
        // The sound can start segments after the picture, and ffmpeg must read until it does.
        .args(["-analyzeduration", "60M", "-probesize", "1G"])
        .args(["-fflags", "+discardcorrupt"])
        .arg("-i")
        .arg(part);
    match kind {
        MediaKind::Video => command.args(["-map", "0:v?", "-map", "0:a?"]),
        MediaKind::Audio => command.args(["-map", "0:a"]),
    };
    command
        .args(["-c", "copy", "-f", "matroska"])
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let output = Process::output(command).map_err(|error| error.to_string())?;
    let errors = String::from_utf8_lossy(&output.stderr);
    // ffmpeg exits cleanly after a read error, with what it read until then.
    let broken = errors
        .lines()
        .find(|line| line.contains("Error during demuxing") || line.contains("I/O error"));
    match (output.status.success(), broken) {
        (true, None) => Ok(()),
        (_, Some(line)) => Err(format!("ffmpeg could not read the whole part: {line}")),
        (false, None) => Err(format!(
            "ffmpeg could not remux the part: {}",
            errors.lines().last().unwrap_or("no message")
        )),
    }
}

/// The file's length in seconds.
fn duration(ffprobe: &Path, file: &Path) -> Result<f64, String> {
    let mut command = command(ffprobe);
    command
        .args(["-v", "error", "-show_entries", "format=duration"])
        .args(["-of", "default=noprint_wrappers=1:nokey=1"])
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = Process::output(command).map_err(|error| error.to_string())?;
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|length| length.is_finite() && *length > 0.0)
        .ok_or_else(|| "the remuxed part has no length".to_owned())
}
