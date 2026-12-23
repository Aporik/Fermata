# Delete and restore

A person deletes a saved video. Its file goes to the trash for 7 days, while its title, notes and chat stay. They can undo it at once or restore it later in settings.

## Sub-features

- `delete-ask` says what goes and what stays before anything happens.
- `delete-undo` brings the file back from the notice.
- `delete-restore` brings the file back from the trash in settings.

## How to get to it (user POV)

- Choose `삭제` in `영상 메뉴` under the player, or in the menu that a right click on a card or row opens.
- Restore in `설정`, under `휴지통`.

## Driving it with app.mjs

Preconditions:

- The library is filled by [Import files](./import-files.md), and `app files $RUN .mkv` lists 2 files under `channels`.

- **Open the video.** `app ui $RUN click "getByRole('navigation', { name: '주 메뉴' }).getByRole('link', { name: '검증 채널' })"`, then `app ui $RUN click "getByRole('main').getByRole('link', { name: '검증 잡담 방송' })"`. `app see $RUN "일시정지"` finds a playing video.
- **Ask.** `app ui $RUN click "getByRole('toolbar', { name: '영상 도구' }).getByRole('button', { name: '영상 메뉴' })"`, then `app ui $RUN click "getByRole('menuitem', { name: '삭제', exact: true })"`. `app see $RUN "영상을 삭제할까요?"` finds the question. `app prove $RUN delete-ask`.
- **Delete.** `app ui $RUN click "getByRole('alertdialog').getByRole('button', { name: '삭제' })"`. `app see $RUN "1개를 삭제했어요."` finds the notice, and `app files $RUN .mkv` lists one file under `trash` and one under `channels`.
- **Undo.** `app ui $RUN click "getByRole('button', { name: '되돌리기' })"`. `app gone $RUN "되돌리기"` passes once the notice closes, and `app files $RUN .mkv` lists 2 files under `channels`.
- **Delete again.** `app ui $RUN click "getByRole('toolbar', { name: '영상 도구' }).getByRole('button', { name: '영상 메뉴' })"`, `app ui $RUN click "getByRole('menuitem', { name: '삭제', exact: true })"`, then `app ui $RUN click "getByRole('alertdialog').getByRole('button', { name: '삭제' })"`. `app see $RUN "1개를 삭제했어요."` finds the notice.
- **Restore.** `app ui $RUN press Control+Comma`, then `app ui $RUN click "getByRole('tab', { name: '휴지통' })"`. `app see $RUN "직접 삭제했어요"` finds the trash entry. `app prove $RUN delete-trash`, then `app ui $RUN click "getByRole('button', { name: '복원' })"`. `app see $RUN "휴지통이 비어 있어요"` finds the empty trash.
- **Check the files.** `app files $RUN .mkv` lists 2 files under `channels`, with the same sizes as before.

## Gotchas

- The question's safe button has the focus, so Enter cancels.
- `다시 다운로드` in the same menu downloads from YouTube. Without network it fails.
- Once its file is gone, the video's page switches to the YouTube player, which stays blank without network. One 404 from `media.localhost` and warnings about `youtube-nocookie.com` in the console come from that.
