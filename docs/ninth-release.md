# R9 delivery checklist

Draft. Read a Japanese broadcast's captions and chat in Korean while it plays, with or without the originals. The [feature map](roadmap.md) holds the settled decisions under `Chat translation`, `Captions` and `Language model`. This plan proposes [changes to them](#decisions-for-the-user), so start no phase before the user approves. Deliver P62-P64, then captions in P65 and chat in P66. P67 adds chat of a broadcast that is still being recorded. R9 can ship without it.

Follow the [design rules](design.md). Use synthetic text in the repo. Run checks on real text only in a disposable Archive and Workspace, and report aggregates only. No phase changes the Archive.

## What the viewer sees

The original is always there first. Korean arrives without a spinner, badge or toast, and a single line without a translation just stays Japanese. When translation as a whole cannot run, the button that turned it on says so.

**Controls.** CC on the video offers `끄기 / 원문 / 한국어 / 원문+한국어`. The `채팅` tab gets one floating button at the bottom, with the icon `translate` and the tooltip `채팅 번역`, that opens `원문 / 한국어 / 원문+한국어`. The two choices are separate, since many viewers want Korean captions beside Japanese chat. Both apply to every video. While Korean is on but cannot run, that button's tooltip reads `번역 모델 받는 중 · 42%`, `번역 준비 중` or `번역 멈춤`, the last with a warning icon. Its popover shows the same line in full.

**Chat line.** `한국어` replaces the text in place and shows the original in a tooltip. `원문+한국어` puts the Korean on its own line under the original in `--fg-2`. Author, badge, amount and emoji look the same in every mode.

**Caption.** `한국어` replaces the original cue. `원문+한국어` keeps the original above the Korean. When the transcript breaks one sentence into several short rows, the Korean of the whole sentence stays up while the original rows pass above it.

| Moment | What happens |
| --- | --- |
| First choice of Korean, no model | The mode is chosen at once and originals stay. The popover stays open and shows `번역 모델 받는 중 · 1.35 GB 중 42%` on a bar. Closing it or going back to the original does not stop the transfer, but the next launch resumes it only while Korean is on. Korean appears by itself when the model is ready. |
| No connection | The button shows `번역 멈춤`. Its popover shows `번역 모델을 받지 못했어요` with `다시 시도`, which tries at once. Videos, captions and chat work as before. |
| Opening a saved video | Lines translated before arrive in Korean with the chat and captions themselves, without a flash of Japanese. Others show the original, then Korean about 2 seconds later while the model loads. The first run ever can take over a minute to prepare the GPU, shown as `번역 준비 중`. |
| Playing | Text ahead of the playhead is already translated, so lines and cues enter in Korean. |
| Seeking | Originals show at once. The cue on screen turns Korean first, then the visible chat from the bottom up. Nothing from the old position arrives late. |
| Scrolling chat back | Rows in view turn Korean, newest first. What the viewer reads does not move when a line above it grows. |
| Fast chat | Every original shows on time. Lines that leave the view before their turn stay Japanese and are not translated later unless scrolled to. |
| CPU-only or slow PC | The same screen. Captions come first, then the newest chat, so some fast chat stays Japanese. No warning appears. |
| One line fails | That line stays Japanese. |
| The runtime fails | Originals stay. The button shows `번역 멈춤`, and its popover `번역을 시작하지 못했어요` with `다시 시도`. |
| Caption source changes | After a transcription or a correction, unchanged sentences keep their Korean and the rest show the original until ready. The source choice in `타임라인` still never changes CC. |
| Singing | Fermata's transcript skips songs it detected, so nothing shows there, as today. Publisher and automatic captions of lyrics translate like talk. Song titles stay as written. |
| Online Watch | Captions translate the same way. There is no chat, as today. |
| Leaving Watch | Waiting work stops. The model leaves memory after 60 seconds without work. |

## What stays as it is

Apply in this order. In the sample, 9,521 of 20,603 messages (46%) needed translation, and only 5,610 of those were distinct.

