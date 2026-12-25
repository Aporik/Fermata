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

/// How asking for a video went.
#[derive(Debug, PartialEq)]
pub enum RemoteAnswer {
    Found(Remote),
    /// YouTube refused with 403, or left out the captions because of a limit. It answers so when
    /// captions alone are limited, so no captions may be asked for now, and nothing is known of
    /// other requests.
    Refused,
}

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

/// A caption track to ask for.
enum Track {
    Publisher(String),
    Automatic(String),
}

impl Downloader {
    /// Reads the comments and one caption track: the publisher's in the spoken language, else the
    /// automatic one in it, else any of the publisher's. The next of these is asked for only when
    /// one has no words. `scratch` is a fresh directory that the caller owns and removes. Returns
    /// `None` when cancelled.
    pub fn remote_captions(
        &self,
        yt_dlp: &Path,
        video: &str,
        scratch: &Path,
        account: &dyn Account,
        cancel: &Cancel,
    ) -> Result<Option<RemoteAnswer>, DownloadError> {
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
            match run(Fetch::Comments, &url)? {
                None => return Ok(None),
                Some(Ran::Refused) => return Ok(Some(RemoteAnswer::Refused)),
                Some(Ran::Done) => {}
            }
            let path = work.join(INFO);
            let bytes = fs::read(&path).map_err(io_error(&path))?;
            let info: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let tracks = choices(&info, info::original(&bytes));
            let mut captions = None;
            for track in &tracks {
                let (fetch, stem) = match track {
                    Track::Publisher(key) => (Fetch::Publisher(key), STEM),
                    Track::Automatic(key) => (Fetch::Automatic(key), AUTOMATIC),
                };
                match run(fetch, "")? {
                    None => return Ok(None),
                    Some(Ran::Refused) => return Ok(Some(RemoteAnswer::Refused)),
                    Some(Ran::Done) => captions = written(&work, stem),
                }
                if captions.is_some() {
                    break;
                }
            }
            Ok(Some(RemoteAnswer::Found(Remote {
                captions,
                comments: comments(&info),
            })))
        })
    }

    /// Fails where a save goes on: a caption left out must not count as one that is not there.
    fn captions_run(
        &self,
        yt_dlp: &Path,
        url: &str,
        fetch: Fetch<'_>,
        folders: (&Path, &Path),
        session: Option<&Session>,
        cancel: &Cancel,
    ) -> Result<Option<Ran>, DownloadError> {
        let forbidden = |message: &str| message.contains("HTTP Error 403");
        match self.attempt(yt_dlp, url, fetch, folders, session, cancel, &mut |_| {}) {
            Ok(None) => Ok(None),
            Ok(Some(fetched)) => {
                let Some(message) = fetched.missed else {
                    return Ok(Some(Ran::Done));
                };
                let failure = classify(&message);
                let limited = matches!(failure, Failure::RateLimited | Failure::BotCheck);
                if limited || forbidden(&message) {
                    return Ok(Some(Ran::Refused));
                }
                Err(DownloadError::YtDlp { failure, message })
            }
            Err(DownloadError::YtDlp {
                failure: Failure::Transient,
                message,
            }) if forbidden(&message) => Ok(Some(Ran::Refused)),
            Err(error) => Err(error),
        }
    }
}

enum Ran {
    Done,
    Refused,
}

/// The tracks to try, the best first. `original` is the key of the automatic captions in the
/// spoken language.
fn choices(info: &Value, original: Option<String>) -> Vec<Track> {
    let spoken = (info["language"].as_str())
        .or(original.as_deref())
        .and_then(primary);
    let mut publisher: Vec<&String> = (info["subtitles"].as_object().into_iter().flatten())
        .filter(|(key, formats)| {
            *key != "live_chat" && is_plain(key) && !array(Some(formats)).is_empty()
        })
        .map(|(key, _)| key)
        .collect();
    publisher.sort();
    let own = (publisher.iter()).position(|key| spoken.is_none() || primary(key) == spoken);
    let own = own.map(|own| publisher.remove(own));
    (own.into_iter().cloned().map(Track::Publisher))
        .chain(original.map(Track::Automatic))
        .chain(
            publisher
                .first()
                .map(|key| Track::Publisher((*key).clone())),
        )
        .collect()
}

/// Whether `--sub-langs`, a comma-separated list of regexes in which a leading `-` excludes, reads
/// `key` as nothing but the key.
fn is_plain(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_alphanumeric())
        && key != "all"
        && (key.bytes()).all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// The track with words that yt-dlp wrote as `<stem>.<key>.<format>`.
fn written(work: &Path, stem: &str) -> Option<RemoteCaptions> {
    let automatic = stem == AUTOMATIC;
    (fs::read_dir(work).into_iter().flatten().flatten()).find_map(|entry| {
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
        text: chapters.join("\n"),
        pinned: false,
        uploader: true,
        is_chapters: true,
    });
    let told = (array(info.get("comments")).iter())
        .filter_map(|comment| {
            Some(RemoteComment {
                text: comment["text"].as_str()?.to_owned(),
                pinned: comment["is_pinned"].as_bool().unwrap_or(false),
                uploader: comment["author_is_uploader"].as_bool().unwrap_or(false),
                is_chapters: false,
            })
        })
        .take(MOST_COMMENTS);
    chapters.into_iter().chain(told).collect()
}
