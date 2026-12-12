# R1 delivery checklist

Ship a Windows app that saves a public YouTube video and a local file, searches offline, and restores both from an Archive backup. Keep the [feature map](roadmap.md) for intent. Code defines behavior. Replace each checklist item with a deterministic check where possible. Remove this plan after R1.

Land P01 first. Start P02 (Archive) and P03 (UI) in parallel from that commit. Merge either when ready. Start P05 after P02 without waiting for P04. Follow the listed dependencies for the rest. Each change owns its matching tests and fixtures. Review interactions in P03, P04, and P06 through P09 with the user before merge.

## Evidence

Use isolated profiles, disposable archives, and authorized media. Run the same probe on trunk first, then the branch. Record both revisions and results. Mark missing baseline operations as unavailable. Retain evidence in CI or the change review. Keep UX judgment and real device checks separate from deterministic fixtures.

## P01 · Development loop

- [ ] Trunk. Own root manifests, lockfiles, CI, task definitions, `tools/dev/`, `src/`, `crates/fermata-core/`, and `src-tauri/` bootstrap. Provide a small shared fixture so P03 can run before the Archive exists.
- [ ] Pin Node.js LTS, pnpm, Vite+, SolidJS 2, Rust, and Tauri 2. Use a local `vp` with its matching Vite alias. Enable type-aware checks. Keep the existing agent toolchain isolated.
- [ ] Use `mise` as the task entry point. Run `check:ui` and `check:core` in parallel under `check`. Keep `check:desktop` explicit. Run local Vite+ checks and `pnpm run check:unused` in the UI task and CI. Use rustfmt, Clippy, cargo-nextest, and separate doctests.
- [ ] Unit check. Derive short, distinct worktree targets, ports, profiles, and Archive paths. Reject another active checkout's target.
- [ ] Live check. Launch two worktrees. Edit one and verify that only its window reloads. Discover tasks from JSON and verify that a failed child fails the aggregate command. Run without a custom shell profile.
- [ ] Performance check. Require zero Cargo invocations for a UI edit and zero Tauri builds in core tests. Compare cold, warm, second-worktree, and concurrent runs. Record cache hits, link time, and lock waits. Test the existing sccache and lld-link settings before changing defaults.

## P02 · Archive recovery

- [ ] Requires P01. Own `crates/fermata-core/src/{archive,index}/` and `tools/archive-check/`.
- [ ] Publish a complete item before indexing it in local SQLite. Keep Workspace settings separate from rebuildable rows. Reject a second instance for the same Archive.
- [ ] Derive item ownership from the containing channel record on every scan. Report ambiguous IDs and incomplete records. Never scan an absent root as empty.
- [ ] Unit check. Interrupt each publication step. Retain the last readable record and distinguish a stale index from a failed save.
- [ ] Live check. Block SQLite writes, save, reindex twice, and verify one item and unchanged settings. Rename the folder and verify the same owner. Move it under another channel, restore the backup in a fresh Workspace, and verify only ownership changed.
- [ ] Performance check. Read zero media payload bytes during metadata scans. Record scan time by item count.

## P03 · UI preview and desktop boundary

- [ ] Requires P01. Own `src/{ui,preview,desktop}/` and `src-tauri/src/ipc/`.
- [ ] Use `@ui-sdk/core` and `@ui-sdk/solid` for a channel dialog. Drive the same screen from fixtures and desktop commands.
- [ ] Generate TypeScript from Rust IPC types with Tauri Specta in the host. Pin the tested combination. Keep generated bindings available to UI-only worktrees. Regenerate in CI and fail on drift.
- [ ] Unit check. Reject desktop modules in the Vite+ preview build. A type-only import must build. An indirect runtime import must fail for the expected module. Defer dependency-cruiser until a rule needs the full source graph.
- [ ] Live check. Open, dismiss, and reopen the dialog with the keyboard in a browser and WebView. Check focus, scaling, long names, and one real IPC response.
- [ ] Performance check. Require zero external requests and zero native calls in fixture mode. Record bundle size.

## P04 · Import a local file

- [ ] Requires P02 and P03. Own `src/import/`, `crates/fermata-core/src/import/`, and `src-tauri/src/media/`.
- [ ] Create a named local channel, copy in a supported file, and publish MKV or MKA with a representative version. Keep the source intact. Allow an existing YouTube ID when known.
- [ ] An imported item opens in the external player without a network connection.
- [ ] Unit check. Cover source collisions, duplicate external IDs, unsupported inputs, and cancellation.
- [ ] Live check. Import video and audio to a disposable Archive, cancel a second import, and restart. Play completed files and compare original hashes.
- [ ] Performance check. Inspect the media tool trace. Fail if a compatible stream is re-encoded even once. Record bytes written and elapsed time.

## P05 · Collect a public channel catalog

- [ ] Requires P02. Own `crates/fermata-core/src/youtube/catalog/` and `tools/catalog-check/`.
- [ ] Index RSS results first and then page through InnerTube lists. Merge by external ID. Store metadata-only entries and observed changes. Keep exact dates when newer observations are approximate.
- [ ] A recent item appears before the historical scan ends. A second pass preserves one identity per item.
- [ ] Unit check. Replay overlapping pages, a renamed video, changed thumbnails, interrupted pagination, and uncertain dates.
- [ ] Live check. Run the catalog tool on a small public channel. Compare the resulting list with visible source entries, restart mid-scan, and inspect the Archive history.
- [ ] Performance check. Trace request categories on first and repeat scans. Fail on any per-video detail request or statistics-only request during list discovery.

## P06 · Register and browse a channel

- [ ] Requires P03 and P05. Own `src/channels/`, `crates/fermata-core/src/channels/`, and `src-tauri/src/channels/`.
- [ ] Register a channel by URL, prefill its editable name, and subscribe. Refresh recent items on launch and during foreground use. Allow linking another YouTube source. Show recent items, background progress, and approximate dates. Compare grouped dates with inline precision labels before choosing.
- [ ] A user can browse a partial list and distinguish a known day from an estimate.
- [ ] Unit check. Verify name overrides, linked sources, date precision, and duplicate registration.
- [ ] Live check. Register a public channel, edit its name, attach another source, and restart. Confirm both sources appear under the chosen name without duplicate entries.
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
