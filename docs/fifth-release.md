# R5 delivery checklist

Draft. Ship viewing and editing: play saved items in the app with their chat, make clips that outlive a media change, and organize items with notes, tags, favorites, and collections. The [feature map](roadmap.md) holds the intent and the product decisions. This plan orders the work and lists the checks. The [screen drafts](../src/preview/drafts/watch-page.tsx) already show the player, the watch page, notes, tags, and multiview.

Phases favor speed over finished intermediate states, as in earlier releases. Only R5 must meet the [roadmap evidence](roadmap.md), checked once in [R5 acceptance](#r5-acceptance). Keep every check that protects Archive data. Every Workspace schema change ships with its migration.

## User work in the Archive

The `Layout`, `Retention`, `Search`, and `Analysis` rows hold the decisions. Copying `user.json` and `collections/` with the Archive backs up all user work. Viewing history and resume positions stay in the Workspace. Fermata's LGPL ffmpeg has no x264, so an exact cut uses the Windows H.264 encoder.

## Playback

- **Player:** the WebView's own `<video>`. OshiArchive measured it playing H.264, VP9, and AV1 with AAC and Opus in MP4 and MKV, over 4 GB and 3 hours, with exact seeks. No player library is bundled.
- **Files:** a custom URI scheme serves a version by its ID with capped range replies. The page never sees a path.
- **Timestamps:** a file whose first timestamp is not 0, or a fragmented MP4, seeks to the wrong place. Saves, imports, and finalized recordings are checked, and one that fails is remuxed by stream copy before it joins its item. Files already saved are checked when first played, and a bad one plays in the external player.
- **Clock:** every item has one, as the `Playback` row describes: broadcast time on a live item, and on any other item the first representative's own time. A redownload the comparison places joins the clock. `Item::clock_map` converts between a version's seconds and the clock for clips, and the player, resume, and note links count seconds on the program built from the same maps.
- **Live items:** one bar of broadcast time, as the `Playback` row describes. Where the bar changes version, the player switches files. A `silence` excerpt plays its sound over the representative's picture.
- **Chat:** beside the video from `live_chat.json` or `live_chat.realtime.json`, mapped from broadcast time. It shows only when the item has chat.
- **Resume:** for items of 10 minutes or longer, in the item's clock, so a promotion keeps the position. An item is finished at 95% or within 2 minutes of its end.
- **Loudness:** measured once per version with ffmpeg's `ebur128` when first played. Playback turns loud files down to -16 LUFS and never turns a quiet one up. The slider shows the person's own volume.
- **Screenshot:** a PNG of the current frame at the source's size, saved to `Pictures\Fermata` and copied to the clipboard.
- **Multiview:** saved items only, each with its own sound. Adding or removing one never reloads the others.

## User work

- **Notes:** plain text. A time such as `12:34` is a link that seeks in the item's clock, so it survives a media change as a clip does.
- **Tags:** typed by the person. No automatic tags in R5.
- **Favorites and collections:** a favorite is a mark. A collection is an ordered list of item IDs with a name.
- **Search:** titles and channels as today, plus tags. Notes are searched only inside the item.

A clip stores its range, the version it was made on, and a name. When the representative changes, the range is mapped. Where the new representative lacks the range, the clip opens the version or excerpt that holds it. Clips need no settled item.

## P28 · Player

Waits for nothing. Owns `src-tauri/src/media/` and a new `src/player/`.

- [x] Serve saved versions by range, and play, seek, and control them in the app.
- [x] Check and remux files with bad timestamps at save, import, and finalize. Review with `thermos`.
- [x] Play a live item's combined bar, including excerpts.
- [x] Resume, loudness, and screenshots.
- [x] Check with generated files: 4 GB and larger, 3 hours, a start at 100 seconds, a fragmented MP4, a truncated MKV, and a bar that crosses a recording, a VOD, and an excerpt.

## P29 · User work records

Waits for nothing. Owns `crates/fermata-core/src/archive/` and the Workspace schema. Review with `thermos`.

- [x] Write, scan, and index `user.json` and `collections/`. An edit keeps the replaced record, with edits within 10 minutes of each other joined into one.
- [x] `mise run check:archive` covers a crash at each step of an edit.
- [x] [Align a redownloaded version](../crates/fermata-core/src/youtube/download/clock.rs) of an item to its clock, and keep the old map when the comparison is uncertain. `mise run check:archive` kills the save at each step.

## P30 · Chat beside the video

Waits for P28. Owns `src/player/chat/`.

- [x] Show chat that follows playback, jumps on a seek, and stops following while the person scrolls.
- [x] Open a 12-hour chat of 500,000 messages without reading it whole into the page. `mise run check:chat-scale` times it.

## P31 · Clips and export

Waits for P28 and P29. Owns a new `crates/fermata-core/src/clips/`.

- [x] Mark, name, reopen, and delete clips in the player.
- [x] Export by stream copy, exactly, or as sound alone, to a folder the person picks. Refuse a folder inside the Archive. A cancelled export leaves no file.
- [x] Check a clip across a promotion, a Studio cut, and a reconnect between two recording parts.
- [ ] Check a clip across a redownload, once P29 aligns a redownloaded version to its clock.

## P32 · Organizing

Waits for P29. Owns the notes, tags, favorites, and collections screens.

- [x] Edit notes and tags beside the player, and mark favorites from any card.
- [x] Create, fill, and reorder collections.

## P33 · Multiview

Waits for P28. Follows the [draft](../src/preview/drafts/multiview-page.tsx).

- [x] Play several items at once, with one or all of them sounding.

## R5 acceptance

Run once before tagging R5, on a packaged build with a fresh profile and a disposable Archive.

- [ ] Make a clip on a recording, let the VOD replace it, and reopen the clip at the same scene. Repeat on an uploaded video with a redownload that starts 2 seconds later.
- [ ] Copy the Archive to another root and open it in a fresh Workspace. Notes, tags, favorites, clips, and collections are there, and viewing history is not.
- [ ] Play a 4-hour broadcast with chat to its end, seeking across every version change.
- [ ] Review every R5 screen with the user.
