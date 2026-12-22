# Fermata verification map

This is the maintained source for verifying what a person can do in Fermata. Read it before driving the app, then follow the feature's file.

## Baseline preconditions

- `app launch $RUN` ended with every check `ok`. See [the skill](../SKILL.md) for `app` and `$RUN`.
- Every file except [Import files](./import-files.md) starts from a library filled by its steps. It holds the channel `검증 채널` with two 1-minute videos, `검증 노래 방송` and `검증 잡담 방송`, each with a Korean subtitle line from 0:10 to 0:20.
- The files can run in any order in one run, because each leaves both videos saved.

## Driving conventions

- Treat every command as literal.
- Follow each action with the `see`, `gone` or `files` that its bullet names.
- Take entry points through the controls. An address such as `#records` is not a user path.

## Proof and skip reporting

- Name proof after the feature and state, such as `import-review`.
- Prove a change with both the screen and the Archive's files.
- Report a path you could not reach with the command you tried and what was missing. Never report it as verified through another path.

## Feature entry contract

Each file has an H1 title, one paragraph on what the person sees, and four H2 sections in this order: `Sub-features`, `How to get to it (user POV)`, `Driving it with app.mjs`, and `Gotchas`. Leave implementation details out.

## Features

- [Import files](./import-files.md): settings, folder and file pickers, review, result.
- [Watch a saved video](./watch.md): play, seek, captions, timeline, shortcuts.
- [Search](./search.md): titles and spoken words, opening a hit, no result.
- [Notes, tags and playlists](./organize.md): writing, saving and finding them again.
- [Delete and restore](./delete-restore.md): trash, undo, restore.

## Not mapped yet

- What needs YouTube: adding a channel, saving, recording, posts, online playback, the account.
- What needs a downloaded model: transcripts, summaries, translation, singing detection.
- First run and choosing an Archive, which only a release build shows.
- Multiview, Shorts, clips, insights, songs, and the tray and quit confirmation.
