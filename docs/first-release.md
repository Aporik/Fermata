# R1 delivery checklist

Ship a Windows app that saves a public YouTube video and a local file, searches offline, and restores both from an Archive backup. Keep the [feature map](roadmap.md) for intent. Code defines behavior. Replace each checklist item with a deterministic check where possible. Remove this plan after R1.

Start P05 after P02 without waiting for P04. Follow the listed dependencies for the rest. Each change owns its matching tests and fixtures. Review interactions in P04 and P06 through P09 with the user before merge.

## Evidence

Use isolated profiles, disposable archives, and authorized media. Run the same probe on trunk first, then the branch. Record both revisions and results. Mark missing baseline operations as unavailable. Retain evidence in CI or the change review. Keep UX judgment and real device checks separate from deterministic fixtures.

## P01 · Development loop

Follow [README.md](../README.md) for initial Windows setup (`mise trust`, `mise install`, `mise run setup`). Use `mise run doctor` to see active versions and checkout paths. To keep build folders on another drive, set `FERMATA_DEV_HOME` to a folder there. Discover [tasks](../mise.toml) with `mise tasks ls --json`.

Run `mise run dev:ui` for the [screen drafts](../src/preview/drafts/app.tsx) or `mise run dev` for the desktop window. Use `mise run check` during development. [Windows CI](../.github/workflows/check.yml) also runs `check:desktop` and `check:ci`. The [checkout tests](../tools/dev/checkout.test.mjs) and [workflow tests](../tools/dev/workflow.test.mjs) enforce isolation and failure handling.

## P02 · Archive recovery

The [Archive](../crates/fermata-core/src/archive/mod.rs) publishes records before the [index](../crates/fermata-core/src/index/mod.rs) sees them. The [recovery test](../crates/fermata-core/tests/recovery.rs) blocks SQLite, moves an item between channels, and restores a backup in a fresh Workspace. Run `mise run check:archive` to kill real writers and time scans.

Opening an Archive needs write access and creates an empty `fermata.lock` when a backup lacks one. P09 must resolve this against its no-write check.

## P03 · UI preview and desktop boundary

The [channel screen](../src/ui/channel-screen.tsx) accepts a [fixture](../src/preview/main.tsx) or a [desktop command](../src/desktop/main.tsx). `dev:ui` opens the screen drafts. Add `?variant=components` for the component gallery, or `sample`, `long-names`, `loading`, or `fails-once` for the channel screen. `?theme=light` and `?theme=dark` work everywhere. The [preview tests](../tools/dev/preview.test.mjs) reject desktop code at runtime.

After changing the [Rust commands](../src-tauri/src/ipc/mod.rs), run `mise run bindings` and commit the [generated types](../src/desktop/bindings.ts). `check:desktop` checks for drift.

## P04 · Import local files

An [import plan](../crates/fermata-core/src/import/plan.rs) reads picked files and folders, matches [sidecars](../crates/fermata-core/src/import/sidecar.rs), reads [metadata](../crates/fermata-core/src/import/metadata.rs), and groups entries by channel. A [batch](../crates/fermata-core/src/import/batch.rs) runs each entry through the [import](../crates/fermata-core/src/import/mod.rs), which copies streams with ffmpeg, keeps sidecars that hold [something new](../crates/fermata-core/src/import/same.rs), and publishes MKV or MKA with its attachments. The [tests](../crates/fermata-core/src/import/tests/mod.rs) need `ffmpeg` and `ffprobe` in `PATH` and fail without them. The [import screen](../src/import/import-screen.tsx) plans, retargets groups, and runs one batch through the [desktop commands](../src-tauri/src/media/mod.rs). A [debug build](../src-tauri/src/media/library.rs) refuses any Archive other than `FERMATA_ARCHIVE`. `dev:ui` shows the screen with `?variant=import`, `import-stalls`, `import-fails`, `import-empty`, or `import-missing-tool`.

The [import check](../tools/import-check/main.rs) imports yt-dlp-style downloads, plain files, and duplicates on a disposable folder and traces every ffmpeg run. Run it with `node tools/dev/run.mjs core run --release -p fermata-core --example import-check -- run <empty folder>`, or `hash <empty folder>` to time hashing on a large file. Results are on the P04 pull request.

## P05 · Collect a public channel catalog

