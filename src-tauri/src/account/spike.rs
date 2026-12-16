//! Debug builds only: windows that show what the signed-in `youtube` profile can do.
//!
//! `FERMATA_YOUTUBE_SPIKE=signin=1,members=<video id>,live=<video id>,tracking=<none|basic|balanced|strict>`
//! opens, at launch, the sign-in window when `signin` is set, an app page with a player iframe and
//! a live chat iframe, the members-only watch page and live chat as top-level pages. Every field is
//! optional. The app page comes from the app's own origin only in a build with the
//! `custom-protocol` feature. Top-level YouTube pages print their path and whether they are signed
//! in, never account details.

use std::borrow::Cow;
use std::thread;

use tauri::http::{Response, StatusCode, header};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Url, WebviewWindow};

use super::profile;

pub const VARIABLE: &str = "FERMATA_YOUTUBE_SPIKE";
static CHANNEL: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
const PAGE: &str = "http://tauri.localhost/youtube-spike";
/// The app's CSP with YouTube frames added.
const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-src https://www.youtube.com";

#[derive(Default)]
struct Spike {
    sign_in: bool,
    /// Switches the watch window to the channel at this index of the account switcher's list.
    channel: Option<usize>,
    members: Option<String>,
    live: Option<String>,
    tracking: Option<String>,
}

impl Spike {
    fn parse(text: &str) -> Self {
        let mut spike = Self::default();
        for pair in text.split(',') {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            let value = value.trim().to_owned();
            match key.trim() {
                "members" if video_id(&value) => spike.members = Some(value),
                "live" if video_id(&value) => spike.live = Some(value),
                "tracking" => spike.tracking = Some(value),
                "signin" => spike.sign_in = value == "1",
                "channel" => spike.channel = value.parse().ok(),
                _ => eprintln!("youtube spike: ignored {key}"),
            }
        }
        spike
    }
}

fn video_id(value: &str) -> bool {
    value.len() == 11
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub fn open(app: &AppHandle, setting: &str) -> tauri::Result<()> {
    let spike = Spike::parse(setting);
    if spike.sign_in {
        reporting(profile::sign_in_window(app, "youtube-spike-sign-in")).build()?;
    }

    let html = page(&spike);
    let player = profile::window(
        app,
        "youtube-spike-player",
        PAGE.parse().expect("valid URL"),
    )
    .title("YouTube spike: iframes")
    .inner_size(900.0, 900.0)
    .on_navigation(|url| url.as_str().starts_with(PAGE) || profile::allowed(url))
    .on_web_resource_request(move |request, response| {
        if request.uri().path() == "/youtube-spike" {
            *response = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                .header(header::CONTENT_SECURITY_POLICY, CSP)
                .body(Cow::Owned(html.clone().into_bytes()))
                .expect("valid response");
        }
    })
    .build()?;
    if let Some(level) = &spike.tracking {
        set_tracking(&player, level)?;
    }

    let _ = CHANNEL.set(spike.channel);
    if let Some(members) = &spike.members {
        let url =
            Url::parse(&format!("https://www.youtube.com/watch?v={members}")).expect("valid URL");
        reporting(profile::window(app, "youtube-spike-watch", url))
            .title("YouTube spike: top-level watch page")
            .inner_size(1000.0, 800.0)
            .build()?;
    }
    if let Some(live) = &spike.live {
        let url =
            Url::parse(&format!("https://www.youtube.com/live_chat?v={live}")).expect("valid URL");
        reporting(profile::window(app, "youtube-spike-chat", url))
            .title("YouTube spike: top-level chat")
            .inner_size(420.0, 720.0)
            .build()?;
    }
    Ok(())
}

/// Reads `ytcfg` a few seconds after a YouTube page loads and passes the result out through the
/// document title, since the windows have no IPC.
const READOUT: &str = "setTimeout(() => { const get = (key) => window.ytcfg?.get?.(key); \
    document.title = 'fermata-spike ' + JSON.stringify({ loggedIn: get('LOGGED_IN'), \
    delegated: Boolean(get('DELEGATED_SESSION_ID')), sessionIndex: get('SESSION_INDEX') }); }, 3000);";

/// Prints each finished page's host and path and, on YouTube, the cookies and `ytcfg` readout.
fn reporting(
    builder: tauri::WebviewWindowBuilder<'_, tauri::Wry, AppHandle>,
) -> tauri::WebviewWindowBuilder<'_, tauri::Wry, AppHandle> {
    builder
        .on_page_load(|window, payload| {
            if payload.event() != PageLoadEvent::Finished {
                return;
            }
            let url = payload.url();
            println!(
                "youtube spike: {} loaded {}{}",
                window.label(),
                url.host_str().unwrap_or_default(),
                url.path()
            );
            if profile::is_youtube(url) {
                let _ = window.eval(READOUT);
                if window.label() == "youtube-spike-watch" {
                    report_channels(window.clone(), CHANNEL.get().copied().flatten());
                }
                report_cookies(window);
            }
        })
        .on_document_title_changed(|window, title| {
            if let Some(readout) = title.strip_prefix("fermata-spike ") {
                println!("youtube spike: {} {readout}", window.label());
            }
        })
}