- **Around the text.** Never translate author names, badges, amounts, membership headlines or `@` mentions. Translate the message in a Super Chat, since it is the longest and most deliberate text in chat.
- **Emoji.** Never send a channel's own emoji. Detach emoji at either end and put them back in order. Split the text at one inside it and translate each side. Only 3 of 9,521 messages need that.
- **Laughter.** Turn a line of only `w`, `ｗ` and `草` into `ㅋㅋㅋ`. Turn the same characters at the end of a line into 2-5 `ㅋ` before the model sees the rest, except a `草` that follows another kanji, as in `薬草`. The model read `草` as grass.
- **Not Japanese.** Leave other chat without a kana letter or a kanji, which covers Korean, Latin, numbers, URLs, kaomoji and `888`. Prolonged sound and voicing marks are not kana letters. Leave a caption row with Hangul and translate any other row that has letters, since the spoken language can be English.
- **Repeats.** Normalize with NFKC, turn line breaks into spaces and trim, then translate each distinct text once. Do not collapse stretched letters. That would save only 3% more.

## How a line is translated

The study below found that context lines, the usual remedy, make this model worse. Of 300 chat lines sent with the 3 lines before them, 24 (8%) came back with extra lines copied or invented. Without context, none did. Use these instead.

- **Whole sentences.** 266 of 690 transcript rows ended mid-sentence. Join a row that does not end in `。！？!?` with the next one when that starts within 1.5 seconds, up to 80 characters and 12 seconds. In a track where fewer than 1 in 10 rows end that way, as in automatic captions, stop at 40 characters or 6 seconds, so Korean neither covers the picture nor runs ahead of the voice. Never join overlapping cues or across a cut or a skipped song. This is the only context a caption gets. Chat gets none.
- **Prompt.** Use the publisher's style template in English through its chat template, without a system prompt. Ask for casual `반말` in chat and friendly `해요체` in captions. Tokenize source text without special tokens, or escape the model's `<｜hy_` markers.
- **Decoding.** Greedy with temperature 0, so the same text gives the same Korean on one device. The publisher recommends sampling at 0.7.
- **Host's name.** The transcript wrote the host's name in kanji, and the model translated it as a common noun in 19 of 19 rows. With the name's Korean reading in the prompt, 19 of 19 were right. Take the introduced words as R8 does and match them with the channel's name by script first. For a kanji word, sample 24 romanizations with fixed seeds and accept only one that equals a Latin word in the channel's name. In the sample 1 of 24 did. A reading that the channel's name does not hold never passes. Do this once per item, for at most 3 words, after on-screen work. Turn the kana or Latin reading into Hangul with a fixed table. Without a match or a transcript, add nothing. A guest's name stays a known gap.
- **Song titles.** Replace a title of at least 3 characters from the item's shown setlist with a token such as `S1`, the first one the line does not already hold, and restore it. A glossary line kept 16 of 24 titles. A token kept 6 of 6.
- **Fixed terms.** Add a term from a short table in code, such as `初見`, `きちゃ`, `歌枠`, `歌ってみた`, `スパチャ`, `同接` or `推し`, only when the line holds it, with the publisher's terminology template.
- **No viewer nicknames.** Only 4 chat lines and 2 transcript rows named one of 818 viewers.
- **Checks.** Reject output that has a kana letter outside a kept title, no Hangul, a line break, more than 3 times the source's characters plus 20, a missing or doubled token, or an output limit hit. Also reject a lost number of 3 or more digits, ignoring commas and runs of `8`, which are applause. Allow 4 output tokens per source character plus 32, at most 512. Retry once with the publisher's plain template, then keep the original.

These checks catch broken output, never a fluent mistranslation. The study's version, which compared every number, flagged 4 of 300 chat lines and 1 of 100 caption rows.

## Scheduling

One translation process, separate from the analysis lane, holds the model while a Korean mode has work. It handles one request at a time. More slots gain nothing here: GPU demand peaks far below one slot's rate, and four slots made a single line about twice as slow.

