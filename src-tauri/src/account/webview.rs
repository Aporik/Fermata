//! The `youtube` profile as the session owner uses it: one hidden window that loads YouTube pages
//! so YouTube's own scripts renew the cookies.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fermata_core::youtube::account::{Cookie, Jar};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, Url, WebviewWindow};

type Pages = Arc<Mutex<Option<Sender<Url>>>>;

use super::profile;
use super::session::{Active, Browser};
use crate::media::lock;

const LABEL: &str = "youtube-session";
/// How long a page may take to finish loading.
const LOAD: Duration = Duration::from_secs(15);
/// How often a wait without an event looks again.
const POLL: Duration = Duration::from_millis(250);
/// How long a sign-out waits for the profile to drop its sign-in cookies.
const CLEAR: Duration = Duration::from_secs(5);

/// Reads which channel the page acts as. `ytcfg` names a brand account's page ID in
/// `DELEGATED_SESSION_ID`, and leaves it out for the account's own channel.
const READOUT: &str = "(() => { const get = (key) => window.ytcfg?.get?.(key); \
    const signedIn = get('LOGGED_IN'); \
    return signedIn === undefined ? null : signedIn && (get('DELEGATED_SESSION_ID') ?? ''); })()";

// The switcher updates this tab's session storage before following signinUrl. Otherwise
// YouTube can reload with sttick and restore the previous channel even after a successful 303.
const PREPARE_SWITCH: &str = "(() => {
    if (location.href !== 'https://www.youtube.com/robots.txt') return false;
    sessionStorage.removeItem('stickiness_reload');
    sessionStorage.removeItem('session_logininfo');
    sessionStorage.setItem('from_switch_account', '1');
    return true;
})()";

pub struct Profile {
    app: AppHandle,
    /// The pages that finished loading in the hidden window since the last load began.
    finished: Pages,
}

impl Profile {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            finished: Pages::default(),
        }
    }

    /// The hidden window, opened at the first load. Must not run on the main thread.
    fn window(&self) -> Option<WebviewWindow> {
        if let Some(window) = self.app.get_webview_window(LABEL) {
            return Some(window);
        }
        let finished = Arc::clone(&self.finished);
        let url = Url::parse("about:blank").expect("valid URL");
        profile::window(&self.app, LABEL, url)
            .visible(false)
            .skip_taskbar(true)
            .on_page_load(move |_, payload| {
                if payload.event() == PageLoadEvent::Finished
                    && let Some(sender) = lock(&finished).as_ref()
                {
                    let _ = sender.send(payload.url().clone());
                }
            })
            .build()
            .ok()
    }

    fn navigate(&self, window: &WebviewWindow, url: Url) -> bool {
        let (sender, pages) = mpsc::channel();
        *lock(&self.finished) = Some(sender);
        let loaded = window.navigate(url).is_ok() && self.wait_for_youtube(&pages);
        *lock(&self.finished) = None;
        loaded
    }

    fn wait_for_youtube(&self, pages: &Receiver<Url>) -> bool {
        let deadline = Instant::now() + LOAD;
        loop {
            match pages.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(url) if landed(&url) => return true,
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return false,
            }
        }
    }
}

impl Browser for Profile {
    fn load(&self, path: Option<&str>) -> Option<Active> {
        let url = match path {
            Some(path) => Url::parse("https://www.youtube.com/")
                .ok()?
                .join(path)
                .ok()?,
            None => Url::parse("https://m.youtube.com/").expect("valid URL"),
        };
        if !profile::is_youtube(&url) {
            return None;
        }
        let window = self.window()?;
        if path.is_some() {
            // Use a script-free document on the switcher's origin.
            let page = Url::parse("https://www.youtube.com/robots.txt").expect("valid URL");
            if !self.navigate(&window, page) {
                return None;
            }
            let (send, prepared) = mpsc::channel();
            window
                .eval_with_callback(PREPARE_SWITCH, move |result| {
                    let _ = send.send(result == "true");
                })
                .ok()?;
            if !prepared.recv_timeout(LOAD).ok()? {
                return None;
            }
        }
        if !self.navigate(&window, url) {
            return None;
        }
        let active = active(&window);
        let _ = window.navigate(Url::parse("about:blank").expect("valid URL"));
        Some(active)
    }

