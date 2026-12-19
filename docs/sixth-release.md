# R6 delivery checklist

Draft. Ship setlists first, then find singing by sound and play performances across broadcasts. The [feature map](roadmap.md) holds the decisions. Check the release once in [R6 acceptance](#r6-acceptance). Keep every check that protects Archive data and ship each Workspace schema change with its migration.

Follow the [watch panel](../src/preview/drafts/setlist-tab.tsx), [editor](../src/preview/drafts/setlist-editor.tsx), [sources](../src/preview/drafts/setlist-sources.tsx) and [design rules](design.md). Read the corresponding setlist and song cards before each phase. Use synthetic comments, audio and catalog fixtures. Keep public checks anonymous and report only aggregates.

## Archive records

All three records use JSON format 1. Scans report unreadable records and writes leave them alone.

- **Evidence.** Beside `item.json`, `setlist-sources.json` keeps every distinct qualifying snapshot indefinitely, including superseded and hidden ones. Each immutable snapshot holds source kind and ID (`chapters` or comment ID), original text including author continuations, stamp spans, author handle and channel ID if present, and first observation in UTC. Key it by lowercase SHA-256 of kind, ID and text, each UTF-8 field prefixed by its 64-bit big-endian byte length. Keep the latest hash, pin and uploader flags and confirmed chapter absence per source. A return to earlier text reuses its hash. Save no other threads or reply authors.
- **Edits.** Beside it, `setlist.json` holds the item's ID, edit revision, optional `singing` override, explicit choice, deleted snapshot hashes, corrections and authored lists. Select a snapshot by hash or an authored list by UUID. Resolve an uncorrected choice to the latest text of its source unless that text was deleted. A correction names a snapshot hash and one-based original timestamp line (body line if untimed). Store only overrides for start, song or non-song, removal and ordered song links. Omitted links leave matching alone. An empty list unlinks. Removed lines remain restorable. Automatic work never writes this file.
- **Authored lists.** Each has a permanent UUID and ordered rows with UUID, optional start and end, title, optional artist, non-song flag and links. A time names the item clock, a specific unplaced version or the remote VOD, in seconds. Use the same time references for corrections. Keep replaced edit records in `history/setlist/` with the same numbering and 10-minute grouping as `user.json`. Removing an authored list removes it from the current record.
- **User songs.** Archive-root `songs/<uuid>.json` holds ID, title, artist and UTC creation time. Keep it even after the last unlink. Every saved song link carries kind, ID, display title and artist, and representative recording MBID when known.
- **Workspace only.** Keep due times, retry budgets, search index and disposable audio results here. Key audio by media version or remote video ID and input revision, with model version, duration and spans. Parse, match, rank and combine on read. Never persist combined tracks or queues. A catalog update changes matches on read without rewriting Archive data.

## Collection and choice

- Suggest `singing` after NFKC and lowercasing for `歌枠`, `うた枠`, `歌回`, `カラオケ`, `弾き語り`, `노래방송`, `노래 방송`, `노래뱅`, `노래방`, `카라오케`, `singing` or `karaoke`. Use one schedule with or without media. Enabling the tag schedules work. Saving later keeps the budget.
- Follow the roadmap schedule from broadcast end. For a broadcast without a recording, use the observed end when the stream leaves Live. A late discovery past 48 hours gets one check. Manual refresh runs immediately and consumes due checks. Edits never stop checks.
- Read only `DESCRIPTION_CHAPTERS` and popular comments under the roadmap's **Setlists** rule. Keep chapters only with at least three songs, one `H:MM:SS title` line each. Follow replies and keep the thread only if the top comment has at least three timestamped lines. Count song lines after removing non-songs, independently of catalog availability. Reject a repeated continuation. Only a complete chapter read can prove absence.
- Prefer present sources, then high confidence, then chapters, pinned, uploader and other comments, then more timed lines, earlier first observation and source ID. Show the explicit choice, else the best corrected candidate, else the best collected candidate, else the latest authored list. Skip deleted hashes. A changed source replaces its uncorrected candidate even when selected. When correcting a choice that followed an update, pin the hash actually edited. Keep a corrected revision separately and keep showing it if selected.

## Tracks

Use R5's item clock and measured version maps. Keep remote times on the VOD until a map places them. An unplaced time works only on its own source. Never match across a cut by comparing durations. Drop remote analysis when the embed length differs by more than 5 seconds.

- Derive one track per timed song line. With none, use valid sorted audio spans as `노래 1`, `노래 2` and so on. Non-songs bound the previous track. Removed rows do neither.
- Match the first span covering the start with at least 5 seconds left, else the first starting within 15 seconds after it and before the next row. The first song in a span may start up to 15 seconds earlier at its edge without crossing the previous row or track. Split a shared span at successive row starts.
- End at the written range end, else the matched span end, else the representative recording length plus 15 seconds, else 6 minutes from the start. Skip the length rule for multi-song rows. Cap all at media end and all but written ends at the next timed row. Chapter boundaries supply no written end. Mark the last two rules as estimates.

## P34 · Music records

Owns `crates/fermata-core/src/archive/` and `src/index/` in that crate. Review with `thermos`.

- [x] Save, scan and index the approved records for an item even before media arrives. Reject stale edits. Check interrupted writes with `mise run check:archive`.
- [x] Reopen a copied Archive offline after an edit, deletion, source change and reversion. Check selection, evidence and medley links without the song database.

## P35 · Song database and downloads

Waits for nothing. Owns new `tools/songdb/` and `src-tauri/src/music/`. Run `interrogate` on the asset design first and `thermos` on the diff.

- [x] Verify the full dump checksum and build the roadmap selection locally each month. Budget about 10 minutes and 25 GB of scratch space. Expect about 828,000 recordings, 170-190 MB on disk and 70-76 MB with zstd. Include credits, aliases, writers, lengths, Work links and title and artist keys.
- [x] Exclude video, instrumental and karaoke recordings. Drop partial and medley links and recordings left without any of their Works. Drop live-only versions when a studio recording shares the Work, or for a Work-less title when the same artist has an unlabelled version. Flatten merge and GID redirects for previously shipped recording, Work and artist IDs. Test a skipped update and a missing target.
- [x] Build versioned files and signed manifests for [separate publication](../tools/songdb/README.md). Pin the verification key in the app. Stage beside the destination, verify compressed and expanded sizes and digests, check SQLite opens and switch atomically. Test interruption, wrong signature, truncation, bad hash and incompatible schema with an installed copy and on first launch.

## P36 · Parsing and matching

Waits for P35's key format. Owns new `crates/fermata-core/src/music/`. One fresh agent reviews the pure rules. Review cache and request scheduling with `thermos`.

- [x] Write fixtures first for full-width times, ranges, wall clocks in notes, ordinals, numeric titles, times above or below titles, tree blocks, untimed lists, talk sections and encores. Strip stamps by UTF-16 span only in parsing, preserving talk markers and title punctuation. Keep raw line references. Use conservative Japanese, Korean and English non-song rules as data. When unsure keep the song. A unique title and artist match beats a talk label.
- [x] Normalize with NFKC, lowercase, hiragana to katakana, then keep letters and digits. Try quoted, separated, reversed, parenthesized and whole titles. Rank exact names and aliases before known suffix removal, then Work names. Check credits and writers. Never ignore a conflicting artist. Test covers, a unique Work shared with Work-less variants, competing Works and multi-Work recordings. Infer unlinked display from the list's prevailing layout.
- [x] Prefer an explicitly credited studio original for display and length, falling back to another studio length for the song. Merge installed, cached and user hits. On a miss search up to 10 MusicBrainz recordings, verify both fields and Work relations, cache hits and misses locally and stop the pass on error. No background lookup with automation off.

## P37 · Collect setlists

Waits for P34 and P36's parser. Owns `crates/fermata-core/src/youtube/` and the setlist jobs under `src/queue/` in that crate. Review with `thermos`.

- [x] Fetch, form candidates, then save. Share the InnerTube pacer and retry rules. Start anonymous except for restricted items, use the account when required and stop on throttling.
- [x] Test the page cap, early stop, author-only continuations, a displaced comment, a changed pinned list and a failed chapter read. Check downtime, a high result at 30 minutes, a late discovery and a tag change during capture.
- [x] Run the [comment coverage check](roadmap.md#evidence-to-gather-before-expanding-scope) during R6.

## P38 · Review, write and find songs

Waits for P34, P36 and P37. Owns `src/player/setlists/`, `src/library/` and setlist search in `crates/fermata-core/src/index/`. Review indexing with `thermos` and UI-only changes with one fresh agent.

- [x] Show the tab for a tagged item or a list. Sort by start, dim non-songs and unplaced times, mark unlinked songs and seek only valid times. Label sources by author, `영상 챕터` or `직접 작성`. Seek in raw text, choose a list and confirm deletion again if its text changed.
- [x] Edit, reset or take the current time, hide and restore collected rows, switch song status with Ctrl+Tab and link or unlink several songs. Offer up to eight local title-prefix matches, exact only for one Latin letter or digit. Add a user song with title and artist and link it immediately.
- [x] Freeze the playhead time on typing. Start empty with `작성`. Adding to a collected list creates an authored copy and keeps the source. Drop an empty authored list on Done and show the next candidate.
- [x] Search visible song lines by raw text, display and corrections in the Workspace. Offer song search and copy `title - artist`. Open a hit at its corrected start, else resume. Mark each channel's first performance in broadcast order with `New` outside editing.

## P39 · Detect singing

Stage two waits for P35 and P38. Owns new `crates/fermata-core/src/music/detection/` and the detector package under `src-tauri/src/music/`. Review with `thermos`.

- [x] Deliver runtime, encoder, head and notices through P35 as one verified version, fetched with the first media save under the roadmap's **Music downloads** rule. Load the DLL by absolute path. A bad or missing package disables new detection only.
- [x] Stream 16 kHz mono through log-mel windows, CED-Mini and the head. Score every 0.48 seconds, merge positive runs across gaps up to 5 seconds and drop runs under 30 seconds. Test synthetic intermediate values, chunk boundaries, a cappella, accompaniment and speech over background music.
- [x] Run one low-priority job outside acquisition slots, four threads and batch size four. While capture or download writes, rest as long as the last chunk took. Show progress and cancellation in Downloads. Test bounded memory, cancellation, model replacement and no automatic retries.
- [x] Allow manual analysis of any saved media or a finished online video. Use temporary audio for the latter and clear it on exit from the job. Keep results readable without the package.

## P40 · Navigate and extract

Waits for P38 and P39. Owns `crates/fermata-core/src/music/tracks.rs`, `crates/fermata-core/src/clips/` and `src/player/`. Review with `thermos`.

- [x] Test the track rules across a promotion, a cut, a medley, repeated songs and unrelated clocks. Show names on seek hover. Follow the playing line, clearing the highlight in gaps and while editing.
- [x] Next seeks the next start. Previous restarts at 3 seconds or more into a track and otherwise goes back one track. In a gap use the adjacent starts. Show both only when the item has tracks. Watch has no video queue, so video navigation on right-click arrives with P41's queue.
- [x] `이 곡 추출` opens the clicked local occurrence with editable bounds, estimated end marked, start rounded down and end up within the media. Reuse R5 export outside the Archive, stream copy by default, with title, artist, channel and broadcast metadata. Create no clip record.

## P41 · Song mode

Waits for P40. Owns `src/player/online/` and `src/listen/`. Run `interrogate` on the shared online player design first and `thermos` on the diff.

- [ ] Open `/listen` from Watch with one stream or from a performance list with several. Share R5 playback and loudness for local tracks. Add public embeds and signed-in top-level playback under the Account rule for both Watch and Listen.
- [ ] Keep one in-memory queue. Identify a track by item and clock plus snapshot and line, authored row ID or audio result and span start. Finish the playing range unchanged after an edit. Resolve later entries again by identity and skip missing ones. Never substitute another occurrence by position.
- [ ] Show song, artist, stream, channel and current row. Seek from zero to track length with Watch shortcuts confined to that range. Switch rows, repeat, shuffle and advance at the end. Offer extraction and song pages where available. `원본 방송으로 보기` returns to Watch at the absolute position.

## P42 · Song pages and statistics

Waits for P41. Owns `src/songs/`, `src/insights/`, `src/channels/` and read queries in `crates/fermata-core/src/music/`. One fresh agent reviews.

- [ ] Open a song page from a setlist or queue menu, Insights or channel statistics. Key it by resolved song ID or the normalized title and artist pair. Show title, artist, original length when known and the roadmap counts and trend. Group by stream. A row starts the queue at that performance. `모두 재생` starts at the first playable occurrence. Offer extraction on local rows. Allow playback from statistics through the same queue.
- [ ] Show song trends, popular songs and artists, songs shared across channels and songs unique to one. Show each channel’s repertoire and searchable rankings. Derive singing time and share from analyzed coverage only. Time page reads on a large generated Archive before adding any cache.

## R6 acceptance

Run once before tagging R6 on a packaged build with a fresh profile and a disposable Archive.

- [ ] Rebuild the song database from the latest official MusicBrainz dump and publish `music-v1` on GitHub Releases after the user approves, before installing a build for acceptance or alpha use.
- [ ] Launch offline, then reconnect before using music features. After the first download succeeds, interrupt a later update and check the last verified database still works. Copy the Archive into a fresh offline Workspace without assets and verify sources, choices, authored lists, deleted candidates, user songs and corrections.
- [ ] Correct the second occurrence of a song. Change the comment, update the database through a merge, promote the media and rerun analysis. Play and export that occurrence and verify its sound and boundaries.
- [ ] Play setlist-only, audio-only and mixed local and online queues. Check estimated ends on public broadcasts, shuffle, repeat, a refused member video, edits during playback, a medley counted once per song and return to Watch mid-track.
- [ ] Review every screen with the user in light and dark. Settle the layouts, queue controls and transitions of `/listen` and `/songs/…` in the running app.
