# Import files

A person picks a folder or files, reviews what Fermata found, and saves it into the Archive under its channel. The originals stay as they were.

## Sub-features

- `import-open` opens the import screen from settings.
- `import-review` groups files by channel and counts what will be saved.
- `import-save` copies each video with its subtitles, thumbnail and details.
- `import-again` recognizes files the Archive already has.

## How to get to it (user POV)

- Choose `설정` in the sidebar, then `일반`, then `가져오기` beside `파일 가져오기`.
- On the import screen, choose `폴더 선택` or `파일 선택`.

## Driving it with app.mjs

Preconditions:

- The Archive is empty. `app files $RUN .mkv` prints `no files`.

- **Open.** `app ui $RUN click "getByRole('button', { name: '설정' })"`, which opens `다운로드 도구` because an offline run has no yt-dlp. `app ui $RUN click "getByRole('tab', { name: '일반' })"`, then `app ui $RUN click "getByRole('button', { name: '가져오기', exact: true })"`. `app see $RUN "동영상과 오디오 가져오기"` finds the heading.
- **Pick the folder.** `app pick $RUN`, then `app ui $RUN click "getByRole('button', { name: '폴더 선택' })"`. `app see $RUN "2개 가져오기"` finds the button with the count.
- **Prove the review.** `app prove $RUN import-review`. Both videos stand under `검증 채널` with 3 related files each.
- **Save.** `app ui $RUN click "getByRole('button', { name: '2개 가져오기' })"`. `app see $RUN "저장 완료 2"` finds the result.
- **Check the files.** `app files $RUN .mkv` lists 2 files under `channels\검증 채널\videos\`, each in a folder of its own name. `app files $RUN subtitles.ko.vtt` lists 2.
- **Import again.** `app ui $RUN click "getByRole('button', { name: '다른 파일 가져오기' })"`, then `app ui $RUN click "getByRole('button', { name: '폴더 선택' })"`. `app see $RUN "건너뜀 2"` finds the count, and `app files $RUN .mkv` still lists 2.
- **Open the channel.** `app ui $RUN click "getByRole('navigation', { name: '주 메뉴' }).getByRole('link', { name: '검증 채널' })"`. `app see $RUN "저장 2개"` finds the count.
- **Prove the result.** `app prove $RUN import-channel`.

## Gotchas

- Without `app pick` first, the button opens a real Windows dialog that blocks the app until a person closes it.
- `app pick` answers every later dialog too, until `app ui $RUN unroute`.
- The channel page offers `채널 등록`, because importing does not register it for monitoring.
