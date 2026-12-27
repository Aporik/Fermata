# R9 delivery checklist

Read a Japanese broadcast's captions and chat in Korean while it plays, with or without the originals. The [feature map](roadmap.md) holds the settled decisions under `Chat translation`, `Captions` and `Language model`. Deliver P62, P68 for summaries through an API, P63 and P64, then captions in P65 and chat in P66. P67 adds chat of a broadcast that is still being recorded.

Follow the [design rules](design.md). Use synthetic text in the repo. Run checks on real text only in a disposable Archive and Workspace, and report aggregates only. Only P68 changes the Archive, in the summary record's fields for a model behind an API.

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
| Online Watch | Captions and the chat read online translate the same way. Korean of that chat is not saved. |
| Leaving Watch | Waiting work stops. The model leaves memory after 60 seconds without work. |

## What stays as it is

Apply in this order. In the sample, 9,427 of 20,603 messages (46%) needed translation, and only 5,342 texts among them were distinct.

- **Around the text.** Never translate author names, badges, amounts, membership headlines or `@` mentions. Translate the message in a Super Chat, since it is the longest and most deliberate text in chat.
- **Emoji.** Never send a channel's own emoji or a standard one. Detach emoji at either end and put them back in order. Split the text at one inside it and translate each side. Only 10 of 9,427 messages need that. Symbols that show as text, such as `♪` and `☆`, are part of titles and stay in the text.
- **Laughter.** Turn a line of only `w`, `ｗ` and `草` into `ㅋㅋㅋ`. Turn the same characters at the end of a line into 2-5 `ㅋ` before the model sees the rest, except a `草` that follows another kanji, as in `薬草`. A caption row that ends this way ends its sentence. The model read `草` as grass.
- **Not Japanese.** Leave other chat without a kana letter or a kanji, which covers Korean, Latin, numbers, URLs, kaomoji and `888`. Prolonged sound and voicing marks are not kana letters. Leave a caption row with Hangul and translate any other row that has letters, since the spoken language can be English.
- **Repeats.** Normalize with NFKC, turn line breaks into spaces and trim, then translate each distinct text once. Do not collapse stretched letters in what the model gets. That would save only 3% more.
- **Stock phrases.** Give a chat line of nothing but phrases from a short table in code, such as `おつ`, `はーい` or `やったー`, their fixed `반말` without the model. Read `おつかれーー`, `おつおつ` and `おつ！` as the phrase they stretch, repeat or mark. Text with `?` goes to the model. Take a phrase only when it means the same in any broadcast, so not `はい`, `やばい`, `わかる`, `よかったね` or a plain `やった`. Captions have no such table.

## How a line is translated

The study below found that context lines, the usual remedy, make this model worse. Of 300 chat lines sent with the 3 lines before them, 24 (8%) came back with extra lines copied or invented. Without context, none did. Use these instead.

