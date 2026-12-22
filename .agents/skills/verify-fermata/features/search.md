# Search

A person searches all saved titles, channels, songs and spoken words from the box at the top, and opens a hit where it was said.

## Sub-features

- `search-title` finds videos by title.
- `search-spoken` finds a word in subtitles and opens the video at its line.
- `search-none` says that nothing was found.
- `search-clear` empties the box.

## How to get to it (user POV)

- Choose the box at the top of the window, type, and press Enter.
- Press Ctrl+K anywhere to move to the box.

## Driving it with app.mjs

Preconditions:

- The library is filled by [Import files](./import-files.md).

- **Focus from the keyboard.** `app ui $RUN press Control+k`. `app see $RUN "검색\" [active]"` finds the focused box.
- **Search a title.** `app ui $RUN fill "getByRole('textbox', { name: '제목·채널·노래·스크립트 검색' })" "잡담"`, then `app ui $RUN press Enter`. `app see $RUN "“잡담” 검색 결과"` finds the heading and `app see $RUN "영상1"` the count.
- **Search a spoken word.** `app ui $RUN fill "getByRole('textbox', { name: '제목·채널·노래·스크립트 검색' })" "버섯"`, then `app ui $RUN press Enter`. `app see $RUN "스크립트1"` finds the count. `app prove $RUN search-spoken`.
- **Open the hit.** `app ui $RUN click "getByRole('main').getByRole('link', { name: /버섯/ })"`. `app see $RUN "일시정지"` finds a playing video, and `app ui $RUN eval "() => document.querySelector('video').currentTime"` gives 10 or a little more.
- **Search for nothing.** `app ui $RUN fill "getByRole('textbox', { name: '제목·채널·노래·스크립트 검색' })" "없는말"`, then `app ui $RUN press Enter`. `app see $RUN "찾은 결과가 없어요"` finds the empty state. `app prove $RUN search-none`.
- **Clear.** `app ui $RUN click "getByRole('button', { name: '제목·채널·노래·스크립트 검색 지우기' })"`. `app gone $RUN "없는말"` passes.

## Gotchas

- The screen opens on the first kind with a result, so a spoken word shows `스크립트` and not `영상`.
- The counts stand right after the names without a space, such as `영상1`.
