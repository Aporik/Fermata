//! Screenshots of YouTube's player. The app's page cannot draw the public embed, which is another
//! site's frame, so a fixed script inside the embed draws its video when the page asks.

/// In a page with YouTube's player, the frame that shows as the data URL of a PNG at the source's
/// size, or `null` without one. `toBlob` waits for idle time, which a paused embed can lack for
/// seconds.
pub const FRAME: &str = "(() => { \
    const video = document.querySelector('#movie_player video'); \
    if (!(video?.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA)) return null; \
    const canvas = document.createElement('canvas'); \
    canvas.width = video.videoWidth; \
    canvas.height = video.videoHeight; \
    canvas.getContext('2d').drawImage(video, 0, 0); \
    return canvas.toDataURL('image/png'); })()";

/// Where the app's own page loads, which no window of the `youtube` profile can open.
const APP_ORIGIN: &str = "http://tauri.localhost";

/// Answers `{ fermata: "frame", id }` from the app's page around the embed with `FRAME` as `png`.
fn script() -> String {
    format!(
        "(() => {{ \
         if (location.origin !== 'https://www.youtube-nocookie.com' || window.parent === window \
             || window.parent !== window.top) return; \
         window.addEventListener('message', (event) => {{ \
             if (event.source !== window.parent || event.origin !== '{APP_ORIGIN}' \
                 || event.data?.fermata !== 'frame') return; \
             const reply = {{ fermata: 'frame', id: event.data.id, png: {FRAME} }}; \
             event.source.postMessage(reply, event.origin); \
         }}); }})();"
    )
}

/// Puts the script in every frame, before the frame's own scripts run.
#[cfg(not(test))]
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("embed-frame")
        .js_init_script_on_all_frames(script())
        .build()
}

#[cfg(test)]
mod tests {
    use super::script;

    #[test]
    fn only_the_page_around_the_embed_gets_its_frame() {
        let script = script();
        let test = format!(
            r#"
            const assert = require('node:assert/strict');
            const heard = [];
            const page = {{ postMessage: (message, origin) => heard.push([message, origin]) }};
            const listeners = [];
            globalThis.HTMLMediaElement = {{ HAVE_CURRENT_DATA: 2 }};
            const video = {{ readyState: 4, videoWidth: 1920, videoHeight: 1080 }};
            globalThis.document = {{
                querySelector: () => video,
                createElement: () => ({{
                    getContext: () => ({{ drawImage: () => {{}} }}),
                    toDataURL(type) {{ return `${{type}} ${{this.width}}x${{this.height}}`; }},
                }}),
            }};
            const load = (origin, parent, top) => {{
                listeners.length = 0;
                globalThis.location = {{ origin }};
                globalThis.window = {{ addEventListener: (_, listen) => listeners.push(listen) }};
                window.parent = parent ?? window;
                window.top = top ?? window.parent;
                {script}
            }};
            load('https://www.youtube.com', page);
            load('https://www.youtube-nocookie.com');
            load('https://www.youtube-nocookie.com', page, {{}});
            assert.equal(listeners.length, 0);

            load('https://www.youtube-nocookie.com', page);
            const origin = 'http://tauri.localhost';
            const ask = (source, data, from = origin) => listeners[0]({{ source, origin: from, data }});
            ask({{}}, {{ fermata: 'frame', id: 1 }});
            ask(page, {{ fermata: 'frame', id: 1 }}, 'https://www.youtube.com');
            ask(page, '{{"event":"listening"}}');
            assert.deepEqual(heard, []);
            ask(page, {{ fermata: 'frame', id: 2 }});
            video.readyState = 1;
            ask(page, {{ fermata: 'frame', id: 3 }});
            assert.deepEqual(heard, [
                [{{ fermata: 'frame', id: 2, png: 'image/png 1920x1080' }}, origin],
                [{{ fermata: 'frame', id: 3, png: null }}, origin],
            ]);
            "#
        );
        let status = std::process::Command::new("node")
            .args(["--eval", &test])
            .status()
            .unwrap();
        assert!(status.success());
    }
}
