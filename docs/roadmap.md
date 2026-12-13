# Fermata feature map

Preservation comes first, followed by the library and feed. Each row is a proposed stopping point. Ship on Windows first. Keep macOS and Linux viable. The [R1 checklist](first-release.md) is temporary. Replace its entries with links to the owning code and executable checks as features land.

| Release | What a person can finish | Evidence needed to ship |
| --- | --- | --- |
| R1 · Personal archive | Register a public YouTube channel, find a video, save it, search it offline, and open it in an external player. Import a file from a retired creator without a YouTube ID. | Open a backup under a different root in a fresh Workspace. Find and play both items. Restore the original files and metadata without contacting YouTube. |
| R2 · Automatic preservation | Use one account for members-only content. Run a one-time batch or leave ordered channel rules running in the tray. See new items in a feed. | Register a rule during the initial scan. Old items stay out of the queue. One new matching item runs once under the first matching rule. Restart and verify the outcome. |
| R3 · Live broadcasts | Record scheduled and surprise streams with chat. Compare a recording with the replay and choose what to keep. | Exercise late starts, outages, private endings, cuts, muted sections, and repeated songs. Preserve unique footage and explain any unresolved choice. |
| R4 · Posts and playlists | Preserve post bodies, attachments, and changes. Follow a playlist independently, even when several channels own its videos. | Remove a post image and reorder a playlist upstream. Recover the image and previous order offline. A shared video keeps one owner and one identity. |
| R5 · Viewing and editing | Play locally with chat, resume, normalize volume, use multiview, save screenshots, and export clips. Organize favorites, collections, tags, and notes. | Make a clip, change the representative video, and reopen the clip at the intended scene. Back up user work independently of viewing history. |
| R6 · Music | Review suggested setlists, correct song matches against a song database, and extract song segments. | Correct a repeated song, rerun analysis, and export the chosen occurrence. Keep edits and evidence when the database is offline. |
| R7 · Transcripts | Generate time-aligned transcripts with a local speech model. Search a phrase and jump to the source. | Run offline with an installed model. Cancel and retry. Keep edits and distinguish generated speech from publisher subtitles. |
| R8 · Summaries | Summarize a broadcast locally with links to supporting transcript segments. | Open each citation on its source timeline. Flag stale summaries after a transcript edit. Playback works with the model absent. |
| R9 · Channel wiki | Build editable channel articles from segment, broadcast, and topic summaries. | Trace a claim to a source segment. Update one broadcast and recompute only affected material. Preserve user edits and flag missing evidence. |

R1, R2, and R3 follow the preservation priority. R4 needs the catalog and subscription logic from R2. R5 depends on the R1 library. R6 and R7 can proceed independently after playback supports time ranges. R8 needs R7. R9 needs R8. Music analysis is optional for the wiki.

## Product decisions

