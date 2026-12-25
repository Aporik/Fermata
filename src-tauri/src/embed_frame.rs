//! Screenshots of the public embed. The page cannot draw another site's frame, so a fixed script
//! inside that frame draws its video when the page asks.

/// Answers `{ fermata: "frame", id }` from the page around the embed with the PNG of the frame
/// that shows, or `null` without one.
const FRAME: &str = r#"(() => {
    if (location.origin !== 'https://www.youtube-nocookie.com' || window.parent === window) return;
    window.addEventListener('message', (event) => {
        if (event.source !== window.parent || event.data?.fermata !== 'frame') return;
        const { id } = event.data;
        const reply = (png) =>
            event.source.postMessage({ fermata: 'frame', id, png }, event.origin);
        const video = document.querySelector('#movie_player video');
        if (!(video?.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA)) return reply(null);
        const canvas = document.createElement('canvas');
        canvas.width = video.videoWidth;
        canvas.height = video.videoHeight;
        canvas.getContext('2d').drawImage(video, 0, 0);
        canvas.toBlob(reply, 'image/png');
    });
})();"#;

/// Puts the script in every frame, before the frame's own scripts run.
#[cfg(not(test))]
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("embed-frame")
        .js_init_script_on_all_frames(FRAME)
        .build()
}

#[cfg(test)]
mod tests {
    use super::FRAME;

    #[test]
    fn only_the_page_around_the_embed_gets_its_frame() {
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
                    toBlob(done, type) {{ done(`${{type}} ${{this.width}}x${{this.height}}`); }},
                }}),
            }};
            const load = (origin, parent) => {{
                listeners.length = 0;
                globalThis.location = {{ origin }};
                globalThis.window = {{ addEventListener: (_, listen) => listeners.push(listen) }};
                window.parent = parent ?? window;
                {FRAME}
            }};
            load('https://www.youtube.com', page);
            load('https://www.youtube-nocookie.com');
            assert.equal(listeners.length, 0);

            load('https://www.youtube-nocookie.com', page);
            const origin = 'http://tauri.localhost';
            const ask = (source, data) => listeners[0]({{ source, origin, data }});
            ask({{}}, {{ fermata: 'frame', id: 1 }});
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
