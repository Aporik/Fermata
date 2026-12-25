//! Reads a video's captions and top comments for the channel memory. Nothing of it reaches the
//! Archive, and no media or chat is fetched.

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::ytdlp::{AUTOMATIC, Fetch, STEM, classify};
use super::{DownloadError, Downloader, Failure, INFO, info, io_error};
use crate::import::Cancel;
use crate::memory::RemoteComment;
use crate::transcripts::captions::{Cue, Format, parse};
use crate::transcripts::original::primary;
use crate::youtube::account::{Account, Session};
use crate::youtube::array;

const MOST_COMMENTS: usize = 25;

#[derive(Debug, PartialEq)]
pub struct Remote {
    /// `None` for a video without any.
    pub captions: Option<RemoteCaptions>,
    /// The chapters written as one, then the top comments.
    pub comments: Vec<RemoteComment>,
}

/// One caption track, on the online video's seconds.
#[derive(Debug, PartialEq)]
pub struct RemoteCaptions {
    pub automatic: bool,
    pub language: String,
    pub cues: Vec<Cue>,
}

impl Downloader {
    /// Reads the publisher's captions in the spoken language, else the automatic ones in it, else
    /// any of the publisher's. `scratch` is a fresh directory that the caller owns and removes.
    /// Returns `None` when cancelled.
    pub fn remote_captions(
        &self,
        yt_dlp: &Path,
        video: &str,
        scratch: &Path,
        account: &dyn Account,
        cancel: &Cancel,
    ) -> Result<Option<Remote>, DownloadError> {
        let work = scratch.join("captions");
        fs::create_dir(&work).map_err(io_error(&work))?;
        let reset = || {
            fs::remove_dir_all(&work).map_err(io_error(&work))?;
            fs::create_dir(&work).map_err(io_error(&work))
        };
        let url = self.url(video);
        self.signed_in_if_needed(reset, account, cancel, &mut |_| {}, |session, _| {
            let run = |fetch, url: &str| {
                self.captions_run(yt_dlp, url, fetch, (&work, scratch), session, cancel)
            };
            if run(Fetch::Captions, &url)?.is_none() {
                return Ok(None);
            }
            let path = work.join(INFO);
            let bytes = fs::read(&path).map_err(io_error(&path))?;
            let original = info::original(&bytes);
            let info: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let spoken = (info["language"].as_str())
                .or(original.as_deref())
                .and_then(primary);
            let mut captions = tracks(&work, STEM);
            let own = (captions.iter())
                .position(|track| spoken.is_none() || primary(&track.language) == spoken);
            let captions = match (own, original) {
                (Some(own), _) => Some(captions.swap_remove(own)),
                (None, None) => captions.into_iter().next(),
                (None, Some(track)) => {
                    if run(Fetch::Automatic(&track), "")?.is_none() {
                        return Ok(None);
                    }
                    let automatic = tracks(&work, AUTOMATIC).into_iter().next();
                    automatic.or_else(|| captions.into_iter().next())
                }
            };
            Ok(Some(Remote {
                captions,
                comments: comments(&info),
            }))
        })
    }

    /// Fails where a save goes on: a caption left out must not count as one that is not there, and
    /// YouTube also refuses with 403 when it limits.
    fn captions_run(
        &self,
        yt_dlp: &Path,
        url: &str,
        fetch: Fetch<'_>,
        folders: (&Path, &Path),
        session: Option<&Session>,
        cancel: &Cancel,
    ) -> Result<Option<()>, DownloadError> {
        let ran = self.attempt(yt_dlp, url, fetch, folders, session, cancel, &mut |_| {});
        let (failure, message) = match ran {
            Ok(None) => return Ok(None),
            Ok(Some(fetched)) => match fetched.missed {
                None => return Ok(Some(())),
                Some(message) => (classify(&message), message),
            },
            Err(DownloadError::YtDlp { failure, message }) => (failure, message),
            Err(error) => return Err(error),
        };
        let refused = failure == Failure::Transient && message.contains("HTTP Error 403");
        Err(DownloadError::YtDlp {
            failure: if refused {
                Failure::RateLimited
            } else {
                failure
            },
            message,
        })
    }
}

/// The tracks with words that yt-dlp wrote as `<stem>.<key>.<format>`, ordered by their keys.
fn tracks(work: &Path, stem: &str) -> Vec<RemoteCaptions> {
    let automatic = stem == AUTOMATIC;
    let mut tracks: Vec<RemoteCaptions> = (fs::read_dir(work).into_iter().flatten().flatten())
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let format = Format::of(&name)?;
            let (key, _) = (name.strip_prefix(stem)?.strip_prefix('.')?).rsplit_once('.')?;
            let bytes = fs::read(entry.path()).ok()?;
            let cues = parse(format, &String::from_utf8_lossy(&bytes), automatic);
            (!cues.is_empty()).then(|| RemoteCaptions {
                automatic,
                language: key.strip_suffix("-orig").unwrap_or(key).to_owned(),
                cues,
            })
        })
        .collect();
    tracks.sort_by(|a, b| a.language.cmp(&b.language));
    tracks
}

fn comments(info: &Value) -> Vec<RemoteComment> {
    let chapters: Vec<String> = (array(info.get("chapters")).iter())
        .filter_map(|chapter| {
            let title = chapter["title"].as_str()?;
            // yt-dlp's name for the time before the first chapter.
            if title.starts_with("<Untitled Chapter") {
                return None;
            }
            #[expect(clippy::cast_possible_truncation, reason = "a video's length")]
            let at = chapter["start_time"].as_f64()? as i64;
            let (hours, minutes) = (at / 3600, at / 60 % 60);
            Some(format!("{hours}:{minutes:02}:{:02} {title}", at % 60))
        })
        .collect();
    let chapters = (!chapters.is_empty()).then(|| RemoteComment {
        id: "chapters".into(),
        text: chapters.join("\n"),
        author: None,
        pinned: false,
        uploader: true,
        is_chapters: true,
    });
    let told = (array(info.get("comments")).iter())
        .filter_map(|comment| {
            Some(RemoteComment {
                id: comment["id"].as_str()?.to_owned(),
                text: comment["text"].as_str()?.to_owned(),
                author: comment["author"].as_str().map(str::to_owned),
                pinned: comment["is_pinned"].as_bool().unwrap_or(false),
                uploader: comment["author_is_uploader"].as_bool().unwrap_or(false),
                is_chapters: false,
            })
        })
        .take(MOST_COMMENTS);
    chapters.into_iter().chain(told).collect()
}