- **Wanted list.** Watch sends the lines it wants whenever its view, position or mode changes. Each list replaces the last one, which drops stale work without a cancel message. A running request finishes and is cached. Name a chat line by its index, line and message ID, and a caption unit by the revision of the cue list it came from, so a reply never lands on another line after a file changes. The app builds the source text itself. Reads of chat and captions already carry the cached Korean while a Korean mode is on.
- **Order.** First the cue on screen and those starting within 10 seconds. Then the visible chat, newest first. Then captions up to 120 seconds ahead, then chat up to 60 seconds ahead. Pausing keeps this window. Never translate a whole broadcast in advance.
- **Beside the lane.** Song detection, transcription and summaries rest under R6's rule while on-screen work is queued, as they do while capture writes. While translation runs on the CPU, no automatic summary starts. Translation never waits for the lane, and never pauses for capture or downloads. On the CPU it uses 4 threads at below-normal priority.
- **Memory.** Keep both models loaded. They took 1.5 GB of VRAM each on the test PC. Before a start on Vulkan, read the free memory that `--list-devices` prints, and hold one lock from that read until the model is loaded, so two starts never count the same memory. Below 2 GiB, start on the CPU, except that an automatic summary waits until translation unloads. Do not swap the models, since each load costs 2-3 seconds.
- **Failure.** Give a request 30 seconds. After a crash or timeout on Vulkan, continue on the CPU until the process unloads. After a second failure there, stop until `다시 시도` or the next launch.
- **Server flags.** Keep R8's flags, with a context of 2,048 tokens and `--cache-ram 0`. The default prompt cache grew the process from 1.7 to 3.9 GB of memory within 1,100 requests.

**Targets.** With a warm model on the test PC's GPU: a visible line within 0.3 seconds at p95, a screen of 20 lines within 1.5 seconds of a seek, and 99% of cues in Korean when they start, from 30 seconds after a seek. On its CPU: a visible line within 1 second at p95 when nothing else waits, and 95% of cues.

## Cache

One table in the Workspace, outside the Archive and backups.

- **Key.** SHA-256 of the kind (`chat` or `talk`), the normalized source, every name, term and title applied to it, the model's SHA-256 and the integer prompt version. Position, item and device are not part of it. A repeated message or a second viewing costs nothing, and a corrected row, setlist or name misses by itself.
- **Value.** The Korean, or null for a rejected line, which is not tried again until the key changes. Never store a timeout or a crash.
- **Bound.** 500,000 rows, roughly 80 MB or 90 broadcasts like the sample. Drop the oldest 10% when it is full. Reading writes nothing.
- **Rebuild.** Deleting it or starting a fresh Workspace loses nothing. Text turns Korean again as it is watched.

## What was measured

On 2026-12-21 with the pinned llama.cpp `b13368`, a Ryzen 7 5700X (4 threads) and an RTX 5070 Ti, on 300 distinct chat messages and 100 transcript rows from one 74-minute broadcast in the disposable Archive.

- **Model.** [tencent/Hy-MT3-1.8B-GGUF](https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/tree/02969629feae5b30a9c084179517a5de188f8862) publishes `Hy-MT3-1.8B-Q4_K_M.gguf`, 1,348,432,160 bytes, under Apache-2.0, with Japanese and Korean among its 102 languages. `b13368` loads it unchanged. The settled model choice holds.
- **Demand.** Chat brought 1.3 new distinct Japanese lines a second on average, 3.7 in the busiest minute and 7.1 in the busiest 10 seconds. The transcript has 0.16 rows a second.

| One request at a time | Vulkan | CPU, 4 threads |
| --- | --- | --- |
| Load, files cached | 1.6 s | 0.8 s |
| Chat line, p50 / p95 | 37 / 71 ms | 337 / 641 ms |
| Chat lines per second | 25 | 2.7 |
| Transcript row, p50 / p95 | 49 / 123 ms | 413 / 2,080 ms (20 rows) |
| Memory | 1.5 GB VRAM, 1.8 GB working set | 1.9 GB working set |

