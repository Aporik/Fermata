//! yt-dlp's output names, which tie a file to the media file that shares its stem.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::archive::AttachmentKind;

/// A file that belongs to a media file because it shares the media file's stem.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Sidecar {
    pub path: PathBuf,
    pub kind: AttachmentKind,
}

/// Suffixes that yt-dlp appends to the media stem, compared without case.
const FIXED: [(&str, AttachmentKind); 4] = [
    (".info.json", AttachmentKind::Info),
    (".live_chat.json", AttachmentKind::LiveChat),
    (".annotations.xml", AttachmentKind::Annotations),
    (".description", AttachmentKind::Description),
];
const SUBTITLES: [&str; 4] = ["vtt", "srt", "ass", "lrc"];
const THUMBNAILS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// Downloads that yt-dlp has not finished. Probing one can succeed on a partial file.
const INCOMPLETE: [&str; 2] = [".part", ".ytdl"];

/// The media stems that a file name can belong to, most specific first, with what the file
/// holds. Empty for a name that is not a sidecar, which may be media.
///
/// `Song [id].en.vtt` belongs to `Song [id]` as English subtitles, or to `Song [id].en`.
pub(super) fn sidecar_stems(name: &str) -> Vec<(String, AttachmentKind)> {
    let lower = name.to_lowercase();
    for (suffix, kind) in FIXED {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            return vec![(name[..name.len() - suffix.len()].to_owned(), kind)];
        }
    }
    let Some((rest, extension)) = name.rsplit_once('.') else {
        return Vec::new();
    };
    let extension = extension.to_lowercase();
    let kind = |tag: Option<&str>| {
        if SUBTITLES.contains(&extension.as_str()) {
            Some(AttachmentKind::Subtitles(tag.map(str::to_owned)))
        } else if THUMBNAILS.contains(&extension.as_str()) {
            Some(AttachmentKind::Thumbnail)
        } else {
            None
        }
    };
    let Some(plain) = kind(None) else {
        return Vec::new();
    };
    let mut stems = Vec::new();
    if let Some((stem, tag)) = rest.rsplit_once('.')
        && is_tag(tag)
        && !stem.is_empty()
        && let Some(tagged) = kind(Some(tag))
    {
        stems.push((stem.to_owned(), tagged));
    }
    if !rest.is_empty() {
        stems.push((rest.to_owned(), plain));
    }
    stems
}

/// A language such as `en` or `zh-Hans`, or a thumbnail ID such as `maxresdefault`.
fn is_tag(tag: &str) -> bool {
    (1..=40).contains(&tag.len())
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

pub(super) fn is_incomplete(name: &str) -> bool {
    let lower = name.to_lowercase();
    INCOMPLETE.iter().any(|suffix| lower.ends_with(suffix))
}

/// The stem of a media file: its name without the last extension.
pub(super) fn media_stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Picks attachment names in an item folder, so that no two attachments share one.
#[derive(Default)]
pub(super) struct Names(BTreeSet<String>);

impl Names {
    pub(super) fn taken<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self(names.into_iter().map(str::to_owned).collect())
    }

    /// `info.json`, `subtitles.en.vtt`, `thumbnail.jpg`, then `thumbnail-2.jpg` for a second one.
    pub(super) fn next(&mut self, kind: &AttachmentKind, extension: &str) -> String {
        let base = match kind {
            AttachmentKind::Info => "info".to_owned(),
            AttachmentKind::LiveChat => "live_chat".to_owned(),
            AttachmentKind::Annotations => "annotations".to_owned(),
            AttachmentKind::Description => "description".to_owned(),
            AttachmentKind::Thumbnail => "thumbnail".to_owned(),
            AttachmentKind::Subtitles(Some(language)) => format!("subtitles.{language}"),
            AttachmentKind::Subtitles(None) => "subtitles".to_owned(),
        };
        let extension = extension.to_lowercase();
        let name = (1..)
            .map(|number| match number {
                1 => format!("{base}.{extension}"),
                n => format!("{base}-{n}.{extension}"),
            })
            .find(|name| !self.0.contains(name))
            .expect("some number is free");
        self.0.insert(name.clone());
        name
    }
}

/// The extension that a sidecar keeps in the item folder.
pub(super) fn extension(sidecar: &Sidecar) -> String {
    match sidecar.kind {
        AttachmentKind::Info | AttachmentKind::LiveChat => "json".to_owned(),
        AttachmentKind::Annotations => "xml".to_owned(),
        AttachmentKind::Description => "txt".to_owned(),
        AttachmentKind::Thumbnail | AttachmentKind::Subtitles(_) => sidecar
            .path
            .extension()
            .map_or_else(String::new, |e| e.to_string_lossy().to_lowercase()),
    }
}
