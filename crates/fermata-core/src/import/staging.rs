use super::{Cancel, ImportError, Importer, Probe, Sidecar, same, sidecar};
use crate::archive::{AttachmentKind, StagedAttachment};
use std::{fs, io, path::Path};

pub(super) fn copy_sidecar(source: &Path, target: &Path, cancel: &Cancel) -> io::Result<()> {
    use io::Read;
    let mut source = fs::File::open(source)?;
    let mut target = fs::File::create(target)?;
    while !cancel.is_cancelled() {
        if io::copy(&mut source.by_ref().take(1 << 20), &mut target)? == 0 {
            break;
        }
    }
    Ok(())
}

/// Decides which sidecars the item keeps. A sidecar is left out when the item already holds the
/// same content, as [`same`] defines it.
pub(super) struct Sidecars<'a> {
    cancel: &'a Cancel,
    importer: &'a Importer,
    source: &'a Path,
    probe: &'a Probe,
    /// SHA-256 of every thumbnail kept so far.
    thumbnails: Vec<String>,
    /// Cues of each WebVTT or SubRip stream in the Matroska copy, read when first needed.
    embedded: Option<Vec<Vec<same::Cue>>>,
}

impl<'a> Sidecars<'a> {
    pub(super) fn new(
        importer: &'a Importer,
        source: &'a Path,
        probe: &'a Probe,
        pictures: &[StagedAttachment],
        cancel: &'a Cancel,
    ) -> Result<Self, ImportError> {
        let mut thumbnails = Vec::new();
        for picture in pictures {
            let Some(hash) = hash(picture.path(), cancel)? else {
                break;
            };
            thumbnails.push(hash);
        }
        Ok(Self {
            cancel,
            importer,
            source,
            probe,
            thumbnails,
            embedded: None,
        })
    }

    pub(super) fn keep(
        &mut self,
        sidecar: &Sidecar,
        description: Option<&str>,
    ) -> Result<bool, ImportError> {
        let read = || {
            fs::read_to_string(&sidecar.path)
                .map_err(|error| ImportError::Source(sidecar.path.clone(), error))
        };
        Ok(match &sidecar.kind {
            AttachmentKind::Thumbnail => {
                let Some(hash) = hash(&sidecar.path, self.cancel)? else {
                    return Ok(false);
                };
                let new = !self.thumbnails.contains(&hash);
                self.thumbnails.push(hash);
                new
            }
            AttachmentKind::Description => match description {
                Some(description) => !same::same_text(description, &read()?),
                None => true,
            },
            AttachmentKind::Subtitles(_) => {
                if !matches!(sidecar::extension(sidecar).as_str(), "vtt" | "srt") {
                    return Ok(true);
                }
                let bytes = fs::read(&sidecar.path)
                    .map_err(|error| ImportError::Source(sidecar.path.clone(), error))?;
                match std::str::from_utf8(&bytes).ok().and_then(same::cues) {
                    Some(cues) => !self.embedded()?.contains(&cues),
                    None => true,
                }
            }
            AttachmentKind::Info
            | AttachmentKind::LiveChat
            | AttachmentKind::Annotations
            | AttachmentKind::AutomaticCaptions(_) => true,
        })
    }

    fn embedded(&mut self) -> Result<&[Vec<same::Cue>], ImportError> {
        if self.embedded.is_none() {
            let mut embedded = Vec::new();
            for stream in self.probe.copied() {
                if self.cancel.is_cancelled() {
                    break;
                }
                if matches!(stream.codec.as_deref(), Some("webvtt" | "subrip")) {
                    let text = self.importer.tool.subtitle_text(self.source, stream)?;
                    embedded.extend(same::cues(&text));
                }
            }
            self.embedded = Some(embedded);
        }
        Ok(self.embedded.as_deref().unwrap_or_default())
    }
}

fn hash(path: &Path, cancel: &Cancel) -> Result<Option<String>, ImportError> {
    same::sha256(path, Some(cancel)).map_err(|error| ImportError::Source(path.to_owned(), error))
}