fn page(spike: &Spike) -> String {
    let frame = |title: &str, src: Option<String>| match src {
        Some(src) => format!(
            r#"<h2>{title}</h2><iframe src="{src}" width="800" height="450" allow="autoplay; encrypted-media; fullscreen"></iframe>"#
        ),
        None => format!("<h2>{title}</h2><p>No video ID given.</p>"),
    };
    let player = frame(
        "Members-only player",
        spike
            .members
            .as_ref()
            .map(|id| format!("https://www.youtube.com/embed/{id}")),
    );
    let chat = frame(
        "Live chat",
        spike.live.as_ref().map(|id| {
            format!("https://www.youtube.com/live_chat?v={id}&amp;embed_domain=tauri.localhost")
        }),
    );
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>YouTube spike</title>\
         <style>body{{font:14px system-ui;margin:16px}}</style></head>\
         <body><p>Origin: <b>http://tauri.localhost</b>. Press F5 after signing in.</p>{player}{chat}</body></html>"
    )
}

/// Prints whether the profile holds the cookies of a signed-in session, never their values.
fn report_cookies(window: WebviewWindow) {
    thread::spawn(move || {
        let url = Url::parse("https://www.youtube.com/").expect("valid URL");
        match window.cookies_for_url(url) {
            Ok(cookies) => {
                let has = |name: &str| cookies.iter().any(|cookie| cookie.name() == name);
                let api = ["SAPISID", "__Secure-1PAPISID", "__Secure-3PAPISID"]
                    .iter()
                    .any(|name| has(name));
                println!(
                    "youtube spike: {} cookies, LOGIN_INFO {}, SAPISID family {}",
                    cookies.len(),
                    has("LOGIN_INFO"),
                    api
                );
            }
            Err(error) => println!("youtube spike: reading cookies failed: {error}"),
        }
    });
}

/// Sets the tracking prevention level of the whole profile.
fn set_tracking(window: &WebviewWindow, level: &str) -> tauri::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
        COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BASIC, COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
        COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT, ICoreWebView2_13, ICoreWebView2Profile3,
    };
    use windows::core::Interface;

    let level = match level {
        "none" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
        "basic" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BASIC,
        "balanced" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
        "strict" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
        other => {
            eprintln!("youtube spike: unknown tracking level {other}");
            return Ok(());
        }
    };
    window.with_webview(move |webview| {
        // SAFETY: WebView2 calls on the thread that owns the controller, which `with_webview` runs on.
        let result = unsafe {
            webview
                .controller()
                .CoreWebView2()
                .and_then(|core| core.cast::<ICoreWebView2_13>())
                .and_then(|core| core.Profile())
                .and_then(|profile| profile.cast::<ICoreWebView2Profile3>())
                .and_then(|profile| profile.SetPreferredTrackingPreventionLevel(level))
        };
        println!("youtube spike: tracking prevention set: {result:?}");
    })
}

/// Prints how many channels the account switcher lists, which one is selected, and whether each
/// has the tokens Fermata needs, never names or IDs. Switches the window to `channel` once.
fn report_channels(window: WebviewWindow, channel: Option<usize>) {
    use std::sync::atomic::{AtomicBool, Ordering};

    use fermata_core::youtube::account::{Cookie, Jar, Verdict, channels, check};
    use fermata_core::youtube::catalog::Http;

    static SWITCHED: AtomicBool = AtomicBool::new(false);
    thread::spawn(move || {
        let url = Url::parse("https://www.youtube.com/").expect("valid URL");
        let Ok(cookies) = window.cookies_for_url(url) else {
            return;
        };
        let jar = Jar::new(cookies.iter().map(|cookie| Cookie {
            domain: cookie.domain().unwrap_or_default().to_owned(),
            subdomains: cookie.domain() == Some("youtube.com"),
            path: cookie.path().unwrap_or("/").to_owned(),
            secure: cookie.secure().unwrap_or_default(),
            http_only: cookie.http_only().unwrap_or_default(),
            expires: 0,
            name: cookie.name().to_owned(),
            value: cookie.value().to_owned(),
        }));
        let http = Http::default();
        let Some(list) = channels(&jar, None, &http) else {
            println!("youtube spike: accounts_list returned no channels");
            return;
        };
        for (index, found) in list.iter().enumerate() {
            let as_channel = check(&jar, found.page_id.as_deref(), &http);
            println!(
                "youtube spike: channel {index}: selected {}, page id {}, data sync id {} (two parts {}), switch path {}, check as it {:?}",
                found.selected,
                found.page_id.is_some(),
                found.data_sync_id.is_some(),
                found
                    .data_sync_id
                    .as_deref()
                    .is_some_and(|id| id.contains("||") && !id.ends_with("||")),
                found.switch_path.is_some(),
                as_channel == Verdict::SignedIn,
            );
        }
        if let Some(index) = channel
            && !SWITCHED.swap(true, Ordering::Relaxed)
            && let Some(path) = list.get(index).and_then(|found| found.switch_path.clone())
            && let Ok(target) =
                Url::parse("https://www.youtube.com/").and_then(|base| base.join(&path))
        {
            println!(
                "youtube spike: switching to channel {index} through {}",
                target.path()
            );
            let _ = window.navigate(target);
        }
    });
}