    fn cookies(&self) -> Option<Jar> {
        read_cookies(&self.window()?)
    }

    fn clear(&self) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        if window.clear_all_browsing_data().is_err() {
            return false;
        }
        let deadline = Instant::now() + CLEAR;
        while Instant::now() < deadline {
            if read_cookies(&window).is_some_and(|jar| !jar.signed_in()) {
                return true;
            }
            poll_pause();
        }
        false
    }
}

/// Whether a finished page is a YouTube page that says which channel it acts as. YouTube's
/// `/signin` page redirects to one, and still reads as the channel before the switch.
pub(super) fn landed(url: &Url) -> bool {
    profile::is_youtube(url) && url.path() != "/signin"
}

/// The channel a finished YouTube page acts as, once its `ytcfg` says whether it is signed in.
pub(super) fn active(window: &WebviewWindow) -> Active {
    let deadline = Instant::now() + LOAD;
    while Instant::now() < deadline {
        let (sender, readout) = mpsc::channel();
        let asked = window.eval_with_callback(READOUT, move |result| {
            let _ = sender.send(result);
        });
        let Some(result) = asked.ok().and_then(|()| readout.recv_timeout(LOAD).ok()) else {
            return Active::Unknown;
        };
        match serde_json::from_str::<Option<String>>(&result) {
            Ok(Some(id)) if id.is_empty() => return Active::Owner,
            Ok(Some(id)) => return Active::Brand(id),
            Ok(None) => poll_pause(),
            Err(_) => return Active::Unknown,
        }
    }
    Active::Unknown
}

#[expect(
    clippy::disallowed_methods,
    reason = "WebView2 has no event for `ytcfg` or an emptied cookie store"
)]
fn poll_pause() {
    thread::sleep(POLL);
}

/// The youtube.com cookies a window on the profile holds. Must not run on the main thread.
pub(super) fn read_cookies(window: &WebviewWindow) -> Option<Jar> {
    let url = Url::parse("https://www.youtube.com/").expect("valid URL");
    let cookies = window.cookies_for_url(url).ok()?;
    Some(Jar::new(cookies.iter().map(|cookie| {
        Cookie {
            // The cookie store strips the leading dot of a domain cookie, and YouTube sets its
            // sign-in cookies on `.youtube.com`.
            domain: cookie.domain().unwrap_or("www.youtube.com").to_owned(),
            subdomains: cookie.domain() == Some("youtube.com"),
            path: cookie.path().unwrap_or("/").to_owned(),
            secure: cookie.secure().unwrap_or_default(),
            http_only: cookie.http_only().unwrap_or_default(),
            expires: cookie
                .expires_datetime()
                .and_then(|at| u64::try_from(at.unix_timestamp()).ok())
                .unwrap_or_default(),
            name: cookie.name().to_owned(),
            value: cookie.value().to_owned(),
        }
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switcher_releases_the_tabs_previous_identity_only_on_youtube() {
        let test = format!(
            r#"
            const assert = require('node:assert/strict');
            const location = new URL('https://example.org/robots.txt');
            const prepare = () => {PREPARE_SWITCH};
            sessionStorage.setItem('session_logininfo', 'previous');
            sessionStorage.setItem('stickiness_reload', '1');
            assert.equal(prepare(), false);
            assert.equal(sessionStorage.getItem('session_logininfo'), 'previous');
            location.href = 'https://www.youtube.com/robots.txt';
            assert.equal(prepare(), true);
            assert.equal(sessionStorage.getItem('session_logininfo'), null);
            assert.equal(sessionStorage.getItem('stickiness_reload'), null);
            assert.equal(sessionStorage.getItem('from_switch_account'), '1');
            "#
        );
        let status = std::process::Command::new("node")
            .args(["--eval", &test])
            .status()
            .unwrap();
        assert!(status.success());
    }
}
