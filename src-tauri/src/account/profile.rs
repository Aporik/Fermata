//! The `youtube` WebView2 profile, the only long-term holder of a signed-in YouTube session.
//! The app's own pages never use it.

use std::collections::HashSet;
use std::sync::LazyLock;

use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Url, WebviewUrl, WebviewWindowBuilder, Wry};

/// tauri names the WebView2 profile after this identifier in hex, so the profile lives in
/// `EBWebView/WV2Profile_796f7574756265000000000000000000` inside the WebView2 data folder.
#[cfg_attr(test, expect(dead_code, reason = "only the app opens windows"))]
pub const PROFILE: [u8; 16] = *b"youtube\0\0\0\0\0\0\0\0\0";

/// The page that YouTube's own Sign in button opens.
pub const SIGN_IN: &str = "https://accounts.google.com/ServiceLogin?service=youtube&passive=true&continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3D%252F";

/// Google's published search domains (`https://www.google.com/supported_domains`, 2026-12-17).
/// Signing in ends with a redirect through `accounts.google.<domain>` for the person's country.
static GOOGLE_DOMAINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    include_str!("google-domains.txt")
        .lines()
        .filter_map(|line| line.strip_prefix(".google."))
        .collect()
});

/// Starts a window on the profile that opens only https Google and YouTube pages. It never opens
/// new windows, downloads files, or shows devtools, and has no IPC.
#[cfg_attr(test, expect(dead_code, reason = "only the app opens windows"))]
pub fn window<'a>(
    app: &'a AppHandle,
    label: &str,
    url: Url,
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
        .profile_identifier(PROFILE)
        .devtools(false)
        .on_navigation(allowed)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
}

/// Opens Google's sign-in page for YouTube.
#[cfg_attr(test, expect(dead_code, reason = "only the app opens windows"))]
pub fn sign_in_window<'a>(
    app: &'a AppHandle,
    label: &str,
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    window(app, label, Url::parse(SIGN_IN).expect("valid sign-in URL"))
        .title("Sign in to YouTube")
        .inner_size(480.0, 720.0)
        .min_inner_size(400.0, 560.0)
}

/// Whether a window on the profile may navigate to `url`.
pub fn allowed(url: &Url) -> bool {
    if url.as_str() == "about:blank" {
        return true;
    }
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let within = |domain: &str| {
        host == domain
            || host
                .strip_suffix(domain)
                .is_some_and(|sub| sub.ends_with('.'))
    };
    within("youtube.com")
        || within("google.com")
        || host
            .strip_prefix("accounts.google.")
            .is_some_and(|domain| GOOGLE_DOMAINS.contains(domain))
}

/// Whether `url` is a YouTube page, where signing in ends.
#[cfg_attr(test, expect(dead_code, reason = "only the app opens windows"))]
pub fn is_youtube(url: &Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host == "youtube.com" || host.ends_with(".youtube.com"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_google_and_youtube_hosts_open() {
        let opens = |url: &str| allowed(&Url::parse(url).unwrap());
        for url in [
            SIGN_IN,
            "https://www.youtube.com/",
            "https://m.youtube.com/",
            "https://youtube.com/",
            "https://consent.youtube.com/m",
            "https://accounts.youtube.com/accounts/SetSID",
            "https://myaccount.google.com/",
            "https://accounts.google.co.kr/accounts/SetSID",
            "https://accounts.google.com.au/accounts/SetSID",
            "about:blank",
        ] {
            assert!(opens(url), "{url}");
        }
        for url in [
            "http://www.youtube.com/",
            "https://www.youtube.com:8443/",
            "https://user@www.youtube.com/",
            "https://evilyoutube.com/",
            "https://youtube.com.evil.example/",
            "https://accounts.google.evil.example/",
            "https://accounts.google.com.evil/",
            "https://x.accounts.google.co.kr/",
            "https://google.co.kr/",
            "https://www.googleusercontent.com/",
            "http://tauri.localhost/",
            "file:///C:/Windows/",
            "javascript:alert(1)",
        ] {
            assert!(!opens(url), "{url}");
        }
    }

    #[test]
    fn the_domain_list_holds_every_published_domain() {
        assert_eq!(GOOGLE_DOMAINS.len(), 187);
        assert!(GOOGLE_DOMAINS.contains("com"));
        assert!(GOOGLE_DOMAINS.contains("co.kr"));
    }
}
