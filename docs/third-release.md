# R3 delivery checklist

Draft. Ship live broadcasts: record scheduled and surprise streams with their chat, then promote each broadcast from the recording to the post-live replay to the processed VOD, discarding an earlier version on its own only when nothing is lost. The [feature map](roadmap.md) holds the intent and the product decisions. This plan orders the work and lists the checks. R3 work runs while the [R2 alpha](second-release.md#r2-acceptance) runs. The alpha install stays on its build and takes only fixes that block the alpha.

Phases favor speed over finished intermediate states, as in R2. They run in parallel where their owned paths do not overlap. Only R3 must meet the [roadmap evidence](roadmap.md), checked once in [R3 acceptance](#r3-acceptance). Keep every check that protects Archive data. The person's Workspace now holds real data, so every Workspace schema change ships with its migration from schema 5.

## Goal

The person should not have to think about versions. Fermata keeps the best copy of each broadcast as its representative, discards an earlier copy only after proving that the later one holds all of its content, and keeps only the unique ranges when two copies each hold something the other lacks. No choice reaches the person. An uncertain comparison keeps both copies whole.

## Evidence

- Live checks use unlisted broadcasts on a test channel of the person's second brand account. Never make a broadcast public. Stream only generated media: ffmpeg test patterns, generated tones, and speech the agent synthesizes. Never stream copyrighted audio, so Content ID never touches the account.
- Copyright mutes, real music, and long broadcasts come from a generated fixture corpus and from the alpha's real broadcasts, read by `alpha:report`.
- Never put channel names, video IDs of the test channel, cookies, or stream keys in fixtures, logs, or pull requests.
- Read the private notes cards `live-capture`, `realtime-chat`, `recording-promotion`, `timebase-anchoring`, and `staging-and-live-recording` before building a phase they cover.

## Broadcast timeline

Every live item has a broadcast clock: seconds since the stream's first segment, HLS media sequence 0. `release_timestamp` in `info.json` and the watch page's `startTimestamp` came 6 to 8 seconds later in P17, so realtime chat anchors its clock to sequence 0's `EXT-X-PROGRAM-DATE-TIME` from the live HLS manifest (falling back to `startTimestamp` when unavailable). Each media version of a live item records a map from its own time to broadcast time, a list of spans `{at, broadcast, length}` in seconds. A recording gets its map from the HLS media sequence. A post-live replay shares the recording's sequence. A VOD gets its map from the audio alignment in P21. OshiArchive threw that alignment away, and timestamps on a replaced file were orphaned as a result.

A span that nothing measured is stored with `estimated: true`: a VOD's time before its first matched sound, after its last, or where its offset changes between matched sound, and a recording part placed by the wall clock because it had no media sequence or ffmpeg `start:`, or because they put it where it cannot have aired, as after the sequence restarted on the same video ID. Inside one aligned stretch, time between matched sound at the same offset counts as measured, as over a muted range. Nothing is discarded because of where an estimated span falls.

Clips and citations (R5, R8) anchor to broadcast time and name the version they were made on. A promotion never moves or breaks them. Where the new representative covers their range, the map translates them. Where it does not, the kept excerpt below still holds the range.

## Promotion

A live item moves through three versions. Each later version is compared with the representative it would replace.

| From | To | Proof that nothing is lost |
| --- | --- | --- |
| Recording | Post-live replay | Same stream and same sequence. Every recorded span lies inside the replay, the replay reaches the recording's end within 5 seconds, sparse audio clips match at the same broadcast times, and a full scan finds no range where the replay is silent and the recording is not. |
| Recording or post-live replay | VOD | The audio alignment from P21 covers every audible recorded second, with no VOD-only silence, cut, or reorder. A longer VOD is never penalized. A shorter one fails only by more than 5 seconds against the audio actually recorded, with overlap between parts counted once. |

- **Proven:** the later version becomes the representative, and the earlier one is discarded as `covered`. A VOD lower than the representative is the exception below.
- **Defects found** (a cut, a mute, a missing start or end, different sound):
  - **VOD first.** The VOD becomes the representative, even when it covers less of the broadcast, as after a cut in Studio's editor. The earlier versions are reduced to excerpts of only the ranges the VOD lacks, and the rest of them is discarded as `excerpted`.
  - **Post-live replay.** The version covering more of the broadcast is the representative, and the other is reduced to excerpts of the ranges only it holds.
  - An excerpt is a stream copy stored as its own version with its own map and the `defect` it fills: `silence`, `cut`, `missing_start`, `missing_end`, or `mismatch`. Over VOD-only silence where the VOD's map runs on in one measured stretch across the range, give or take 1 second of drift, the excerpt is only the earlier version's sound, `.mka`, from where a seek to the range lands to the end of the packet that holds its end, because the VOD holds the picture. Over anything else it keeps video and sound, `.mkv` padded to keyframes. A partial recording plus a VOD muted for copyright end as the VOD plus the recording's sound for the muted ranges.
- **Lower VOD.** Height is the shorter side of the video. YouTube often lists only low renditions right after processing, so while the watch page lists the processed VOD only below the representative's height, its save waits and the page is read again on the same cadence. Once the page lists a height at least as high, the VOD is saved and compared. If none appears by the last read, 7 days after the end, that read saves the lower VOD, the representative stays, and the VOD is reduced to excerpts of only the ranges the representative lacks, or discarded as `covered` when it lacks none. Those excerpts keep video and sound, since a recording's map does not show whether its picture ran on. The lower VOD stays whole when it holds 2 seconds or more of audible sound that the comparison neither matched nor names, such as talk before the broadcast clock. A saved VOD whose file is lower is decided the same way. Items saved as sound alone compare by sound and skip this. A representative whose height cannot be read holds nothing back.
- **Unplaced sound.** The alignment places the VOD only where it matched sound. A comparison is uncertain when the VOD holds 2 seconds or more of audible sound in one stretch outside every measured stretch, where it would land among the representative's parts, since that sound may be the representative's and a defect near it proves nothing. A VOD with nothing in common with a partial recording, a near-silent stream, and a VOD of which only part aligns all end uncertain. A version that a check kept whole is never compared again, so no later check discards it, and compared versions that overlap where a map is estimated keep everything whole.
- **Uncertain** (low match rate, unplaced sound, no alignment, decode failure, over the time limit): keep both whole and discard nothing. Nothing waits on a choice.
- **Discarded:** a discarded file moves to `trash/` in the Archive root. Fermata deletes it 7 days later, and the person can restore it until then.
- **Check failed or cancelled:** nothing is discarded.
- **Never automatic:** a redownload the person started is never discarded without asking.

A live item is `provisional` until it settles. It settles when the VOD comparison ends, or when no VOD can come: the video turns private or deleted, it is still unprocessed 7 days after the stream ended, or YouTube did not archive a stream over 12 hours. Clips may be made at any time. Automatic setlist checks, song detection, transcripts, and summaries start once the item settles or, sooner, once its post-live replay is the representative and its promotion has nothing left to save, apply, or compare, as the roadmap's `Analysis` row says. A VOD that later replaces the replay keeps the transcript and summary, which play through the maps and excerpts, and song detection runs once more on it. Because settling has a deadline, it never waits forever.

## P17 · Live capture study

Waits for nothing. Owns [`tools/live-study/`](../tools/live-study/README.md) and this document. Ran on the test channel on 2026-12-18, after P18 had built the recorder on assumptions that the results below replace. The VODs were processed by 2026-12-19, when one was trimmed and cut in Studio and saved again.

- [x] Stream three unlisted broadcasts of about 10 minutes from ffmpeg over RTMP: one clean, one with a 60-second encoder outage, and one with DVR off. Start one recording late.
- [x] For each, record with yt-dlp over HLS from sequence 0 and with `--live-from-start` over DASH. Also fetch the HLS playlist and segments directly from yt-dlp's manifest URL. Record the sequence numbers, segment length, DVR window, and any 403.
- [x] After each ends, save the post-live replay. After processing, save the VOD. Record whether replay segments are byte-identical to recorded ones, the VOD's offset against the sequence clock, and the processing time.
- [x] Trim the start and cut a middle range of one VOD in YouTube Studio's editor, then save it again as an edited VOD.
- [x] Decide and record: the recorder transport (yt-dlp with ffmpeg, or Fermata's own segment fetcher with yt-dlp only for the manifest), the start mode with DVR on and off, and whether the recording-to-replay proof can use segment hashes instead of audio clips.

### Results

Each broadcast streamed 600 seconds of 720p test pattern and generated tones over RTMPS, signed out, with the bundled yt-dlp 2026.12.12. The sequence clock is the HLS media sequence, as the recorder places parts.

| | clean | outage | dvr-off |
| --- | --- | --- | --- |
| Setup | DVR on, low latency, recording started 183 s in | DVR on, normal latency, auto-stop off, encoder away for 60 s at 211 s of broadcast | DVR off, low latency, recording from the start |
| Segments | 2 s target, all 2 s | 5 s target, 2.6 to 5.1 s | 2 s target, first 0.57 s, others 2 to 2.1 s |
| Live playlist | 15 segments, 30 s | 4 to 7 segments, 20 to 33 s | 13 to 15 segments, 25 to 30 s |
| HLS from index 0 | began at sequence 76, 152 s in | began at sequence 0 | began at sequence 0 |
| Direct fetch | 76 to 298, no gaps | 0 to 102, no gaps | 0 to 298, no gaps |
| DASH `--live-from-start` | fragments 1 to 299, then exit 1 at missing fragment 300 | fragments 1 to 42, then exit 1 at missing fragment 43, 15 s into the outage | fragments 1 to 299, then exit 1 at 300 |
| HTTP errors | one 503, for DASH's fragment after the end | none | none |
| Replay on the watch page | 1.2 min after the end | 0.2 min after the end | 1.1 min after the end |
| Replay save | 2.0 min, 299 DASH fragments, exit 0 | 1.5 min, 103 fragments, exit 0 | 1.9 min, 299 fragments, exit 0 |
| Replay against live DASH | 598 of 598 fragments byte-identical | 42 of 42 shared audio fragments | 299 of 299 shared audio fragments |
| Replay against the sequence clock | +1.08 s | 0 s | 0 s |
| VOD processed | 8.2 to 19.4 h after the end | 7.2 to 19.1 h after the end | 7.0 to 18.9 h after the end |
| VOD watch page | `lengthSeconds` 597, `approxDurationMs` 596985 | `lengthSeconds` 513, `approxDurationMs` 513114 | `lengthSeconds` 597, `approxDurationMs` 597101 |
| VOD save | 19 s, exit 0 | 29 s, exit 0 | 17 s, exit 0 |
| VOD against the sequence clock | +1.08 s, as the replay | 0 s | 0 s |

- No HLS run saw an HTTP error, and ffmpeg kept polling through the outage, so one yt-dlp run held the whole outage broadcast. No DASH run saw a 403. `--abort-on-unavailable-fragments` ended every live DASH run at its first missing fragment, at an outage or at the end, without merging its fragments.
- The playlist of the muxed formats, the only one measured here, lists about the last 30 seconds with DVR on and off alike. The [2026-12-25 measurement](#separate-formats-measured-on-2026-12-25) found an hour in the others. With DVR on, DASH reached fragment 1 from 3 minutes late. With DVR off, a DASH audio run started 4.8 minutes late still reached fragment 1, and its 168 fragments matched the live ones, while HLS segments fetched by sequence outside the playlist lasted about 3 minutes: 4.7 minutes in, a segment 2.7 minutes behind the live edge was served and matched, one 3.7 minutes behind was 404, and older ones came back empty.
- Sequence 0 starts at the first segment YouTube airs, which is when Studio goes live, not when the encoder connects. `release_timestamp` and the watch page's `startTimestamp` came 6.3 to 7.9 s after sequence 0's `EXT-X-PROGRAM-DATE-TIME`, and `endTimestamp` 6.5 s after the encoder stopped with low latency and 23.5 s with normal latency.
- An encoder outage stays out of the sequence clock: sequences continued from 42 to 43 across it, `EXT-X-PROGRAM-DATE-TIME` jumped by 57 s, and the replay held 513 s of media. The watch page's `lengthSeconds`, 587, counted from `startTimestamp` to `endTimestamp`, so it includes the outage.
- `sequence × target` ran up to 1.4 s from the summed segment lengths with DVR off and 2.4 s around the outage, where segments were shorter. A recording started at sequence 76 sat 1.08 s off the replay for the same reason.
- Live HLS offers muxed formats 91 to 95 up to the 720p source, besides video-only and audio-only ones. The post-live replay offers no HLS format, only DASH. yt-dlp saved the replay as AV1 and AAC and each processed VOD as 720p H.264 and Opus, so a VOD shares no bytes with either earlier version.
- The post-live watch page showed `isPostLiveDvr` with `lengthSeconds` above 0 and no `approxDurationMs`. Up to 50 s after the end it still showed `isLive`.
- Each VOD aligned at its replay's offset in one span, so a VOD's time 0 is the replay's time 0, which is sequence 0. The clean recording's +1.08 s is its own `sequence × target` error, the same against the replay. The outage VOD left the outage out as the replay did: 513 s of media, and its `lengthSeconds` fell from the post-live 587 to 513.
- Studio said processing would begin within 24 hours. The pollers paused overnight, so each VOD was processed somewhere between 7 and 19.4 hours after its end. The first processed read dropped `isPostLiveDvr`, kept `lengthSeconds` above 0, added `approxDurationMs` to the adaptive formats, and listed 6 adaptive formats instead of the replay's 16, with 720p among them, so no VOD waited for a higher rendition.
- In Studio's editor, the clean VOD lost its first 30.97 s and the range from 4:00 to 5:00 of its own time. The edit applied within 5.5 minutes of saving, under the same video ID. Until then the watch page still showed the unedited VOD, with no sign of the pending edit. After it, the page showed `lengthSeconds` 506 and `approxDurationMs` 505962, still processed and without `isPostLiveDvr`. The 505.94 s edited VOD aligned at +32.07 s from 0 s and again from 119.7 s, the trim plus the recording's +1.08 s, then at +92.08 s from 208.3 s, so the cut moved broadcast time by 60.01 s. The comparator reported the cut at 239.6 to 301.4 s of broadcast time, about 1.5 s wider at its start than the edit's 241.08 to 301.08 s. The trimmed start lay before the late recording's first segment, so it was not a defect against it.
- An edit replaces the processed VOD under the same video ID, and the watch page shows nothing between the two. [run.rs](../crates/fermata-core/src/promotion/run.rs) saves the first processed VOD and settles, so it never sees an edit made after that save. By the user's decision, Fermata does not watch for such edits: the original VOD and the recording are already kept, and saving again by hand brings an edit in.

### Separate formats, measured on 2026-12-25

P17 selected only the muxed format 95. These results come from public 24-hour streams with DVR on and 5-second segments, with yt-dlp nightly 2026.12.22 and the bundled ffmpeg.

- On all five streams checked, each muxed playlist listed 6 segments, 30 s. Each video-only and audio-only playlist listed 720 segments, 3600 s. With DVR off, OshiArchive's study found 3 segments in the separate playlists. Nobody has measured both kinds on one stream with DVR off.
- yt-dlp ran one ffmpeg with both playlists as inputs and wrote one MPEG-TS file, which stayed readable after a kill.
- The two playlists often opened one segment apart. Without a correction, ffmpeg started both at 0 and put sound and picture up to 5 s out of sync. With `-isync 0` on the second input, a part and its finalized version both kept the source's offset, 4.997 s.
- The bundled ffmpeg copied VP9 into MPEG-TS as a data stream that ffprobe did not recognize as video, so only H.264 formats count. No stream checked listed a VP9 format over HLS.
- In a local check, `-isync 0` closed a 57 s jump in both inputs' timestamps, as an encoder outage leaves, and kept them in sync. `-copyts` left the 57 s in the file, which the sequence clock leaves out.
- A part that caught up with persistent connections could send over 100 segment requests in a second. Runs that peaked at 111 to 131 got 401 from YouTube, and ffmpeg skipped 113 to 540 segments of an input and went on as if nothing had failed. Runs that peaked at 100 or fewer got none. With `-http_persistent 0` the peak was 55, no run got a 401, and a part still caught up at about 70 times real time.
- One failed reload of a playlist is the end of that input, and ffmpeg went on with the other alone. With `-shortest` it ended the file and exited, so the recorder reconnects. Side by side, runs with and without it caught up equally fast, reported progress at the same pace, and held the same media after a kill. When one input ends, the other loses what it holds beyond that point, about one segment.

### Decisions

- **Transport:** yt-dlp with ffmpeg over HLS, as P18 built it. It recorded every broadcast without an error and held the outage in one run. Fermata's own segment fetcher would reach a late recording's start, by DASH fragment or by HLS sequence while YouTube still serves it, but the post-live replay brought that start within 2 minutes of every end.
- **Format:** the video-only and audio-only formats unless the probe says that DVR is off, since only their playlists reach an hour back. An audio recording takes `ba/w` whatever the probe says.
- **Start:** index 0 with DVR on and off. The live edge only lost what index 0 keeps, and the replay or the VOD supplies a start that the playlist no longer lists.
- **Segment hashes:** the recording-to-replay proof keeps decoding sound. The replay is served only over DASH, so no HLS segment of the recording can match it, though every DASH fragment the live and post-live captures shared was byte-identical. The `segments_prove` hook is gone.

[`live/assume.rs`](../crates/fermata-core/src/live/assume.rs) holds each measured choice, so a later measurement that overturns one changes that file and its tests:

- Transport: yt-dlp over HLS with `--hls-use-mpegts`, `--match-filters live_status=is_live`, `--no-wait-for-video`, and `--downloader-args "ffmpeg_i:-http_persistent 0 -live_start_index <n>"`, with `-isync 0` added for the second input, and `ffmpeg_o:-shortest`. Never DASH `--live-from-start`, which ends at the first missing fragment.
- Format: the H.264 video-only and the audio-only HLS formats within the height limit (`bv[vcodec^=avc1]+ba`), written into one MPEG-TS file. With DVR off, or without such a pair, one HLS format that carries both (`b`, or `b` within the height limit, falling back to `w`). An audio recording takes `ba/w` whatever the probe says about DVR.
- Start: index 0, with DVR on or off. The post-live replay or the VOD supplies the start before the playlist's first segment.
- Clock: the HLS media sequence is 0 at the first segment YouTube airs, and broadcast time is sequence × the segment length that the watch page's `targetDurationSec` gives, within 2.5 seconds of the replay's time, with encoder outages left out as the replay leaves them out. Without a sequence a part falls back to ffmpeg's `start:`, then to the wall clock. A measured place more than 60 seconds past the wall clock's time since the start falls back to the wall clock too. So does one more than 60 seconds before what was received less the reconnect's reach, along with the later parts of that run, since the sequence restarted. A reconnect counts back by 1-second segments when the length is unknown, so parts overlap rather than leave holes, though no further than the playlist reaches.
- Reconnects: one on the same video ID is a new part with its own span. A new video ID is a separate item.

P21 relies on the following, each in one place:

- The post-live replay is not byte-identical to the recording, and its time 0 is sequence 0. The recording-to-replay proof decodes both, as [replay.rs](../crates/fermata-core/src/promotion/replay.rs) describes. A late recording sits a second or two off the replay, which fails the proof's clips and leaves the replay to the alignment.
- yt-dlp saves the post-live replay with `--match-filters live_status=post_live --live-from-start --abort-on-unavailable-fragments --concurrent-fragments 8`, as `POST_LIVE` in [ytdlp.rs](../crates/fermata-core/src/youtube/download/ytdlp.rs) says. A watch page that already shows a processed archive skips the replay and saves the VOD, and one that shows it while the replay saves stops that save for the VOD.
- The watch page shows the replay with `videoDetails.isPostLiveDvr`, and a processed archive without it, with `lengthSeconds` above 0 and `approxDurationMs` on its formats, as [watch.rs](../crates/fermata-core/src/promotion/watch.rs) reads it.
- The VOD starts on the sequence clock, at the replay's time 0, and leaves an encoder outage out as the replay does. P17 measured 0 s between them on all three broadcasts. The comparator aligns it either way.

## P18 · Recorder

Built on the P17 assumptions above, before the study ran. Owns [`src-tauri/src/live/`](../src-tauri/src/live/mod.rs), [`crates/fermata-core/src/live/`](../crates/fermata-core/src/live/mod.rs), and live jobs. Follows the `Recording`, `Monitoring`, and `Retention` rows.

- [x] [Probe a scheduled stream](../crates/fermata-core/src/live/watch.rs) from its watch page every 30 seconds from 2 minutes before its scheduled start to 10 minutes after, then every 2 minutes to 60 minutes after, then leave it to the Live tab poll. Probes use the [InnerTube pacer](../crates/fermata-core/src/youtube/pacer.rs). Surprise streams start from the Live tab poll.
- [x] Never start a recording without a fresh probe that says live. A recording started against an ended stream must write nothing.
- [x] [Record into the item folder](../crates/fermata-core/src/live/recorder.rs) as parts that stay readable after a kill. Reconnect after an outage with backfill that overlaps rather than leaves a hole. Keep each reconnect as a part with its own span in the map.
- [x] Treat a private or deleted probe as the end, keep what was received, and start the post-live work. Treat `LOGIN_REQUIRED` without a private message as a probe failure and reconnect.
- [x] Pass cookies to members-only recordings. Never update yt-dlp while a recording runs.
- [x] [Finalize parts](../crates/fermata-core/src/live/finalize.rs) into a version with the map in `item.json`. Report a part that cannot be finalized and keep its bytes.
- [x] [Unit check with a local HLS server fed by ffmpeg](../crates/fermata-core/src/live/tests/mod.rs): late start, outage, restart on the same ID, private ending, kill and relaunch mid-recording, and two concurrent recordings.

P21b takes over from the [hand-off](../crates/fermata-core/src/live/jobs.rs): once a capture ends, the item's `promote` job waits from that moment. A missed stream goes to a media save instead, as the roadmap's `Recording` row says. The `record` job's `detail` says how the capture ended: `ended`, `post_live`, `private`, `deleted`, `finished`, or why it was missed. The item is `provisional` and lists one `recording` version per part, each with its map. The save runner runs `promote` jobs beside saves, since a promotion saves through the same yt-dlp at the same pace. The hand-off [begins](../crates/fermata-core/src/promotion/join.rs) watching from that moment, and one for an item that has no mapped recording ends with nothing to do.

## P19 · Realtime chat

Waits for P17. Owns live chat collection during the stream. Follows the `Attachments` row.

- [x] [Collect chat while the stream runs](../crates/fermata-core/src/youtube/chat/live/mod.rs), with the signed-in transport for members-only and age-gated streams. Write it in the replay chat format, and record gaps with their broadcast-time ranges. P18 calls `Collector::start`, then `finish` or `stop`, and logs each `Polled` as an event.
- [x] When the replay chat arrives, keep the replay as `live_chat.json` and [discard the realtime chat](../crates/fermata-core/src/youtube/chat/live/merge.rs) only when every realtime message ID appears in the replay. Otherwise keep the realtime messages the replay lacks.
- [x] [Unit check with synthesized chat fixtures](../crates/fermata-core/src/youtube/chat/live/tests.rs): an outage, a stream that ends private, a replay missing messages, a message served again across a reconnect, a restart, and members-only chat on a faked signed-in transport.

## P20 · Versions and trash

Waits for P17. Owns the version records in `crates/fermata-core/src/archive/` and the Workspace schema change. Review with `thermos`. Follows the `Layout`, `Retention`, and `Playback` rows.

- [x] [Record](../crates/fermata-core/src/archive/record.rs) each version's kind (`recording`, `post_live`, `vod`, `excerpt`, `download`, `import`), its map for live items, the representative, and the item's `provisional` or `settled` state in `item.json`.
- [x] [Move discarded versions to `trash/`](../crates/fermata-core/src/archive/trash.rs) with their origin, restore them, and delete them after 7 days. Scans list `trash/` with its size. A discard writes the new `item.json` before moving the file, and a crash between the two leaves the file listed and restorable.
- [x] [Migrate the Workspace from schema 5](../crates/fermata-core/src/index/mod.rs). Existing items keep one version with kind `download` or `import`.
- [x] `mise run check:archive` [covers a crash at each step](../tools/archive-check/main.rs) of a discard, a restore, and the 7-day deletion.

## P21 · Promotion

Waits for P18 and P20. Owns the comparison and promotion. Review with `thermos`.

- [x] [Build the fixture corpus](../crates/fermata-core/src/promotion/tests/corpus.rs) first, from generated media: repeated music, the same phrase sung twice, VOD-only digital silence of 3, 10, and 45 seconds, a cut, a reorder, a missing start, overlapping parts, a near-silent stream, and a higher-quality but shorter VOD.
- [x] [Watch an ended stream's watch page](../crates/fermata-core/src/promotion/watch.rs) for the post-live replay and for processing, at most every 5 minutes for the first hour, every 15 minutes to 6 hours, then hourly, within 7 days. P18 calls [`promotion::begin`](../crates/fermata-core/src/promotion/run.rs) when a stream ends, with a `provisional` item whose recording has a broadcast map.
- [x] [Prove the recording-to-replay coverage](../crates/fermata-core/src/promotion/replay.rs) as in [Promotion](#promotion), by decoded sound, as P17 chose.
- [x] Align a VOD to the representative with ffmpeg-decoded low-rate mono audio and anchors that must agree, store the map, and find cuts, reorders, and VOD-only silence. Aim to detect VOD-only silence of 3 seconds or more. The corpus sets the final threshold. Treat a repeated song as matching unless the order really changed.
- [x] [Apply the outcomes](../crates/fermata-core/src/promotion/run.rs) in [Promotion](#promotion), [cut excerpts](../crates/fermata-core/src/promotion/excerpt.rs), and settle the item. Cap the comparison at 2% of the decoded length, at least 60 seconds, and log its time and verdict as an alpha event.
- [x] Every corpus case ends with zero automatic loss: no discarded range that the kept versions lack. [The promotion cases](../crates/fermata-core/src/promotion/tests/flow.rs) check it on the files.

## P22 · Live screens

Waits for P18. Owns live UI. Follows the [design rules](design.md).

- [x] Show upcoming, live, and recording states in the feed and the channel, with the recording's start delay and gaps.
- [x] Show a live item's versions as one bar of broadcast time, colored only by source, without text.
- [x] Settings list `trash/` with its size and let the person restore or empty it.

## R3 acceptance

Run once before tagging R3, on a packaged build with a fresh profile and a disposable Archive, except the alpha.

- [ ] On the test channel, unlisted: record a scheduled stream from its start, a surprise stream started late, a stream with an encoder outage, and a stream that turns private at its end. Each recording settles with its replay or VOD and discards only what the later version proves it holds. The private one keeps its recording as the only copy.
- [ ] Trim and cut one VOD in Studio before Fermata saves it. The VOD becomes the representative although it covers less, the cut range survives as a video excerpt of the recording, and the rest of the recording is discarded.
- [ ] The P21 corpus shows zero automatic loss and a reason for every uncertain verdict.
- [ ] From `alpha:report` on the person's Archive: the live detection delay and request budget per mode, every real broadcast's outcome, and no automatic loss. Revisit the `Monitoring` tray rate.
- [ ] Review every R3 screen with the user.
