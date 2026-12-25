//! Signed-in playback: a visible window on the `youtube` profile that plays YouTube's own watch
//! page, which Fermata reads and drives with fixed scripts. Only one plays at a time.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, Url, WebviewWindow};

use super::profile;

const LABEL: &str = "youtube-player";
/// How often the page's player is read.
const POLL: Duration = Duration::from_millis(250);
/// How long one reading may take before the window counts as gone.
const READ: Duration = Duration::from_secs(5);

/// Each open replaces the one before, whose reader then stops.
static OPENED: AtomicU64 = AtomicU64::new(0);

/// What the page's player reports.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PlayerEvent {
    State {
        seconds: f64,
        length: Option<f64>,
        playing: bool,
        /// The video played to its end, or YouTube moved on to another.
        ended: bool,
        /// YouTube refuses the video to this account.
        refused: bool,
    },
    /// An advert plays, and the video waits for it.
    Advert,
    /// The person closed the window.
    Closed,
}

#[derive(Clone, Copy, Debug, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PlayerCommand {
    Play,
    Pause,
    Seek {
        seconds: f64,
    },
    /// `level` from 0 to 1.
    Volume {
        level: f64,
        muted: bool,
    },
    Rate {
        rate: f64,
    },
}

/// The player on the watch page, as JSON. `origin` tells one loaded page from the next.
const READOUT: &str = "(() => { \
    const player = document.getElementById('movie_player'); \
    const video = new URLSearchParams(location.search).get('v'); \
    const origin = performance.timeOrigin; \
    if (location.pathname !== '/watch' || typeof player?.getPlayerState !== 'function') \
        return { ready: false, video, origin }; \
    const response = player.getPlayerResponse?.(); \
    return { ready: true, origin, video: response?.videoDetails?.videoId ?? video, \
        status: response?.playabilityStatus?.status ?? null, \
        state: player.getPlayerState(), seconds: player.getCurrentTime(), \
        length: player.getDuration(), advert: player.classList.contains('ad-showing') }; })()";

/// The frame that shows, as the data URL of a PNG, or `null` without one.
const FRAME: &str = "(() => { \
    const video = document.querySelector('#movie_player video'); \
    if (!(video?.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA)) return null; \
    const canvas = document.createElement('canvas'); \
    canvas.width = video.videoWidth; \
    canvas.height = video.videoHeight; \
    canvas.getContext('2d').drawImage(video, 0, 0); \
    return canvas.toDataURL('image/png'); })()";

#[derive(Debug, Deserialize)]
struct Readout {
    ready: bool,
    origin: Option<f64>,
    video: Option<String>,
    status: Option<String>,
    state: Option<i32>,
    seconds: Option<f64>,
    length: Option<f64>,
    advert: Option<bool>,
}

/// What a reading says, for the page playing `video`. `None` while the page loads.
fn event(readout: &Readout, video: &str) -> Option<PlayerEvent> {
    if !readout.ready {
        return None;
    }
    if readout.advert == Some(true) {
        return Some(PlayerEvent::Advert);
    }
    let other = readout.video.as_deref().is_some_and(|id| id != video);
    // YouTube's player states: -1 unstarted, 0 ended, 1 playing, 2 paused, 3 buffering.
    let state = readout.state.unwrap_or(-1);
    Some(PlayerEvent::State {
        seconds: readout.seconds.filter(|s| s.is_finite()).unwrap_or(0.0),
        length: readout.length.filter(|l| l.is_finite() && *l > 0.0),
        playing: !other && matches!(state, 1 | 3),
        ended: other || state == 0,
        refused: (readout.status.as_deref()).is_some_and(|status| status != "OK"),
    })
}

/// Fixed script for a command, with only numbers in it.
fn script(command: PlayerCommand) -> Option<String> {
    let call = match command {
        PlayerCommand::Play => "player.playVideo()".to_owned(),
        PlayerCommand::Pause => "player.pauseVideo()".to_owned(),
        PlayerCommand::Seek { seconds } if seconds.is_finite() => {
            format!("player.seekTo({}, true)", seconds.max(0.0))
        }
        PlayerCommand::Volume { level, muted } if level.is_finite() => format!(
            "player.setVolume({}); player.{}()",
            (level.clamp(0.0, 1.0) * 100.0).round(),
            if muted { "mute" } else { "unMute" }
        ),
        PlayerCommand::Rate { rate } if rate.is_finite() && rate > 0.0 => {
            format!("player.setPlaybackRate({rate})")
        }
        _ => return None,
    };
    Some(format!(
        "(() => {{ const player = document.getElementById('movie_player'); \
         if (typeof player?.getPlayerState === 'function') {call}; }})()"
    ))
}

