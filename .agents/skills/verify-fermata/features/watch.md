# Watch a saved video

A person opens a saved video, which plays at once, and moves through it with the keyboard or a time in the description. Saved subtitles show over the picture.

## Sub-features

- `watch-play` plays the saved file with picture and sound.
- `watch-pause` stops and continues.
- `watch-seek` moves with a key and from a time in the description.
- `watch-captions` shows the saved subtitles over the picture.
- `watch-recognition` makes captions on this PC for a video without any.
- `watch-panel` switches the side panel between playlist and notes.

## How to get to it (user POV)

- Choose a video's title in its channel, on `홈`, in a playlist or in search results.
- In the player use the buttons, or the keys that `?` lists.

## Driving it with app.mjs

Preconditions:

- The library is filled by [Import files](./import-files.md).

- **Open.** `app ui $RUN click "getByRole('navigation', { name: '주 메뉴' }).getByRole('link', { name: '검증 채널' })"`, then `app ui $RUN click "getByRole('main').getByRole('link', { name: '검증 노래 방송' })"`. `app see $RUN "일시정지"` finds the button, which means it plays.
- **Pause.** `app ui $RUN press k`. `app gone $RUN "일시정지"` passes.
- **Skip ahead.** `app ui $RUN press l` moves 10 seconds on, into the subtitle. `app see $RUN "text: 0:1"` finds the player's time.
- **Turn on captions.** `app ui $RUN click "getByRole('region', { name: '플레이어' }).getByRole('button', { name: '설정', exact: true })"`, then `app ui $RUN click "getByRole('dialog', { name: '설정' }).getByRole('button', { name: '자막' })"`, `app ui $RUN click "getByRole('radio', { name: '원문', exact: true })"` and `app ui $RUN press Escape`. `app prove $RUN watch-captions` shows `고래가 노래해요` over the picture.
- **Go to a time in the description.** `app ui $RUN click "getByRole('button', { name: '0:30로 이동' })"`. `app see $RUN "text: 0:30"` finds the player's time.
- **Read the player.** `app ui $RUN eval "() => { const v = document.querySelector('video'); return { at: v.currentTime, length: v.duration, width: v.videoWidth, error: v.error } }"` gives about 30, about 60, 640 and null.
- **Proof.** `app prove $RUN watch-seek`.

## Captions made on this PC

They need a saved video with Japanese speech and no usable subtitle, and the 605 MB speech model, so launch with `--online`.

- **Install the model.** `설정`, then `도구`. The row `음성 인식 모델` has one button: `다운로드`, `다운로드 취소` in a ring of progress, then `삭제`. Nothing else starts the download. Without the model, the `자막` page says `음성 인식 모델이 설치되어 있지 않아요`, and `음성 인식 설정 열기` leads to the row.
- **Ask.** In the player open `설정`, then `자막`, whose value is `없음` until a caption is there. `이 PC에서 자막 만들기` turns captions on and starts at the second that plays.
- **While it works** the page shows `자막 준비 중`, then `자막 만드는 중 · N%`, with `자막 만들기 멈추기` below. The first line shows over the picture within seconds, and `이 PC에서 만든 자막` stands under the languages.
- **After it** the status and the button are gone, and the captions stay. A video without speech says `말소리를 찾지 못했어요`. After a stop the button is `자막 이어서 만들기`.
- Work runs only while the video shows with captions on. It ends when you leave Watch, and goes on when you return.

## Gotchas

- A video plays as soon as it opens. While it plays, its time changes between commands, so pause before you check a position.
- The keys work only while no text box has the focus.
- Captions follow the spoken language in the video's details, Japanese when none is given. A subtitle in another language then never shows over the picture.
- The sample videos hold a test pattern and a tone, so no singing and no speech is found in them.