- **Whole sentences.** 266 of 690 transcript rows ended mid-sentence. Join a row that does not end in `。！？!?` with the next one when that starts within 1.5 seconds, up to 80 characters and 12 seconds. In a track where fewer than 1 in 10 rows end that way, stop at 40 characters or 6 seconds, so Korean neither covers the picture nor runs ahead of the voice. Automatic captions can go either way. In the sample 276 of their 922 rows ended a sentence. Never join overlapping cues or across a cut or a skipped song. This is the only context a caption gets. Chat gets none.
- **Prompt.** Use the publisher's style template in English through its chat template, without a system prompt. Ask for casual `반말` in chat and friendly `해요체` in captions. Put a space into anything in the source text that either model would read as a special token.
- **Decoding.** Greedy with temperature 0, so the same text gives nearly always the same Korean on one device. Between two Vulkan runs of 1.8B 6 of 298 chat lines changed, and the cache keeps the first. The publisher recommends sampling at 0.7.
- **Host's name.** The transcript wrote the host's name in kanji, and the model translated it as a common noun in 19 of 19 rows. With the name's Korean reading in the prompt, 19 of 19 were right. Take the introduced words as R8 does and match them with the channel's name by script first. A host may never say the name, so where the channel's name holds a full name in Latin or kana, first take the surname from its first kanji word, by the first two kanji and by all of a word of three. For a kanji word, have the model translate `初めまして、<word>です。` into English with up to 24 fixed seeds and accept only a name that reads the same as a Latin or kana word in the channel's name, or as two neighbours of it. 1.8B wrote the sample's name in 26 of 100 tries at temperature 1. 7B insists on a commoner reading and did in 2, so sample it at temperature 2, where it did in 8. An API lists the readings it knows in one request. A reading that the channel's name does not hold never passes. Do this once per item, for at most 3 introduced words, after on-screen work. Turn the kana or Latin reading into Hangul with a fixed table. Without a match, add nothing. A guest's name stays a known gap.
- **Song titles.** Replace a title of at least 3 characters from the item's shown setlist with a token such as `S1`, the first one the line does not already hold, and restore it. A glossary line kept 16 of 24 titles. A token kept 6 of 6.
- **Fixed terms.** Add a term from a short table in code, such as `こんばんは`, `初見`, `きちゃ`, `歌枠`, `歌ってみた`, `スパチャ`, `同接`, `推し`, `お疲れ様`, `ネタバレ` or `ミュート`, only when the line holds it, with the publisher's terminology template.
- **No viewer nicknames.** Only 4 chat lines and 2 transcript rows named one of 818 viewers.
- **Checks.** Reject output that has a kana letter outside a kept title, no Hangul, a line break, more than 3 times the source's characters plus 20, a missing or doubled token, or an output limit hit. Also reject a lost number of 3 or more digits, ignoring commas and runs of `8`, which are applause. Allow 4 output tokens per source character plus 32, at most 512. Retry once with the publisher's plain template, then keep the original.

These checks catch broken output, never a fluent mistranslation. The study's version, which compared every number, flagged 4 of 300 chat lines and 1 of 100 caption rows.

## Scheduling

One translation process, separate from the analysis lane, holds the model while a Korean mode has work. It handles one request at a time. More slots gain nothing here: GPU demand peaks far below one slot's rate, and four slots made a single line about twice as slow.

- **Wanted list.** Watch sends the lines it wants whenever its view, position or mode changes. Each list replaces the last one, which drops stale work without a cancel message. A running request finishes and is cached. Name a chat line by its index, line and message ID, and a caption unit by the revision of the cue list it came from, so a reply never lands on another line after a file changes. The app builds the source text itself. Reads of chat and captions already carry the cached Korean while a Korean mode is on.
- **Order.** First the cue on screen and those starting within 10 seconds. Then the visible chat, newest first. Then captions up to 120 seconds ahead, then chat up to 60 seconds ahead. Pausing keeps this window. Never translate a whole broadcast in advance.
- **Beside the lane.** Song detection, transcription and summaries rest under R6's rule while on-screen work is queued, as they do while capture writes. While translation runs on the CPU, no automatic summary starts. Translation never waits for the lane, and never pauses for capture or downloads. On the CPU it uses 4 threads at below-normal priority.
- **Memory.** Keep both models loaded. They took 1.5 GB of VRAM each on the test PC. Before a start on Vulkan, take the smaller of the free memory that `--list-devices` prints and the device's memory minus what Windows' `GPU Adapter Memory` counter says every process uses. The printed number alone stayed at 15.1 GiB with another model of 3 GiB loaded. Hold one lock from that read until the model is loaded, so two starts never count the same memory. Below 2 GiB for 1.8B, start on the CPU, except that an automatic summary waits until translation unloads. Do not swap the models, since each load costs 2-3 seconds.
- **Failure.** Give a request 30 seconds. After a crash or timeout on Vulkan, continue on the CPU until the process unloads. After a second failure there, stop until `다시 시도`, another model or the next launch. A wrong build or a reply that cannot be read stops at once. A line that the server refuses stays as it is.
- **Server flags.** Keep R8's flags, with a context of 2,048 tokens and `--cache-ram 0`. The default prompt cache grew the process from 1.7 to 3.9 GB of memory within 1,100 requests.