/// A YouTube video ID, which alone goes into the page's address.
fn valid(video: &str) -> bool {
    video.len() == 11
        && (video.bytes()).all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Without `start` the page picks where to play, which is the live edge of a stream that airs.
fn watch_url(video: &str, start: Option<f64>) -> Url {
    let mut url = Url::parse("https://www.youtube.com/watch").expect("valid URL");
    url.query_pairs_mut().append_pair("v", video);
    if let Some(start) = start {
        let seconds = if start.is_finite() {
            start.max(0.0)
        } else {
            0.0
        };
        (url.query_pairs_mut()).append_pair("t", &format!("{}s", seconds.floor() as u64));
    }
    url
}

/// Plays `video` from `start`, or a stream that airs from its live edge, in the signed-in window,
/// opening it when needed, and sends what its player does to `events` until another open or the
/// window closes.
#[tauri::command]
#[specta::specta]
pub async fn open_youtube_player(
    app: AppHandle,
    video: String,
    start: Option<f64>,
    title: String,
    events: Channel<PlayerEvent>,
) -> Result<(), String> {
    if !valid(&video) {
        return Err("not a YouTube video ID".into());
    }
    let url = watch_url(&video, start);
    // The page before the navigation answers until the new one loads, even for the same video.
    let mut left = None;
    let window = match app.get_webview_window(LABEL) {
        Some(window) => {
            let before = window.clone();
            left = tauri::async_runtime::spawn_blocking(move || read(&before))
                .await
                .ok()
                .flatten()
                .and_then(|readout| readout.origin);
            window.navigate(url).map_err(|error| error.to_string())?;
            window
        }
        None => profile::window(&app, LABEL, url)
            .title(&title)
            .inner_size(960.0, 600.0)
            .min_inner_size(480.0, 320.0)
            .build()
            .map_err(|error| error.to_string())?,
    };
    let _ = window.set_title(&title);
    let opened = OPENED.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || follow(&app, opened, &video, left, &events));
    Ok(())
}

/// Reads the window's player until another open replaces this one or the window closes.
/// Readings start once a page other than the `left` one plays `video`.
fn follow(
    app: &AppHandle,
    opened: u64,
    video: &str,
    left: Option<f64>,
    events: &Channel<PlayerEvent>,
) {
    let mut arrived = false;
    loop {
        pause();
        if OPENED.load(Ordering::SeqCst) != opened {
            return;
        }
        let Some(window) = app.get_webview_window(LABEL) else {
            let _ = events.send(PlayerEvent::Closed);
            return;
        };
        let Some(readout) = read(&window) else {
            continue;
        };
        if OPENED.load(Ordering::SeqCst) != opened {
            return;
        }
        arrived |= readout.ready
            && readout.video.as_deref() == Some(video)
            && (left.is_none() || readout.origin != left);
        if !arrived {
            continue;
        }
        if let Some(event) = event(&readout, video)
            && events.send(event).is_err()
        {
            return;
        }
    }
}

fn read(window: &WebviewWindow) -> Option<Readout> {
    ask(window, READOUT)
}

/// What `script` gives in the window's page.
fn ask<T: DeserializeOwned>(window: &WebviewWindow, script: &str) -> Option<T> {
    let (sender, answer) = mpsc::channel();
    window
        .eval_with_callback(script, move |result| {
            let _ = sender.send(result);
        })
        .ok()?;
    serde_json::from_str(&answer.recv_timeout(READ).ok()?).ok()
}

#[expect(
    clippy::disallowed_methods,
    reason = "WebView2 has no event for the page's player"
)]
fn pause() {
    thread::sleep(POLL);
}

/// Works the signed-in window's player. Does nothing without the window.
#[tauri::command]
#[specta::specta]
pub fn control_youtube_player(app: AppHandle, command: PlayerCommand) -> Result<(), String> {
    let (Some(window), Some(script)) = (app.get_webview_window(LABEL), script(command)) else {
        return Ok(());
    };
    window.eval(script).map_err(|error| error.to_string())
}

/// The frame that the signed-in window shows, as the base64 of a PNG at the source's size.
#[tauri::command]
#[specta::specta]
pub async fn youtube_player_frame(app: AppHandle) -> Result<String, String> {
    let window = (app.get_webview_window(LABEL)).ok_or("the YouTube window is closed")?;
    let url: Option<String> =
        tauri::async_runtime::spawn_blocking(move || ask(&window, FRAME).flatten())
            .await
            .map_err(|error| error.to_string())?;
    (url.as_deref())
        .and_then(|url| url.strip_prefix("data:image/png;base64,"))
        .map(str::to_owned)
        .ok_or_else(|| "the YouTube window shows no picture".to_owned())
}

