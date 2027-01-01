---
name: verify-fermata
description: Drive the real Fermata desktop app on a disposable Archive and capture proof. Use to verify a change to its screens, playback, import, search or Archive files in the running app, beyond tests and the fixture preview.
---

# Verify Fermata

Fermata is a Tauri 2 desktop app for Windows. Its window is a WebView2 page, driven here with the repo's `playwright-cli` over a debug port. [`scripts/app.mjs`](scripts/app.mjs) starts a debug build on an empty Archive with two sample videos, and stops it again.

Never drive the installed Fermata or a release build. A release build ignores `FERMATA_ARCHIVE` and opens the person's real Archive. For how a screen looks on fixtures, `mise run dev:ui` is faster.

Run everything from the repo root. Define `app` in each shell call and name your run, in Bash:

```sh
app() { node .agents/skills/verify-fermata/scripts/app.mjs "$@"; }; RUN=import-1
```

or in PowerShell:

```powershell
function app { node .agents/skills/verify-fermata/scripts/app.mjs @args }; $RUN = "import-1"
```

## Launch

- Once per checkout: `mise run setup` and `npm ci --prefix .agents --ignore-scripts`.
- After every source change: `app build`. It takes about a minute after a first build.
- `app launch $RUN`. It writes the sample media, starts the app without network, attaches `playwright-cli` as session `$RUN`, and ends with the doctor's report. It is ready when every check says `ok`.

The Archive starts empty. Follow [Import files](features/import-files.md) to fill it. Each run has its own port, Archive, Workspace, WebView profile and downloads under `<dev cache>/verify/<run>`, so runs can go side by side. `<dev cache>` is `fm` in `FERMATA_DEV_HOME` or `%LOCALAPPDATA%`.

Without network the app downloads no models and sends YouTube nothing. It has no yt-dlp then, so saving from YouTube fails. `app launch $RUN --online` allows it. It starts downloads of the song database and the singing detector, about 111 MB, so use it only for a change that needs YouTube, and read public pages only. Signing in needs the person.

## Doctor

`app doctor $RUN` changes nothing. It checks that the process is the one this run started, its window and page answer, its Archive is the disposable one, and the build is newer than every source file. Run it first whenever something looks off. On a `FAIL`, stop the run and launch again.

## Drive

- `app ui $RUN <command>` runs any `playwright-cli` command on the window, such as `snapshot`, `click`, `fill` or `press`. The [playwright-cli skill](../playwright-cli/SKILL.md) lists them.
- Target by role and Korean name: `app ui $RUN click "getByRole('button', { name: '채널 추가' })"`. Refs such as `e15` change between snapshots.
- The sidebar's links are in `getByRole('navigation', { name: '주 메뉴' })`, and a screen is in `getByRole('main')`. Scope to one of them when a name appears in both.
- `app see $RUN "<text>"` waits until the snapshot has the text, and `app gone $RUN "<text>"` until it does not. Both exit 1 after 15 seconds, or after 60 if the page hangs. Use them after every action instead of a sleep.
- `app pick $RUN [path...]` answers the next import file dialogs, which belong to Windows, with those paths or the sample media.
- A failed action exits 1. Do not go on after one.

Never choose `기본 플레이어로 열기`, `폴더 열기` or `YouTube에서 열기`. They open other programs on the person's desktop. Never take a screenshot with the player's `스크린샷` button, which saves into the person's real Pictures folder and replaces their clipboard.

Start from the [feature map](features/README.md). It has the exact steps and end state of each mapped feature.

## Evidence

`app prove $RUN <name>` saves the snapshot with the Archive's file list as `<name>.txt` and the window as `<name>.png` in the run's `proof` folder. The app's own output is in `app.log` there.

- Reach the state as a person would, through the controls. Do not call Tauri commands or edit the Archive or Workspace yourself. The file dialog is the only thing `app pick` replaces.
- Prove before and after each action, not only the final screen.
- Check what the screen says against the files. `app files $RUN [text]` lists the Archive's files.
- Read the page's errors at the end with `app ui $RUN console error`.
- Look at the screenshots you report.

## Cleanup

`app stop $RUN` stops only the process this run started and deletes its Archive, Workspace, profile and media. The `proof` folder stays. A run name can be used again once you delete that folder. Stop every run you launched, also after a failed launch, and never one you did not.
