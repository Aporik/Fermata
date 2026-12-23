# Notes, tags and playlists

A person writes notes on a video, gives it tags and puts it in playlists of their own, and finds them again later. They are kept in the Archive.

## Sub-features

- `organize-note` saves a note and turns its times into links.
- `organize-tag` makes a tag and puts it on the video.
- `organize-playlist` makes a playlist with the video in it.
- `organize-find` shows the note in `내 기록` and the playlist under `재생목록`.

## How to get to it (user POV)

- On a video's page, use the `메모` tab beside it, `태그 편집` in its description, and `재생목록에 저장` under it.
- Choose `내 기록` or `재생목록` in the sidebar.

## Driving it with app.mjs

Preconditions:

- The library is filled by [Import files](./import-files.md). `app files $RUN user.json` prints `no files`, unless this file ran before in the same run.

- **Open the video.** `app ui $RUN click "getByRole('navigation', { name: '주 메뉴' }).getByRole('link', { name: '검증 채널' })"`, then `app ui $RUN click "getByRole('main').getByRole('link', { name: '검증 노래 방송' })"`. `app see $RUN "일시정지"`, then `app ui $RUN press k`.
- **Write a note.** `app ui $RUN click "getByRole('tab', { name: '메모' })"`, `app ui $RUN fill "getByRole('textbox', { name: '메모' })" "0:20 고래 소리 확인"`, then `app ui $RUN press Escape`. `app see $RUN "0:20로 이동"` finds the time in the saved note.
- **Follow its time.** `app ui $RUN click "getByRole('tabpanel', { name: '메모' }).getByRole('button', { name: /0:20/ })"`. `app see $RUN "text: 0:20"` finds the player's time.
- **Make a tag.** `app ui $RUN click "getByRole('button', { name: '태그 편집' })"`, `app ui $RUN fill "getByRole('textbox', { name: '새 태그' })" "검증 태그"`, `app ui $RUN press Enter`, then `app ui $RUN press Escape`. `app see $RUN "태그 편집: 검증 태그"` finds the tag on the button.
- **Make a playlist.** `app ui $RUN click "getByRole('button', { name: '재생목록에 저장' })"`, `app ui $RUN click "getByRole('button', { name: '새 재생목록' })"`, `app ui $RUN fill "getByRole('textbox', { name: '새 재생목록' })" "검증 목록"`, then `app ui $RUN press Enter`. `app see $RUN "검증 목록\" [checked]"` finds it checked. `app ui $RUN press Escape`.
- **Check the files.** `app files $RUN user.json` lists 1 file in the video's folder, and `app files $RUN collections` lists 1.
- **Find the note.** `app ui $RUN click "getByRole('link', { name: '내 기록' })"`, then `app ui $RUN click "getByRole('main').getByRole('tab', { name: /메모/ })"`. `app see $RUN "고래 소리 확인"` finds it. `app prove $RUN organize-records`.
- **Open the playlist.** `app ui $RUN click "getByRole('navigation', { name: '주 메뉴' }).getByRole('link', { name: '재생목록' })"`, then `app ui $RUN click "getByRole('main').getByRole('link', { name: '검증 목록' })"`. `app see $RUN "검증 노래 방송"` finds the video. `app prove $RUN organize-playlist`.

## Gotchas

- A note is saved when its box loses the focus. Escape does that.
- Clicking the note's text starts writing again. Click the time itself to seek.