/// Closes the signed-in window, which stops its reader.
#[tauri::command]
#[specta::specta]
pub fn close_youtube_player(app: AppHandle) -> Result<(), String> {
    OPENED.fetch_add(1, Ordering::SeqCst);
    match app.get_webview_window(LABEL) {
        Some(window) => window.close().map_err(|error| error.to_string()),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readout(json: serde_json::Value) -> Readout {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn only_video_ids_reach_the_page_and_times_floor() {
        assert!(valid("abcDEF_-123"));
        for bad in [
            "abcDEF_-12",
            "abcDEF_-1234",
            "abc&EF_-123",
            "abc/EF_-123",
            "가bcDEF_-12",
        ] {
            assert!(!valid(bad), "{bad}");
        }
        assert_eq!(
            watch_url("abcDEF_-123", Some(61.9)).as_str(),
            "https://www.youtube.com/watch?v=abcDEF_-123&t=61s"
        );
        assert_eq!(
            watch_url("abcDEF_-123", Some(f64::NAN)).as_str(),
            "https://www.youtube.com/watch?v=abcDEF_-123&t=0s"
        );
        assert_eq!(
            watch_url("abcDEF_-123", None).as_str(),
            "https://www.youtube.com/watch?v=abcDEF_-123"
        );
    }

    #[test]
    fn commands_carry_only_finite_numbers() {
        let seek = script(PlayerCommand::Seek { seconds: 12.5 }).unwrap();
        assert!(seek.contains("player.seekTo(12.5, true)"));
        assert!(script(PlayerCommand::Seek { seconds: f64::NAN }).is_none());
        assert!(script(PlayerCommand::Rate { rate: 0.0 }).is_none());
        let volume = script(PlayerCommand::Volume {
            level: 1.7,
            muted: true,
        })
        .unwrap();
        assert!(volume.contains("player.setVolume(100); player.mute()"));
    }

    #[test]
    fn a_reading_reports_playback_refusal_and_the_end() {
        let video = "abcDEF_-123";
        assert_eq!(
            event(&readout(serde_json::json!({ "ready": false })), video),
            None
        );
        let playing = readout(serde_json::json!({
            "ready": true, "video": video, "status": "OK", "state": 1,
            "seconds": 30.5, "length": 600.0, "advert": false,
        }));
        assert_eq!(
            event(&playing, video),
            Some(PlayerEvent::State {
                seconds: 30.5,
                length: Some(600.0),
                playing: true,
                ended: false,
                refused: false,
            })
        );
        let advert = readout(serde_json::json!({ "ready": true, "advert": true, "state": 1 }));
        assert_eq!(event(&advert, video), Some(PlayerEvent::Advert));
        let refused = readout(serde_json::json!({
            "ready": true, "video": video, "status": "LOGIN_REQUIRED", "state": -1,
            "seconds": 0.0, "length": 0.0,
        }));
        assert!(matches!(
            event(&refused, video),
            Some(PlayerEvent::State {
                refused: true,
                length: None,
                ..
            })
        ));
        let next = readout(serde_json::json!({
            "ready": true, "video": "zzzzzzzzzzz", "status": "OK", "state": 1, "seconds": 3.0,
        }));
        assert!(matches!(
            event(&next, video),
            Some(PlayerEvent::State {
                ended: true,
                playing: false,
                ..
            })
        ));
    }

    #[test]
    fn the_readout_parses_in_a_page() {
        let test = format!(
            r#"
            const assert = require('node:assert/strict');
            globalThis.location = {{ pathname: '/watch', search: '?v=abcDEF_-123' }};
            const player = {{
                getPlayerState: () => 2, getCurrentTime: () => 4, getDuration: () => 9,
                getPlayerResponse: () => ({{ playabilityStatus: {{ status: 'OK' }} }}),
                classList: {{ contains: () => false }},
            }};
            globalThis.document = {{ getElementById: () => player }};
            assert.deepEqual({READOUT}, {{
                ready: true, origin: performance.timeOrigin, video: 'abcDEF_-123', status: 'OK',
                state: 2, seconds: 4, length: 9, advert: false,
            }});
            globalThis.document = {{ getElementById: () => null }};
            assert.deepEqual({READOUT}, {{
                ready: false, video: 'abcDEF_-123', origin: performance.timeOrigin,
            }});
            "#
        );
        let status = std::process::Command::new("node")
            .args(["--eval", &test])
            .status()
            .unwrap();
        assert!(status.success());
    }
}
