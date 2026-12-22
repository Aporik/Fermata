# Watch a saved video

A person opens a saved video, which plays at once, and moves through it with the keyboard, the timeline, or a time in the description. Saved subtitles show over the picture.

## Sub-features

- `watch-play` plays the saved file with picture and sound.
- `watch-pause` stops and continues.
- `watch-seek` moves from a timeline row and from a time in the description.
- `watch-captions` shows the saved subtitles over the picture.
- `watch-panel` switches the side panel between timeline, playlist and notes.

## How to get to it (user POV)

- Choose a video's title in its channel, on `홈`, in a playlist or in search results.
- In the player use the buttons, or the keys that `?` lists.

## Driving it with app.mjs

Preconditions:

- The library is filled by [Import files](./import-files.md).

- **Open.** `app ui $RUN click "getByRole('navigation', { name: '주 메뉴' }).getByRole('link', { name: '검증 채널' })"`, then `app ui $RUN click "getByRole('main').getByRole('link', { name: '검증 노래 방송' })"`. `app see $RUN "일시정지"` finds the button, which means it plays.
- **Pause.** `app ui $RUN press k`. `app gone $RUN "일시정지"` passes.
- **Go to a timeline row.** `app ui $RUN click "getByRole('button', { name: '0:10 – 0:20 고래가 노래해요' })"`. `app see $RUN "text: 0:10"` finds the player's time.
- **Turn on captions.** `app ui $RUN click "getByRole('region', { name: '플레이어' }).getByRole('button', { name: '자막', exact: true })"`, then `app ui $RUN click "getByRole('radio', { name: '원문', exact: true })"` and `app ui $RUN press Escape`. `app prove $RUN watch-captions` shows `고래가 노래해요` over the picture.
- **Go to a time in the description.** `app ui $RUN click "getByRole('button', { name: '0:30로 이동' })"`. `app see $RUN "text: 0:30"` finds the player's time.
- **Read the player.** `app ui $RUN eval "() => { const v = document.querySelector('video'); return { at: v.currentTime, length: v.duration, width: v.videoWidth, error: v.error } }"` gives about 30, about 60, 640 and null.
- **Proof.** `app prove $RUN watch-seek`.

## Gotchas

- A video plays as soon as it opens. While it plays, its time changes between commands, so pause before you check a position.
- The keys work only while no text box has the focus.
- Captions follow the spoken language in the video's details, Japanese when none is given. A subtitle in another language then stays in the timeline only.
- The sample videos hold a test pattern and a tone, so no singing or speech is found in them.