- **More at once.** On Vulkan with context lines, 4, 8 and 16 slots gave 36, 48 and 68 lines a second against 21 with one, at p95 of 227, 402 and 538 ms against 98. On CPU, 2 slots gave 3.7 lines a second at a p95 of 852 ms.
- **Beside a summary.** While the summary model generated on the same GPU, a chat line took 54 / 113 ms and the summary fell from about 205 to 135 tokens a second. All VRAM in use was 4.1 GB, the desktop's 1.1 GB included.
- **Chat quality.** One reader, an AI model, read 150 of the 300 translations with laughter and terms applied. 21 (14%) had a wrong or misleading meaning, mostly slang, nicknames and very short lines.
- **Caption quality.** The same reader found 17 of 100 rows wrong, 3 of them the host's name and several caused by broken rows or recognition errors. Of 40 joined sentences, 21 read better than their separate rows, 16 the same and 3 worse.

So this model gives the gist of chat well and of talk fairly. It is no substitute for a human translation. Heat, dropped frames, weaker GPUs, CPUs with fewer than 8 cores and a cold shader cache were not measured.

## Decisions for the user

Each one changes or extends a settled row, or settles an open part of the request. Update the rows once approved.

1. **Remember the choice.** Keep both Korean modes across launches. Today CC resets on quit. A viewer who needs Korean needs it every day. The cost is that Fermata loads 1.5 GB into the GPU when such a video opens.
2. **Drop context lines.** The `Chat translation` row asks for context. Use whole sentences, names and terms instead, for the reason above. An ambiguous short line then stays ambiguous.
3. **Live chat needs a new screen.** Fermata collects chat while it records, but a broadcast that airs or records cannot be opened, so no live chat is visible today. P67 opens it for broadcasts Fermata records, with YouTube's own player beside the chat already being collected. It sends no new chat requests. A broadcast that is not being recorded stays closed. Opening those too would mean polling YouTube for every stream watched. It touches capture and playback more than translation, so it comes last. Without it, R9 ships sooner and such chat is readable once the recording ends.
4. **Download on the first choice.** Picking Korean starts the 1.35 GB download and shows its size, as transcripts and summaries do. The alternative is a separate confirm button, one more step that prevents a surprise on a metered connection.
5. **Translate Super Chat text**, and leave its amount and author.
6. **Leave non-Japanese chat alone**, English included. It was 0.5% of the sample.
7. **Publish `translation-v1`** on Fermata Releases. This is public and [separate](#publish-the-model) from every phase.

## P62 · Translation model package

Waits for nothing. Owns new `tools/translation/`, `src-tauri/src/language/package.rs`, `src-tauri/src/asset/`, `src-tauri/src/main.rs` and `crates/fermata-core/src/diagnostics.rs`. Review with `thermos`.

- [ ] Make the summary package's installer serve two packages that differ in kind, manifest name, model ID and release tag. Keep `summary-v1` byte-compatible and its tests unchanged.
- [ ] Build version 1 from the revision and file above, SHA-256 `bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942`, with the upstream `LICENSE.txt` as `LICENSE` and a Fermata `NOTICE.txt` naming the source. Use 1 GiB parts, `translation-<version>.gguf.part-<number>`, a manifest `translation.json` of kind `translation`, schema 1 and model ID `Hy-MT3-1.8B-Q4_K_M`, signed with the music key. Install into app-local `translation/`.
- [ ] Add `Translation` to the download diagnostics. Test an offline first request, a reconnect, a bad part, low disk, and an update that waits while the translator holds its lease.
- [ ] Let `다시 시도` skip the saved backoff, for this package only. Resume an unfinished download at launch only while a Korean mode is on. Test a retry during backoff and a relaunch after going back to the original.
- [ ] Install the local build and load it with the bundled runtime on Vulkan and on CPU.

## P63 · Translator process

Waits for P62's package type. Owns `src-tauri/src/language/`, `crates/fermata-core/src/language.rs`, `crates/fermata-core/src/diagnostics.rs`, the lane in `src-tauri/src/music/detection.rs`, the rests in `src-tauri/src/speech/jobs.rs` and quit handling in `src-tauri/src/media/`. Run `interrogate` on the process and lane boundary first and `thermos` on the diff.

- [ ] Split the runtime so a process can outlive one job. Summaries keep their restart-from-scratch rule. Add a plain-text request beside the JSON one.
- [ ] Run one translator with the replaceable wanted list, its order, the 60-second unload and the [failure rules](#scheduling). Test a list replaced mid-request, 1,000 replacements in a second, quitting during a load, a crash, a hang, a wrong version and no Vulkan device.
- [ ] Make the lane yield as described. Test that a manual summary still finishes while translation has constant work, on Vulkan, on CPU and below 2 GiB of free VRAM.
- [ ] Test two starts at once and the 2 GiB rule with a fake device list.
- [ ] Log each load, device, fallback and unload, and hourly counts of translated, cached, rejected and retried lines. Never log text, keys or names.

## P64 · Translation rules and cache

Waits for P63's plain-text request. Owns new `crates/fermata-core/src/translation/`, `crates/fermata-core/src/transcripts/` and `crates/fermata-core/src/index/`. Review with `thermos`, since it adds a Workspace table.

- [ ] Implement [what stays](#what-stays-as-it-is), sentence joining, names, titles, terms, prompts and checks as pure functions over synthetic fixtures. Cover half-width kana, `草w`, `薬草`, applause, a kaomoji with a voicing mark, emoji at both ends and inside, a title inside another title, text with model markers and a lone `草`.
- [ ] Carry cuts and skipped songs out of CC's cue resolution, which drops them today. Join and place units on the playing clock the way CC places cues. Test a cut, a skipped song, overlapping cues and rolling automatic captions.
- [ ] Derive the host's name once per item and cache it by its inputs. Test a kana name, a Latin name with a kanji form, a guest, an item without a transcript and a channel name of ordinary words.
- [ ] Add the cache with its key and bound. Test eviction, a prompt version change, a corrected setlist, two channels whose hosts' names share a word, a rejected line, and a Workspace opened without the table.
- [ ] Rerun the sample above with the shipped rules and report the same counts in the PR.

## P65 · Korean captions

Waits for P63 and P64. Owns `src/player/player.tsx`, `src/player/player-screen.tsx`, `src/player/transcripts/`, `src-tauri/src/speech/`, `src-tauri/src/ipc/`, `src/desktop/` and the mode setting in `crates/fermata-core/src/index/`. One fresh agent reviews.

- [ ] Add `한국어 / 원문+한국어` to CC with the progress, `번역 준비 중` and `다시 시도` in the same popover, which stays open while the model is missing. Show `번역 멈춤` on the button. Keep the mode in the Workspace once decision 1 is approved.
- [ ] Show joined Korean over its rows. Check fullscreen, a long two-line pair at the smallest player size, a seek into the middle of a joined sentence, a cut and overlapping cues.
- [ ] Test a seek during a request, a source replaced after transcription, a corrected row, the signed-in window, online Watch, a switch in `재생목록` and speed 2x.
- [ ] Confirm that `끄기` and `원문` never start the model or its download.

## P66 · Korean chat

Waits for P65. Owns `src/player/chat/`, `src/player/player-screen.tsx`, `src-tauri/src/chat/`, `src-tauri/src/ipc/` and `src/desktop/`. One fresh agent reviews.

- [ ] Add the `채팅 번역` button and the three modes. Keep the chat's own `현재 재생 위치로` button clear of it.
- [ ] Attach Korean without moving what the viewer reads, both while following and while scrolled back. Test a line that grows above, in and below the view.
- [ ] Send visible rows and the next 60 seconds. Test a hidden `채팅` tab, which stays mounted but asks for nothing, a jump across a chat gap, a replaced chat file and 50 messages in one second.
- [ ] Check paid messages, memberships, emoji and the original's tooltip in light and dark, and with a keyboard and a screen reader.

## P67 · Chat while recording

Waits for P66 and decision 3. Owns `src/player/`, `src/channels/`, `src-tauri/src/chat/`, `src-tauri/src/account/player.rs`, `src-tauri/src/ipc/` and `crates/fermata-core/src/youtube/chat/playback/`. Review with `thermos`, since it reads a file that capture is writing.

- [ ] First check that the public embed plays a stream while it airs, with a permitted sample. Send no start time to it or to the signed-in window, since both seek to 0 today and would leave the live edge. If it does not, use the signed-in window as online Watch does. If neither works, show the chat alone with `YouTube에서 보기`.
- [ ] Open a card that shows `녹화 중` in Watch with the `채팅` and `메모` tabs. Disable CC and the seek-based features.
- [ ] Follow the newest collected message instead of the playback clock, since the embed's delay is unknown. Fermata receives chat about every 10 seconds, so release each batch over at most 10 seconds, and a longer catch-up at once.
- [ ] Read appended lines with their own tail reader in arrival order, up to the last line break. Keep the saved chat's index as it is, since it sorts by time and would renumber lines. Open before the item has a version or the chat a file. Test a torn last line, a gap, a reopened view with older messages, a disconnected Archive and the hand-over to the saved item when recording ends.
- [ ] Record a stream with and without this screen open, and compare missed chat and media segments.

## Publish the model

Not part of any phase. Ask the user first, since a release is public and other installs start to depend on it.

- [ ] After P62 passes with the local build, create the prerelease `translation-v1` on [Fermata Releases](https://github.com/Aporik/Fermata/releases). Upload the parts first and `translation.json` last. Never replace a published part.
- [ ] Install it on a fresh profile. P65 can merge before this. Until then the popover shows the failed download.

## R9 acceptance

Run once before tagging R9 on a packaged build with a fresh profile and a disposable Archive.

- [ ] Choose Korean on a fresh profile while offline, reconnect, interrupt the download and finish it. Then go offline and watch with Korean captions and chat.
- [ ] Meet the [targets](#scheduling) over 10 minutes of the busiest chat with 10 seeks, on Vulkan and with Vulkan disabled. Report the share of visible Japanese lines that turned Korean before leaving the view, with denominators.
- [ ] Repeat with a summary and a transcription running, and during a recording. Require no missed capture segment. Play one 10-minute clip three times with translation off and three times on, and require a median at most 1 percentage point more dropped frames. Report GPU temperature after 30 minutes, peak VRAM and peak working set.
- [ ] Kill the translator during playback on Vulkan. Playback continues, originals stay and Korean resumes on the CPU. Kill it again, see `번역 멈춤` and recover with `다시 시도`. Then start with Vulkan blocked and get Korean from the CPU.
- [ ] Watch the same 10 minutes twice. The second time sends no request to the model.
- [ ] Hash every Archive file before and after a full session, a cache deletion and a rebuild. Nothing changes.
- [ ] Read 200 chat lines and 100 caption sentences from two broadcasts by two different hosts against the originals. Report wrong meanings, wrong names, lost numbers and invented text separately, for the user to judge. Require no text from another line, and no host name translated as a word where the channel's name gives its reading.
- [ ] Search the logs for sample text and names. None appear.

Only the user can check these.

- [ ] Watch a whole broadcast in each Korean mode. Say whether the Korean helps, whether `반말` in chat and `해요체` in captions feel right, and whether the measured share of wrong lines is acceptable.
- [ ] Watch fast chat and seek often. Say whether text jumps or distracts.
- [ ] Follow a live broadcast through P67, a members-only one included.
- [ ] Use Korean on the weakest PC available.
