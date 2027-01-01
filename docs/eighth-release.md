# R8 delivery checklist

Draft. Watch with original captions, follow one broadcast through its songs, then move between broadcasts or return to a saved moment. The [feature map](roadmap.md) holds the product decisions. Deliver P47 and P56 first, then P59, P60 and P61. P60 and P61 ship together so the playlist never adds a fifth tab in a release. P51 is the runtime of R9 and R10. R9 adds Korean captions alongside chat translation.

Follow the [design rules](design.md). Use synthetic material in the repo. Run listening checks only on permitted material in a disposable Archive and Workspace. Report aggregates only. Keep every check that protects Archive data.

## Caption files

Publisher `subtitles` and YouTube `automatic_captions` attachments stay as served and parse on read from srv3, WebVTT, SubRip, ASS and LRC into rows in time order, leaving out a cue that does not parse. An LRC line lasts until the next one, at most 10 seconds. Automatic captions roll, so each of their cues ends by the next one's start, and outside srv3, which lists each line once, a cue drops the lines that repeat the end of the cue before. Their times count the YouTube video's own seconds and place through R6's remote VOD rule. On an item with saved media that Fermata never downloaded, with no download record and no `vod` or `download` version, they count the item's clock. Without saved media they count only the online video's seconds.

The Workspace caches the cues of each caption file for channel memory, by a stamp of the files' names, kinds, sizes and modification times, so a scan never reads caption bytes. An item with an unreadable caption file has no cached cues until a scan reads it.

## P47 · Captions

Waits for nothing. Owns `crates/fermata-core/src/youtube/download/` and caption parsing in new `crates/fermata-core/src/captions/`. Review with `thermos`.

- [x] Fetch the original-language automatic track (`<lang>-orig` in yt-dlp) in its own `--skip-download` run from the save's info.json, never a translation or `live_chat`. Test a video whose publisher and automatic tracks share a language, a video without automatic captions, an empty file and a 429 between the two runs.
- [x] Parse every caption format into time-ordered rows. Collapse rolling repeats in automatic captions. Test overlapping cues, styling tags, a bad cue and placement through a cut VOD.

## P51 · Local runtime

Waits for nothing. Owns the sidecar pins, installer, notices and new `src-tauri/src/language/`. Run `interrogate` on the process boundary first and `thermos` on the diff.

- [x] Use the official llama.cpp Windows x64 Vulkan build. Pin [`b13368`](https://github.com/ggml-org/llama.cpp/releases/tag/b13368) and the [asset and file hashes](../tools/dev/llama.mjs). Ship the executable and required DLLs with the app. Include the MIT license and bundled notices through `mise run notices:sidecars`.
- [x] Install the Visual C++ runtime DLLs that llama.cpp and ONNX Runtime import beside the executables under the **Language model** rule. Pin them with [hashes](../tools/dev/vcruntime.mjs), name their terms through `mise run notices:sidecars` and check that every bundled program's runtime imports are bundled.
- [x] Start one version-checked child with a local GGUF. Keep it across requests, validate replies and stop it on error, cancellation or quit. Test offline, a wrong version, malformed output, a crash, a hung child and cancellation during shader compilation.
- [x] Use Vulkan first. Without a device, start on CPU. After a GPU failure continue on the CPU. Cancellation never triggers that fallback. Test a CPU-only machine and a GPU failure between requests.

## P56 · Original captions

Waits for P47. Owns `crates/fermata-core/src/captions/`, `src/player/player.tsx`, `src/player/online/` and `src/player/captions/`. One fresh agent reviews.

- [x] Resolve the track under **Captions**. Test a translated publisher track before the spoken one, an unknown language and automatic captions alone. Keep P47 downloads unchanged.
- [x] Add the CC popover and timed overlay, including fullscreen. Test seeking, gaps, overlapping cues, a cut VOD, playback on another version alone and the embed. Clear the old cue on a switch and disable CC when playback moves to the separate signed-in window. Ship `끄기 / 원문` first. R9 adds `한국어 / 원문+한국어`.

## P59 · One broadcast timeline

Waits for P56. Owns `src/player/player-screen.tsx`, `src/player/timeline/`, `src/player/setlists/` and `src/channels/channels-app.tsx`. One fresh agent reviews UI changes. Review changes to persistence or concurrent edits with `thermos`.

- [x] Replace `세트리스트` with `타임라인`. Test following, filtering without skipping playback, seeking and editing a repeated song. Keep source selection, refresh, correction, restore, song menus and extraction from P38-P40. Check a timeline with no songs. Keep `메모` mounted.

## P60 · Watch playlist

Waits for P59. Owns `src/player/`, `src/playlists/`, `src/organize/`, `src/channels/`, `src/library/`, `src/desktop/` and `crates/fermata-core/src/music/`. Review with `thermos`.

- [x] Carry the ordered context into Watch, including two consecutive entries with the same player URL. Keep the occurrence in memory. Switch by occurrence, highlight the playing item and advance through eligible ranges under **Watch playlist**. Test a repeated video, a removed entry, unavailable media, a failed online start and no eligible entries on repeat.
- [x] Check all three filters, shuffle then restore, repeat one and all, a direct open, leaving Watch and relaunch. Keep `/listen` independent. Verify a late load or edit from one item cannot change the next.

## P61 · My records

Waits for P60. Owns `src/organize/`, `src/player/clips/`, `src/player/player-screen.tsx`, `src/desktop/`, `src/channels/channels-app.tsx`, `src/ui/layout/`, `src-tauri/src/media/`, `src-tauri/src/user/` and `crates/fermata-core/src/index/`. Review with `thermos`.

- [x] Add `내 기록` in the left sidebar. Capture the clock and item with the frame before the asynchronous PNG save. Check two identically titled items, a screenshot name collision, a version playing alone, a missing PNG, a clip after promotion, multiple note links and a note without a time. Reopen a copied Archive in a fresh Workspace.
- [x] Move clip open, rename, export and confirmed deletion here before removing `클립`. Keep the player's mark and rename flow. Verify no action relies on the removed tab and at most four tabs remain.

## R8 acceptance

Run once before tagging R8 on a packaged build with a fresh profile and a disposable Archive.

- [ ] Check original CC priority. Jump from global search, edit song rows, switch broadcasts on repeat and shuffle, then revisit a screenshot, clip and timed note from `내 기록`. Check direct entry without a playlist. Review Watch, Downloads and `내 기록` with the user in light and dark.