**Targets.** With a warm model on the test PC's GPU: a visible line within 0.3 seconds at p95, a screen of 20 lines within 1.5 seconds of a seek, and 99% of cues in Korean when they start, from 30 seconds after a seek. On its CPU: a visible line within 1 second at p95 when nothing else waits, and 95% of cues.

## Through an API

Translation can use the [API connection](#p68--api-connection) instead of the local model. The screen, wanted list, order, checks and cache stay the same. These differ.

- **Lines per request.** An answer takes far longer than a local line, so send up to 20 wanted lines at once as numbered data, chat and captions apart, and keep at most 2 requests in flight. Ask for one translation per number. Accept each line on its own. Retry a missing, doubled or rejected line once by itself, then keep the original.
- **What is sent.** Only the wanted lines after [what stays](#what-stays-as-it-is) is removed, and the names, titles and terms that apply. Never send author names, amounts, item IDs or a whole chat.
- **Cache key.** Use the SHA-256 of the service address and model name in place of the model's SHA-256.
- **Rests.** Requests take no lease, video memory or lane time, so analysis and summaries do not rest for them.
- **Failure.** Wait out `Retry-After` on 429, else back off from 2 seconds to 1 minute, and show `번역 멈춤` from the second failure in a row or for a wait over 10 seconds. A refused key, an unknown model, an exhausted balance, a wrong address or a refused request stops until `다시 시도` or a changed connection. When a batch is refused, ask for its lines one by one, unless Watch no longer wants any Korean. Never switch from the API to the local model or back without the person, since one sends text out and the other starts a download.

The speed targets apply to the local 1.8B only.

## Cache

One table in the Workspace, outside the Archive and backups.

- **Key.** SHA-256 of the kind (`chat` or `talk`), the normalized source, every name, term and title applied to it, the model's SHA-256 and the integer prompt version. Position, item and device are not part of it. A repeated message or a second viewing costs nothing, and a corrected row, setlist or name misses by itself.
- **Value.** The Korean, or null for a rejected line, which is not tried again until the key changes. Never store a timeout or a crash.
- **Bound.** 500,000 rows, roughly 60 MB or 90 broadcasts like the sample. Drop the oldest 10% when it is full. Reading writes nothing.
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

**Shipped rules.** P64 reran both sets the same day. Counts are one AI reader's, who knew the model.

| | 1.8B | 7B |
| --- | --- | --- |
| Rejected chat lines / caption rows | 0 of 298 / 0 of 100 | 0 of 298 / 0 of 100 |
| Chat, wrong or misleading | 20 of 150 | not read |
| Captions, wrong or misleading | 10 of 100 | not read |
| Rows with the host's name right | 19 of 19 | 19 of 19 |
| Title tokens kept | 48 of 48 | 48 of 48 |

Of 40 joined sentences by 1.8B, 24 read better than their separate rows, 16 the same and none worse. `こんばんは` came back as "it is evening" in every line until it became a term.

So this model gives the gist of chat well and of talk fairly. It is no substitute for a human translation. Heat, dropped frames, weaker GPUs, CPUs with fewer than 8 cores and a cold shader cache were not measured.

**Hy-MT3 7B.** The same day, one AI reader compared it blind with 1.8B on 150 random chat lines and 100 rows of the same broadcast, in random order without model names. Its counts for 1.8B differ from the first reader's.

| | 1.8B | 7B |
| --- | --- | --- |
| Chat, wrong or misleading | 27 of 150 | 14 of 150 |
| Captions, wrong or misleading | 14 of 100 | 9 of 100 |
| Chat line on Vulkan, p50 / p95 | 40 / 74 ms | 78 / 201 ms |
| Chat lines per second on Vulkan, alone / beside an E4B summary | 21-23 / 15 | 8-10 / 6.5 |
| Chat lines per second on 4 CPU threads | 2.7 | 0.57 |
| VRAM | 1.5 GB | 5.3 GB |

7B keeps up with the busiest minute even beside a summary, where all VRAM in use was 10.0 GB. It cannot on the CPU. Its prompt uses other special tokens than 1.8B's, and one line ran on to the output limit.

**Acceptance run.** On 2026-12-21 on the same PC with packaged builds, a fresh profile and three broadcasts: A, the 74 minutes above, and two talks by other hosts, B (58 minutes) and C (71 minutes). Each run played the busiest 10 minutes of chat with 10 seeks, beginning with an empty cache and an unloaded model. A cue counts from 30 seconds after a seek.

| | Lines in Korean before leaving | Line, 3 s after a seek, p95 | Slowest screen after a seek, warm | Cues in Korean at the start |
| --- | --- | --- | --- | --- |
| A on Vulkan | 1,029 of 1,050 (98.0%) | 0 ms | 0.7 s | 21 of 21 |
| B on Vulkan | 3,095 of 3,121 (99.2%) | 0 ms | 0.8 s | 77 of 77 |
| A on Vulkan, summaries and transcriptions running | 1,110 of 1,118 (99.3%) | 0 ms | 0.5 s | 22 of 22 |
| C on Vulkan, 5 minutes during a recording | 1,556 of 1,583 (98.3%) | 0 ms | 1.0 s | 7 of 7 |
| A on the CPU | 1,089 of 1,122 (97.1%) | 0 ms | 1.3 s | 23 of 23 |
| B on the CPU | 1,924 of 3,196 (60.2%) | 1.6 s | 6.5 s | 78 of 78 |

- **After a cold start.** Unloaded, the model needs 2-3 seconds, and the first screen took up to 3.9 seconds on Vulkan and 8.3 on the CPU. Most misses on Vulkan are such screens. From launch to the first Korean line took 4.4-4.5 seconds in 3 launches with a warm shader cache. One warm screen of A on Vulkan was not timed.
- **Archive.** All 3,009 files kept their hashes through the session, a deleted cache and a rebuilt Workspace.
- **Load.** One 10-minute clip dropped 0 of about 36,000 frames in each of 3 runs with translation off and 3 on. After 30 minutes of translation the GPU was at 37 C, 49 at most, with 3.4 GB of VRAM in use by everything. Beside summaries and transcriptions it peaked at 65 C, 7.1 GB of VRAM and 8.2 GB of working set for the app and all its processes, and 40 of 38,636 frames dropped. All 3 summaries and 3 transcriptions finished.
- **Recording.** 415 seconds of a public live stream, recorded signed out while C played, had no gap in picture or sound. In 50 seconds of its live chat, 215 of 220 visible Japanese lines turned Korean.
- **Quality.** One AI reader, which knew the model, read 100 random chat lines and 50 caption sentences each of B and C.

| | Chat, of 200 | Captions, of 100 |
| --- | --- | --- |
| Wrong or misleading meaning | 32 | 11 |
| Wrong name | 10 | 4 |
| Lost number | 0 | 0 |
| Invented text | 1 | 0 |

- **Common chat.** Several wrong lines are cries and thanks that the model takes literally, such as `やったー`, `はーい`, `お疲れ様` and `ネタバレ`.
- **Host's name.** B's host never says the name, and the first build misread it in all 31 chat lines and both sentences that hold it. With the surname taken from the channel's name, both sentences and 34 of 35 chat lines are right.
- **Summary models.** E4B and E2B summarized both talks. The same reader judged 35 random sentences per model and talk without seeing the model, though it had seen a few of B's before.

| | E4B | E2B |
| --- | --- | --- |
| Wrong or unsupported, B and C | 6 and 3 of 35 | 10 and 8 of 35 |
| Wrong name only, B and C | 1 and 3 | 1 and 3 |
| Unnatural Korean, B and C | 1 and 1 | 3 and 2 |
| Wrong sentences in the overview, B and C | 1 of 4 and 1 of 3 | 2 of 4 and 0 of 4 |
| Seconds per media hour on Vulkan, B and C | 53 and 61 | 35 and 42 |

E4B took 11.7 minutes per media hour on 4 CPU threads for B. E2B wrote Arabic letters into two of C's words. The difference supports E4B as the recommendation.

**Stock phrases and more terms.** On 2026-12-21, 1.8B on Vulkan translated chat of A, B and C before and after the table of phrases and the terms added with it. They were chosen from the first half of each broadcast and general usage. The counts below are from the second halves, on lines not used to choose. The AI reader that wrote the table judged each translation in random order without a label, but could recognize its own phrases. Half of the first two rows were judged before `はやい`, `またね` and `ばいばい` joined the table, and the counts do not credit those.

| Wrong or misleading | Before | After | Got worse |
| --- | --- | --- | --- |
| 600 random messages, 200 of each broadcast | 114 | 89 | 0 |
| 240 distinct lines whose handling changed | 74 | 3 | 0 |
| 79 longer lines that hold a new term | 63 | 7 | 1 |
| 4 caption sentences that hold a new term | 4 | 0 | 0 |

- **What went wrong.** `おつ`, `ただいま`, `おめ`, `はーい` and `やったー` came back as other words, and `ネタバレ` and `ミュート` as sounds. Most errors that remain are names, slang and short lines without a stock phrase.
- **Without the model.** Of 35,611 chat lines that change in Korean, 28% now need no model, up from 9%. That is 46%, 25% and 15% of A, B and C. In the busiest 10 minutes of B, the lines that need it fell from 2,962 to 2,063 and the distinct texts among them from 2,108 to 1,713. The CPU run was not repeated.
- **Dropped.** `配信者` as a term fixed no wrong line and made one worse.

**Through the translator.** P63 timed its lists on a 20,604-line chat with [this harness](../src-tauri/src/language/translator/harness.rs) and a release build: 98 lines one by one, 21 screens of 20 lines and 12 screens' cues after a seek, then 75 seconds of playback from the busiest minute on. The summary model beside it wrote without a rest, which the app never lets it do.

| p95 | Visible line | 20 lines after a seek | Cues after a seek |
| --- | --- | --- | --- |
| Target on the GPU / CPU | 300 / 1,000 ms | 1,500 ms / none | none |
| 1.8B on Vulkan | 86 ms | 849 ms | 349 ms |
| 1.8B on Vulkan beside E4B | 152 ms | 1,512 ms | 680 ms |
| 1.8B on the CPU, two runs | 1,072 and 1,116 ms | 8,349 and 8,467 ms | 4,308 and 4,405 ms |
| 7B on Vulkan | 267 ms | 2,431 ms | 1,139 ms |
| 7B on Vulkan beside E4B | 403 ms | 3,601 ms | 1,778 ms |
| E4B behind a loopback API, without reasoning | 151 ms | 2,988 ms | 1,722 ms |

All 8 or 9 cues that started after the first 30 seconds were in Korean in every run. So few cues cannot prove 99%, which R9 acceptance measures. The CPU misses its target for a visible line by 7 to 12%, on long lines. A service whose model reasons first took 1.2 to 3.2 seconds for a median line.

## P62 · Models from Hugging Face

Waits for nothing. Owns `src-tauri/src/language/package.rs` and its successor, `src-tauri/src/asset/`, `src-tauri/src/main.rs`, `src-tauri/src/ipc/`, `src/desktop/`, `src/settings/`, `tools/summary/` and `crates/fermata-core/src/diagnostics.rs`. Review with `thermos`.

- [x] Replace the signed multi-part summary package with a catalog in the app, as the `Language model` row describes. Pin repository, revision, file, size and SHA-256 of the three summary models and the translation model. Delete the manifest, part and assembly code and `tools/summary/`. Leave the signed music and speech packages alone.
- [x] Resume an interrupted file with a range request against the same revision. Hash the whole file before activation. Test an offline first request, a break at the middle and at the last byte, a server that ignores the range, a wrong hash, a 404, a 429 with `Retry-After`, low disk and a relaunch.
- [x] Offer the summary model in Settings with its size and the memory it needs, and mark the one recommended for this PC. Test each side of the recommendation's bounds, a PC without Vulkan and a device list that fails.
- [x] Change the model while its download runs, while a summary runs and while another file is half done. A run keeps the model it opened. Delete the replaced file once the new one is installed and no run holds it.
- [x] Let `다시 시도` skip the saved backoff for the translation model. Resume its unfinished download at launch only while a Korean mode is on. Test a retry during backoff and a relaunch after going back to the original.
- [x] Add `Translation` to the download diagnostics.
- [x] Download each of the four files from Hugging Face into a disposable profile and load it with the bundled runtime on Vulkan. Load E4B and the translation model on CPU too.

## P63 · Translator process

Waits for P62's catalog and P68's connection. Owns `src-tauri/src/language/`, `crates/fermata-core/src/language.rs`, `crates/fermata-core/src/diagnostics.rs`, the lane in `src-tauri/src/music/detection.rs`, the rests in `src-tauri/src/speech/jobs.rs` and quit handling in `src-tauri/src/media/`. Run `interrogate` on the process and lane boundary first and `thermos` on the diff.

- [x] Split the runtime so a process can outlive one job. Summaries keep their restart-from-scratch rule. Add a plain-text request beside the JSON one.
- [x] Run one translator with the replaceable wanted list, its order, the 60-second unload and the [failure rules](#scheduling). Test a list replaced mid-request, 1,000 replacements in a second, quitting during a load, a crash, a hang, a wrong version and no Vulkan device.
- [x] Make the lane yield as described. Test that a manual summary still finishes while translation has constant work, on Vulkan, on CPU and below 2 GiB of free VRAM.
- [x] Add Hy-MT3 7B to the catalog with its own chat template and marker escaping. It runs on Vulkan only. Below 6 GiB of free VRAM, after a failed start or without Vulkan it does not move to the CPU, but shows `번역 멈춤` with the reason and keeps the originals.
- [x] Test two starts at once and both memory rules with a fake device list.
- [x] Send the wanted list through the API connection as [described](#through-an-api). Test a list replaced during a request, a missing, doubled and extra number, 401, 429 with `Retry-After`, a lost network and a changed connection. Prove that neither side ever starts the other.
- [x] Log each load, device, fallback and unload, and hourly counts of translated, cached, rejected and retried lines. Never log text, keys or names.

**For P65 and P66.** [`translator/commands.rs`](../src-tauri/src/language/translator/commands.rs) holds what Watch calls.

- `subscribeTranslation` reports the state and Korean as it arrives. The last subscriber gets it all.
- In a Korean mode, call `translatedCaptions` in place of `originalCaptions`, and `translatedChat` beside each read of chat lines. A read and an event can cross, so merge both into one map by revision and sentence, or by index, line and message ID.
- Chat that is still recorded has no index. Its lines are byte places in the file, so read it with `translatedLiveChat` and name them in `wantChat` as `live`. Its events carry a null index.
- Call `wantCaptions` and `wantChat` after every seek, scroll, mode or file change, and about every second while playing. Each call replaces the last. Send null when that mode is off, the tab is hidden or Watch closes, and drop the map then.
- At launch call `prepareTranslation` only while a Korean mode is on. `다시 시도` calls `retryTranslation`.
- Settings calls `languageModels`, `downloadLanguageModel`, `cancelLanguageModel`, `removeLanguageModel`, `chooseLanguageModel`, `chooseLanguageApi` and `connectLanguageApi` with `translation`, as `요약 모델` does with `summary`. Disable a model that names what it `lacks`.

## P64 · Translation rules and cache

Asks through its own `Writer` trait, which P63 implements. Owns new `crates/fermata-core/src/translation/`, `crates/fermata-core/src/transcripts/` and `crates/fermata-core/src/index/`. Review with `thermos`, since it adds a Workspace table.

- [x] Implement [what stays](#what-stays-as-it-is), sentence joining, names, titles, terms, prompts and checks as pure functions over synthetic fixtures. Cover half-width kana, `草w`, `薬草`, applause, a kaomoji with a voicing mark, emoji at both ends and inside, a title inside another title, text with model markers and a lone `草`.
- [x] Carry cuts and skipped songs out of CC's cue resolution, which drops them today. Join and place units on the playing clock the way CC places cues. Test a cut, a skipped song, overlapping cues and rolling automatic captions.
- [x] Derive the host's name once per item and cache it by its inputs. Test a kana name, a Latin name with a kanji form, a guest, an item without a transcript and a channel name of ordinary words.
- [x] Add the cache with its key and bound. Test eviction, a prompt version change, a corrected setlist, two channels whose hosts' names share a word, a rejected line, and a Workspace opened without the table.
- [x] Rerun the sample above with the shipped rules and report the same counts in the PR.

## P65 · Korean captions

Waits for P63 and P64. Owns `src/player/player.tsx`, `src/player/player-screen.tsx`, `src/player/transcripts/`, `src-tauri/src/speech/`, `src-tauri/src/ipc/`, `src/desktop/` and the mode setting in `crates/fermata-core/src/index/`. One fresh agent reviews.

- [x] Add `한국어 / 원문+한국어` to CC with the progress, `번역 준비 중` and `다시 시도` in the same popover, which stays open while the model is missing. Show `번역 멈춤` on the button. Keep the mode in the Workspace.
- [x] At launch call `prepareTranslation` only while a Korean mode is on.
- [x] Show joined Korean over its rows. Check fullscreen, a long two-line pair at the smallest player size, a seek into the middle of a joined sentence, a cut and overlapping cues.
- [x] Test a seek during a request, a source replaced after transcription, a corrected row, online Watch, a switch in `재생목록` and speed 2x.
- [x] Offer `번역 모델` in Settings, Hy-MT3 1.8B, 7B or `API`. Mark 1.8B `추천`. Disable 7B without a Vulkan device of at least 8 GB. With `API`, choosing Korean downloads nothing. Without a working connection the popover says so and links to Settings.
- [x] Confirm that `끄기` and `원문` never start the model or its download, and send nothing.

## P66 · Korean chat

Waits for P65. Owns `src/player/chat/`, `src/player/player-screen.tsx`, `src-tauri/src/chat/`, `src-tauri/src/language/translator/`, `src-tauri/src/ipc/` and `src/desktop/`. One fresh agent reviews.

- [x] Add the `채팅 번역` button and the three modes. Keep the chat's own `현재 재생 위치로` button clear of it.
- [x] Attach Korean without moving what the viewer reads, both while following and while scrolled back. Test a line that grows above, in and below the view.
- [x] Send visible rows and the next 60 seconds. Test a hidden `채팅` tab, which stays mounted but asks for nothing, a jump across a chat gap, a replaced chat file and 50 messages in one second.
- [x] Translate the chat of a broadcast being recorded too. `wantChat` and `translatedChat` name lines of a saved chat's index, which live chat lacks, so let them take its byte places as well.
- [x] Check paid messages, memberships, emoji and the original's tooltip in light and dark, and the button with a keyboard.
- [ ] Check them with a screen reader.

## P67 · Chat while recording

Built before P66, since it needs no translation. Owns `src/player/`, `src/channels/`, `src-tauri/src/chat/`, `src-tauri/src/account/player.rs`, `src-tauri/src/ipc/` and `crates/fermata-core/src/youtube/chat/playback/`. Review with `thermos`, since it reads a file that capture is writing.

- [x] First check that the public embed plays a stream while it airs, with a permitted sample. Send no start time to it or to the signed-in window, since both seek to 0 today and would leave the live edge. If it does not, use the signed-in window as online Watch does. If neither works, show the chat alone with `YouTube에서 열기`.
- [x] Open a card that shows `녹화 중` in Watch with the `채팅` and `메모` tabs. Disable CC and the seek-based features.
- [x] Follow the newest collected message instead of the playback clock, since the embed's delay is unknown. Fermata receives chat about every 10 seconds, so release each batch over at most 10 seconds, and a longer catch-up at once.
- [x] Read appended lines with their own tail reader in arrival order, up to the last line break. Keep the saved chat's index as it is, since it sorts by time and would renumber lines. Open before the item has a version or the chat a file. Test a torn last line, a gap, a reopened view with older messages, a disconnected Archive and the hand-over to the saved item when recording ends.
- [x] Record a stream with and without this screen open, and compare missed chat and media segments.

## P68 · API connection

Waits for P62's model choice and comes before P63. Owns new `src-tauri/src/language/api.rs`, `src-tauri/src/language/`, `crates/fermata-core/src/language.rs`, `crates/fermata-core/src/summaries/`, `crates/fermata-core/src/archive/summary/`, `src-tauri/src/ipc/`, `src/desktop/`, `src/settings/` and `crates/fermata-core/src/diagnostics.rs`. Review with `thermos`.

- [x] Add one connection of address and optional key that speaks OpenAI's chat completions, so hosted services and local servers such as Ollama and LM Studio both work. Keep a model name for each purpose. `연결 확인` lists the server's models, sends one short synthetic request and learns which output limit field and structured output the server accepts. Without structured output, put the schema in the prompt and rely on the existing checks.
- [x] Keep the key encrypted for the Windows user in app-local data. Never return it to the page or put it in a log, an error, the Archive or a backup. Require HTTPS except on loopback and private network addresses. Follow no redirect. Test a redirect to another host, an address with credentials, and an error body that repeats the key.
- [x] Offer `API` beside the local models under `요약 모델`. Choosing it downloads nothing and deletes no installed model. It is off until the person chooses it.
- [x] Run the same prompts, checks, retries and citations as the local model. Size the input without a tokenizer, conservatively, and leave room for a model that reasons before it answers. Test cancellation during a request, a timeout, a cut-off answer, prose around the JSON and a refusal.
- [x] Write the [record's API form](eighth-release.md#archive-records). Test that a local record keeps its bytes, that an API record reads in a fresh Workspace without a connection, and that a mixed one is refused. Run `mise run check:archive`.
- [x] Summarize one synthetic and one disposable broadcast end to end through a local server that speaks the same protocol, `llama-server` included.

## R9 acceptance

Run once before tagging R9 on a packaged build with a fresh profile and a disposable Archive.

- [x] Choose Korean on a fresh profile while offline, reconnect, interrupt the download and finish it. Then go offline and watch with Korean captions and chat.
- [ ] Meet the [targets](#scheduling) over 10 minutes of the busiest chat with 10 seeks, on Vulkan and with Vulkan disabled. Report the share of visible Japanese lines that turned Korean before leaving the view, with denominators.
- [x] Repeat with a summary and a transcription running, and during a recording. Require no missed capture segment. Play one 10-minute clip three times with translation off and three times on, and require a median at most 1 percentage point more dropped frames. Report GPU temperature after 30 minutes, peak VRAM and peak working set.
- [x] Kill the translator during playback on Vulkan. Playback continues, originals stay and Korean resumes on the CPU. Kill it again, see `번역 멈춤` and recover with `다시 시도`. Then start with Vulkan blocked and get Korean from the CPU.
- [x] Watch the same 10 minutes twice. The second time sends no request to the model.
- [x] Hash every Archive file before and after a full session, a cache deletion and a rebuild. Nothing changes.
- [ ] Read 200 chat lines and 100 caption sentences from two broadcasts by two different hosts against the originals. Report wrong meanings, wrong names, lost numbers and invented text separately, for the user to judge. Require no text from another line, and no host name translated as a word where the channel's name gives its reading.
- [x] Search the logs for sample text and names. None appear.
- [x] Compare E4B with E2B on two or three talk-heavy broadcasts by other hosts. The [first comparison](roadmap.md#evidence-to-gather-before-expanding-scope) read one singing broadcast.

Only the user can check these.

- [ ] Summarize and translate through a service you use, with your own key. Compare quality, delay and cost with the local models.
- [ ] Watch a whole broadcast in each Korean mode. Say whether the Korean helps, whether `반말` in chat and `해요체` in captions feel right, and whether the measured share of wrong lines is acceptable.
- [ ] Watch fast chat and seek often. Say whether text jumps or distracts.
- [ ] Follow a live broadcast through P67, a members-only one included.
- [ ] Use Korean on the weakest PC available.
