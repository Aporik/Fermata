# R1 delivery checklist

Ship a Windows app that saves a public YouTube video and a local file, searches offline, and restores both from an Archive backup. Keep the [feature map](roadmap.md) for intent. Code defines behavior. Replace each checklist item with a deterministic check where possible. Remove this plan after R1.

P07 through P09 favor speed over finished intermediate states. They run in parallel and merge as soon as they are useful, even with incomplete screens or paths. Only R1 must meet the [roadmap evidence](roadmap.md), checked once in [R1 acceptance](#r1-acceptance). Each change owns its tests and fixtures. Keep every check that protects Archive data. Everything else waits for R1 acceptance or [after R1](#after-r1).

## Evidence

Use isolated profiles, disposable Archives, and authorized media. Keep UX judgment and real device checks separate from deterministic fixtures.

## P01 · Development loop

Follow [README.md](../README.md) for initial Windows setup (`mise trust`, `mise install`, `mise run setup`). Use `mise run doctor` to see active versions and checkout paths. To keep build folders on another drive, set `FERMATA_DEV_HOME` to a folder there. Discover [tasks](../mise.toml) with `mise tasks ls --json`.

Run `mise run dev:ui` for the [app on fixtures](../src/preview/main.tsx) or `mise run dev` for the desktop window. Use `mise run check` during development. [Windows CI](../.github/workflows/check.yml) also runs `check:desktop`, `check:notices`, and `check:ci`. The [checkout tests](../tools/dev/checkout.test.mjs) and [workflow tests](../tools/dev/workflow.test.mjs) enforce isolation and failure handling.

The installer ships the [license notices](../THIRD_PARTY_NOTICES.md) under `licenses/`. After changing Rust or npm dependencies, run `mise run notices` and commit the result. After changing a sidecar pin in [sidecars.mjs](../tools/dev/sidecars.mjs), check the [FFmpeg library list](../tools/dev/ffmpeg-sources.mjs) and run `mise run notices:sidecars`. `check:notices` fails when either is stale.

## P02 · Archive recovery

The [Archive](../crates/fermata-core/src/archive/mod.rs) publishes records before the [index](../crates/fermata-core/src/index/mod.rs) sees them. The [recovery test](../crates/fermata-core/tests/recovery.rs) blocks SQLite, moves an item between channels, and restores a backup in a fresh Workspace. Run `mise run check:archive` to kill real writers and time scans.

Opening an Archive needs write access and creates an empty `fermata.lock` when a backup lacks one. Opening a backup without writes waits until [after R1](#after-r1).

## P03 · UI preview and desktop boundary

The [channel screen](../src/ui/channel-screen.tsx) accepts a [fixture](../src/preview/main.tsx) or a [desktop command](../src/desktop/main.tsx). `dev:ui` opens the app on fixtures. Add `?variant=components` for the component gallery, or `sample`, `long-names`, `loading`, or `fails-once` for the channel screen. Open `?variant=downloads#downloads` for work that moves by itself, with `&scene=` as `busy`, `failure`, `long`, `idle`, `empty`, `loading` or `error`. `?theme=light` and `?theme=dark` work everywhere. The [preview tests](../tools/dev/preview.test.mjs) reject desktop code at runtime.

After changing the [Rust commands](../src-tauri/src/ipc/mod.rs), run `mise run bindings` and commit the [generated types](../src/desktop/bindings.ts). `check:desktop` checks for drift.

## P04 · Import local files

An [import plan](../crates/fermata-core/src/import/plan.rs) reads picked files and folders, matches [sidecars](../crates/fermata-core/src/import/sidecar.rs), reads [metadata](../crates/fermata-core/src/import/metadata.rs), and groups entries by channel. A [batch](../crates/fermata-core/src/import/batch.rs) runs each entry through the [import](../crates/fermata-core/src/import/mod.rs), which copies streams with ffmpeg, keeps sidecars that hold [something new](../crates/fermata-core/src/import/same.rs), and publishes MKV or MKA with its attachments. The [tests](../crates/fermata-core/src/import/tests/mod.rs) run the bundled `ffmpeg` and `ffprobe` from `FERMATA_TOOLS`, which `mise run setup` fills, and fail without them. The [import screen](../src/import/import-screen.tsx) plans, retargets groups, and runs one batch through the [desktop commands](../src-tauri/src/media/mod.rs). A [debug build](../src-tauri/src/media/library.rs) refuses any Archive other than `FERMATA_ARCHIVE`. `dev:ui` shows the screen with `?variant=import`, `import-stalls`, `import-fails`, `import-empty`, or `import-missing-tool`.

The [import check](../tools/import-check/main.rs) imports yt-dlp-style downloads, plain files, and duplicates on a disposable folder and traces every ffmpeg run. Run it with `node tools/dev/run.mjs core run --release -p fermata-core --example import-check -- run <empty folder>`, or `hash <empty folder>` to time hashing on a large file. Results are on the P04 pull request.

## P05 · Collect a public channel catalog

- [x] [Catalog collection](../crates/fermata-core/src/youtube/catalog/mod.rs) and [portable records](../crates/fermata-core/src/archive/record.rs) build on P02.
- [x] `mise run check` covers [feed fallback, overlapping pages, revisions, interrupted scans and offline restore](../crates/fermata-core/src/youtube/catalog/tests.rs), [chronological ordering](../crates/fermata-core/src/youtube/catalog/order.rs) and [local attachment](../crates/fermata-core/src/import/tests/batch.rs).
- [x] `mise run check:catalog` runs the [live check](../tools/catalog-check/main.rs) against KiCad. Inspect the newest entries, request categories and history. Restart after two pages, verify stable identities and exact times, then repeat without writes and reopen offline.

## P06 · Register and browse a channel

- [x] [Channel registration and browsing](../src/channels/channels-app.tsx), [source ownership](../crates/fermata-core/src/channels/mod.rs) and [desktop commands](../src-tauri/src/channels/mod.rs) build on P03 and P05.
- [x] `mise run check` covers [lookup, duplicate registration, linked sources, custom names and publication order](../crates/fermata-core/src/channels/tests.rs).
- [x] `mise run check:desktop` covers [refresh priority, pause, partial results and repeated navigation without discovery requests](../src-tauri/src/channels/refresh.rs), [reopening linked channels](../src-tauri/src/channels/tests.rs) and [offline thumbnails](../src-tauri/src/channels/thumbnail.rs).
- [x] Interaction review. Browsing shows [inline date precision](../src/channels/channel-view.tsx) (`?variant=channels`, `channels-scanning`, `channels-empty`), chosen over grouped dates after comparing both layouts.
- [x] Live check. Registered a public channel, edited its name, linked a second source, restarted, and confirmed thumbnails render under the CSP in `mise run build`.

## P07 · Save a YouTube item

Builds on P04's publication path and P06's channel view. Owns `src/downloads/`, `src-tauri/src/youtube/download/`, and the download publication boundary in `crates/fermata-core/src/archive/`.

- [x] [Run the bundled yt-dlp](../crates/fermata-core/src/youtube/download/mod.rs) to save one item at the best quality, a chosen height, or audio only. Include publisher captions and replay chat. Record the version under `downloads` in `item.json`.
- [x] [Show progress, allow cancelling](../src/downloads/downloads.ts), and open the saved item. A failure keeps the catalog entry and earlier versions.
- [x] [Unit check](../crates/fermata-core/src/archive/tests.rs). Interrupt each publication step and retry. Keep one item with its original ID and history. Add a second version, move the item to another channel, and reopen. Verify both versions, stable IDs, and one owner. [Download tests](../crates/fermata-core/src/youtube/download/tests.rs) run a fake yt-dlp for cancelling, failures, and the HLS retry.
- [x] Bundle yt-dlp, Deno, `ffmpeg`, and `ffprobe` as [sidecars](../tools/dev/sidecars.mjs) for development and packaging, and run only those copies, including for imports.

The [download check](../tools/download-check/main.rs) saves a public KiCad video at 360p and as audio, then cancels a best-quality save, on a disposable folder. Run it with `node tools/dev/run.mjs core run -p fermata-core --example download-check -- run <empty folder>`.

## P08 · Find and open saved items

Reads only the index, so it does not wait for P07. Saved YouTube items appear once P07 lands. Owns `src/library/`, `crates/fermata-core/src/library/`, and `src-tauri/src/library/`.

- [x] Search titles and channel names across local and YouTube items. Filter by saved and metadata-only. [`library::search`](../crates/fermata-core/src/library/mod.rs)
- [x] Open the representative version in the default player, or reveal its folder. [`LibraryScreen`](../src/library/library-screen.tsx)
- [x] Unit check. Search and filters on a fixture index. [`library/tests.rs`](../crates/fermata-core/src/library/tests.rs)

## P09 · First run and packaging

Does not wait for P07 or P08. Owns `src/onboarding/`, `src-tauri/src/workspace/`, `tools/release-check/`, and packaging configuration.

- [x] Create an Archive or open an existing one on first run, and reopen it on later launches. Replace the debug-only `FERMATA_ARCHIVE` path for release builds.
- [ ] Package a Windows installer with the P07 sidecars. Hide actions that do not work yet.
- [x] Restoring a backup brings no credentials and starts no refresh until the user asks.
- [x] Unit check. Reject a folder that is not an Archive and report conflicting identities.

## R1 acceptance

Run once before tagging R1, on a packaged build with a fresh profile and a disposable Archive.

- [x] Register a public channel, save a video, and import a local file without a YouTube ID.
- [x] Search both offline and play them in an external player.
- [x] Copy the Archive to a different root. Open it in a fresh Workspace with the network blocked. Find and play both items. Compare media hashes, metadata history, names, and IDs.
- [ ] Review every R1 screen with the user and fix what blocks the flow above.

## After R1

These were R1 requirements and now wait for a later release.

- Retry a failed attachment without fetching the media again. Count zero media requests during the retry.
- Browse with the Archive disconnected, pause collection and writes, and reconnect at another path. Detect a different Archive mounted at the previous path.
- Open a backup without writing into it, including the `fermata.lock` that P02 creates.
- Record transferred bytes, offline search filesystem access, rebuild time, peak memory, and network destinations.
- Verify external disks and SMB before advertising support for each.
- Replace yt-dlp's Top chat with a full live chat replay client, and refetch chat for items saved in R1 where the replay still exists.