| Area | Decision |
| --- | --- |
| Ownership | One Workspace opens one Archive. R1 allows one Fermata instance per Archive. Later allow additional read-only instances with separate local Workspaces. No concurrent writers. |
| Archive | Keep portable files, metadata revisions, thumbnails, chat, posts, playlist snapshots, names, tags, notes, favorites, collections, and durable user work. Users handle backup and sync. |
| Workspace | Keep a local SQLite catalog, settings, credentials, rules, subscriptions, jobs, cache, temporary files, history of playback, and resume positions. A fresh Workspace starts with automation off. |
| Identity | Every item belongs to one Fermata channel. Both have permanent IDs. Link multiple YouTube channels to one owner. Use external IDs for deduplication when present. Keep source identity, user overrides, and ownership separate. |
| Layout | Use `channels/<name> [<channel-id>]/items/<content-id>/` from first discovery. Keep `item.json`, `<version-id>.mkv` or `<version-id>.mka`, attachments, and history together. Display names can change without renaming folders. |
| Item ownership | Read the owner only from the containing channel's `channel.json`. Moving a whole item folder to another valid channel changes its owner on rescan. Preserve its item ID, media version IDs, and original provider IDs. Report a missing or invalid channel record without guessing. |
| Portability | Scan records by ID after folder moves or renames. Keep relative paths inside an item. Report duplicate IDs and damage. Never parse ownership from a folder name. Verify external disks and SMB independently. |
| Retention | Keep acquired data unless the user requests deletion. An absent root, upstream removal, or unsubscribe never authorizes deletion. Copy imports into the Archive first. Revisit optional moves after UX testing. |
| Subscription | Registering a YouTube channel subscribes to it. A local channel needs only a name. Fill recent items from RSS, then page through InnerTube. Preserve source order, observation time, and date precision. Fetch details on demand. |
| Import | Copy a local file into a named channel as `<version-id>.mkv`, or `.mka` when it has audio and no video. Copy streams with ffmpeg and never re-encode. Keep video and audio streams. Leave cover art, subtitles, and data streams in the source. Refuse a file without audio or video, a file inside the Archive, and a file another import is reading. The title is the file name without its extension. An optional YouTube ID is the 11-character video ID and must not belong to another item. Cancelling removes only the partial copy. |
| Media tool | Find `ffmpeg` and `ffprobe` in `PATH` at launch. Packaging decides whether to bundle them. |
| Updates | Preserve revisions observed during normal reads or explicit refreshes. Capture incidental statistics without extra requests or a statistics UI. Decide time-series retention before sampling. |
| Attachments | Save publisher captions when available and live chat by default. Skip automatic YouTube captions. Preserve post bodies and images. Keep playlist membership and order independent of ownership. |
| Downloads | One entry per channel shows rules and batches. Use a shared condition editor and preview. Choose all linked channels or a subset. Run the highest-priority matching rule only. Automatic rules cover new items. Use one-time batches for old items. |
| Background | Closing the window keeps monitoring in the tray. Vary polling by foreground state and preservation needs. With the Archive disconnected, allow indexed browsing and suspend collection and writes. |
| Playback | Allow several media versions and one representative. Make automatic replacement an explicit retention choice. Keep inconclusive recordings and flag potential unique footage for review. |
| Design | Inherit OshiArchive's visual design, screen layouts, and logo. Design Downloads, Insights, Settings, and the channel Statistics tab from scratch. Set text in Fermata Sans. Build components on UI SDK. Follow the [design rules](design.md). |
| Analysis | Tie clips and citations to a media version and time range. Keep model and input revisions with generated results. Preserve user edits. Prioritize capture over analysis. Read saved outputs without models. |

## Open decisions

- Before R2, classify scheduled streams, downtime discoveries, and historical backfills. A late discovery alone cannot prove an item is new.
- Before R2, set a retry limit for each kind of failure. Include deleted and private videos.
- Before R3, decide when recordings with dependent clips or citations can be replaced.
- Before R4, decide whether following a playlist can trigger downloads for other channels.

## Evidence to gather before expanding scope

| Decision | Experiment | Deliverable |
| --- | --- | --- |
| Comment coverage before R6 | Compare no comments, a bounded search for setlist comments, and complete accessible threads including replies. Use the same small, medium, and busy broadcasts. Start with one bounded page. Stop on throttling or the agreed request budget. | Report requests, bytes, wall time, stored bytes, reply coverage, retries, and useful setlists per video. Separate partial runs from complete ones. Choose a default only after the comparison. |
| Monitoring before R2 and R3 | Replay foreground, tray, scheduled, and unexpected live events. Compare request counts and detection delay. Confirm with permitted live samples. | A polling policy with a stated delay and request budget per mode. |
| Replay selection before R3 | Compare overlapping segments from user-controlled recordings and edited replays. Include missing starts, silent edits, repeated music, and a higher-quality but shorter replay. | A decision table with reasons, manual fallback, and zero automatic loss of unique segments in the corpus. |
| Local models before R7 and R8 | Run a representative recording on the target hardware. Repeat during playback and recording. | Report elapsed time per media hour, peak memory, disk use, missed capture segments, citation accuracy, and offline behavior. |

## Clean-room development

Follow the clean-room constraints in [AGENTS.md](../AGENTS.md#constraints). Reassess every inherited behavior against the current release goal. A large refactor is appropriate when it improves the result.