- [ ] Requires P02. Own `crates/fermata-core/src/youtube/catalog/` and `tools/catalog-check/`.
- [ ] Index RSS results first and then page through InnerTube lists. Merge by external ID. Store metadata-only entries and observed changes. Keep exact dates when newer observations are approximate.
- [ ] A recent item appears before the historical scan ends. A second pass preserves one identity per item.
- [ ] Unit check. Replay overlapping pages, a renamed video, changed thumbnails, interrupted pagination, an empty last page, and uncertain dates.
- [ ] Live check. Run the catalog tool on a small public channel. Compare the resulting list with visible source entries, restart mid-scan, and inspect the Archive history.
- [ ] Performance check. Trace request categories on first and repeat scans. Fail on any per-video detail request or statistics-only request during list discovery.

## P06 · Register and browse a channel

- [ ] Requires P03 and P05. Own `src/channels/`, `crates/fermata-core/src/channels/`, and `src-tauri/src/channels/`.
- [ ] Register a channel by URL, prefill its editable name, and subscribe. Refresh recent items on launch and during foreground use. Allow linking another YouTube source. Show recent items, background progress, and approximate dates. Compare grouped dates with inline precision labels before choosing.
- [ ] A user can browse a partial list and distinguish a known day from an estimate.
- [ ] Unit check. Verify name overrides, linked sources, date precision, and duplicate registration. Order items from the same day by time when the time is known.
- [ ] Live check. Register a public channel, edit its name, attach another source, and restart. Confirm both sources appear under the chosen name without duplicate entries. Confirm that the window responds during a channel scan. Run `mise run build` and confirm that the executable shows thumbnails, because its content security policy blocks remote images.
- [ ] Performance check. Trace list requests when opening the same indexed view twice with refresh paused. Fail on any redundant discovery request caused by navigation.

## P07 · Save a selected video or audio track

- [ ] Requires P04 and P06. Own `src/downloads/`, `src-tauri/src/youtube/download/`, and the Archive publication boundary in `crates/fermata-core/src/archive/`.
- [ ] Download one selected item, include available publisher captions and replay chat by default, and keep metadata and history at their original paths. Keep automatic captions off. Let users retry a failed attachment without fetching finished media again.
- [ ] A user sees progress, can cancel, and can open the completed item. Failure preserves the catalog entry and any earlier version.
- [ ] Unit check. Interrupt each publication step and retry. Require one item with its original ID and history. Add a version and reassign the item. Verify both versions, stable IDs, and one unambiguous owner after reopening.
- [ ] Live check. Save an authorized public video, interrupt a second save, retry, and open the file externally. Verify attachments and rebuild the catalog from disk.
- [ ] Performance check. Count requests for completed media during an attachment retry. Fail above zero. Record transferred bytes separately for media and attachments.

## P08 · Browse offline

- [ ] Requires P07. Own `src/library/`, `crates/fermata-core/src/library/`, and `src-tauri/src/library/`.
- [ ] Search and filter local and YouTube items. Open media or reveal its folder. Keep indexed browsing available with the Archive disconnected. Pause collection and writes until reconnection.
- [ ] A user can distinguish metadata-only, available, and disconnected items and reconnect without losing data.
- [ ] Unit check. Verify filtering, offline actions, and a different Archive mounted at the previous path.
- [ ] Live check. Disconnect a removable test Archive, search both item types, reconnect at a different path, and play both. Confirm no empty replacement Archive appeared.
- [ ] Performance check. Trace filesystem access during offline search. Fail on any access to the disconnected root from search. Record query time on the same populated index.

## P09 · Restore a backup and ship

- [ ] Requires P08. Own `src/onboarding/`, `src-tauri/src/workspace/`, `tools/release-check/`, and packaging configuration.
- [ ] Add first-run creation and reopening of an existing Archive. Identify what a backup restores and which settings remain local. Package the app with only working actions visible.
- [ ] A fresh installation can restore and play local and public items without restoring credentials or starting subscriptions.
- [ ] Unit check. Reject an unrelated root and surface conflicting identities. Verify that restored items do not recreate automation.
- [ ] Live check. Install a packaged build with a fresh profile. Open a relocated backup offline. Compare media hashes, metadata history, user names, and IDs. Play both items. Repeat on external disk and SMB before advertising support for each.
- [ ] Performance check. Record rebuild time, peak memory, and network destinations. Fail if offline restoration makes any provider request or writes any file into the backup.
