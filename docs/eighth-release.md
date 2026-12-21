# R8 delivery checklist

Draft. Watch with original captions, follow one broadcast through songs and talk, then move between broadcasts or return to a saved moment. The [feature map](roadmap.md) holds the product decisions. Deliver P56 first, P57-P59 together for the timeline, then P60 and P61. R9 adds Korean captions alongside chat translation.

Follow the [design rules](design.md). Use synthetic material in the repo. Run listening checks only on permitted material in a disposable Archive and Workspace. Report aggregates only. Keep every check that protects Archive data.

## Archive records

Reserve `summary-generated.json` beside `item.json` against attachment names. Write only a complete format 2 result, atomically and without history. Only a successful manual `다시 생성` replaces a readable result. R8 has not shipped, so keep no reader for format 1: scans report it as an unknown format. Report malformed, unknown or wrong-item records on scan and refuse to replace them.

- **Record.** UTF-8 JSON `{format, item, input, source, model, prompt, decoding, runtime, created, overview, topics, segments}`. All fields are required except as specified below. `format` is the integer 2, `item` the permanent item ID and `input` the representative version ID at the start. `created` is RFC 3339 UTC. SHA-256 values are lowercase hex.
- **Source.** `source` is `{name, sha256, revision, edits}`. When `name` is `generated`, `sha256` covers the bytes of `transcript-generated.json` (null for the person's rows alone), `revision` is the integer revision of `transcript.json` (0 before the first edit) and `edits` the SHA-256 of the person's segments. Hash a compact UTF-8 JSON array of `[id, start_ms, end_ms, version, text]` in file order, with integer milliseconds, null for the item clock and `[]` without edits. Use the revision for provenance and both hashes for staleness so choosing another source alone changes nothing. For captions, `name` is the attachment file name and `sha256` covers its bytes. Omit `revision` and `edits` for captions.
- **Run.** `model` is `{id, version, sha256}` of the [catalog entry](../src-tauri/src/language/catalog.rs) that the run opened, with its integer version and the GGUF's hash. `prompt` is the integer version of the prompts, schemas and reply repairs, initially 4. `decoding` is `{temperature, top_k, top_p, seed, context_tokens, segment_tokens, overview_tokens}` with actual settings, initially `0, 1, 1, 42, 8192, 1000, 1000` respectively. `runtime` is `{tag, device}` with the llama.cpp release tag and `vulkan` or `cpu` for the successful attempt.
- **Run through an API.** From [R9](ninth-release.md#p68--api-connection), a model behind an API has no file to hash. Then `model` is `{id}` with the name sent, `runtime` is `{service}` with the address's host name alone, and `decoding` holds the three token limits and only the sampling fields that were sent. A record has either all local fields or this form.
- **Talk.** `segments` is a nonempty array in time order. Each `{id, start, end, heading, sentences}` has its one-based array position as integer `id`, a short heading and a nonempty array of `{text, evidence}`. Join the Korean sentences in order as one detailed paragraph. Segment bounds span the first start through the latest end of its input rows, including uncited rows. All ranges use item-clock seconds at millisecond precision, start inclusive and end exclusive, with `0 ≤ start < end`.
- **Citation.** Each sentence has one `evidence` object `{version, start, end, rows}`. The named saved version covered the entire range at generation. The range runs from the earliest start to the latest end of the nonempty consecutive rows, within the segment, at most 60 seconds including pauses.
- **Rows.** `rows` holds the cited rows in order, each `{kind, id, start, end, text}` with the same clock and the exact original text. For `segment` and `cue`, `id` is the one-based position in that source's generated segments or parsed R7 cues before hiding or placement. For `edit` it is the person's segment UUID. Resolve these IDs only within the recorded source revision and hashes.
- **Overview.** `overview` is an array of 2-4 Korean sentence strings. `topics` is a nonempty ordered array of `{label, segments}` with distinct labels and a nonempty list of distinct segment IDs in timeline order. IDs are local to this result. All text must be nonblank. Keep no model row indexes, prompts, intermediate drafts, song rows or translations.
- **Workspace only.** Keep settings, jobs, progress, model transfer state and disposable R6 analysis here. A copied Archive needs none of them to read the saved timeline and evidence.

## From rows to a timeline

1. Freeze one original source under **Captions** in the roadmap, its edits, the input version and the placed song ranges. Keep P50's continuous passages. Omit hidden and blank rows. Never cross skipped singing, an unplaced row, a cut, a clock or sound version change. Require playable sound throughout each cited passage.
2. Use [R6 tracks](sixth-release.md#tracks) on the playing clock to bound talk on singing streams. Take the union of placed song ranges and skipped singing as barriers. Keep repeated performances separate for display. Never cut a quote to fit a boundary. Before making segments, also split at each row longer than 60 seconds. Keep these rows and rows straddling a barrier on the timeline with their times and original text, outside generation. Never join across them. Without any eligible rows, disable generation and leave any saved result untouched. Without songs, use the whole continuous passage. For stretches longer than 5 minutes, split at the longest pause between rows that reaches 3-5 minutes from the start, breaking ties by its end nearest 4 minutes, then earlier. Without a pause use the row boundary nearest 4 minutes. Keep short stretches between songs and short tails, except that a segment with fewer than 40 letters and digits stays original text outside generation when another segment has at least 40. Never feed the same row twice.
3. **Pass 1.** Show consecutive rows as one line while the line has fewer than 30 letters and digits, the next row starts within 1.5 seconds and the line stays within 60 seconds. Number the lines from 1. Ask in Korean for `{sentences: [{first, last, text}], keywords}` under a JSON grammar that offers each `first` only the `last` values within 60 seconds, so the model picks lines before writing. Allow one sentence per started 75 letters and digits, 1-10 per segment, and 1-2 keywords. Each text is one sentence with a Hangul letter and no kana. Only `first` and `last` identify evidence, inclusive line numbers within this segment in ascending order or equal. Fermata copies every row of those lines with its ID, exact words, bounds and version from the snapshot. Never shorten a row to satisfy the cap. Join with `, ` the keywords that a sentence mentions and that do not fit any broadcast, such as `방송` or `감사`, as the heading. Without any, use the first keyword.
4. **Pass 2.** Send numbered paragraphs without headings for the overview and 1-6 topics, at most one per paragraph. Validate counts and every link against the supplied IDs. Then join topics with one label, keep only links whose paragraph mentions the label and drop topics left without a link or that fit any broadcast. Keep them all when none would remain. When the whole input cannot fit, summarize consecutive batches, then combine their overviews in further requests. Take the topics from all batches in turn, up to 6, and show them in timeline order. Require each reduction to shrink the batch count. Keep the original paragraphs and evidence unchanged.
5. Treat all input as data, escaping turn delimiters. Count the formatted prompt including retry instructions and reserve the full output budget per request. Split oversized pass 1 input earlier between rows into consecutive segments. Fail if even one row cannot fit. Retry an invalid response once with the same data and numbering. When the retry is also invalid, keep its valid sentences, keywords and topics, else those of the first response, where at least one sentence and keyword of a segment, or two sentences and a topic of an overview, remain. A segment without them stays original text, as short ones do. At most a tenth of the segments, rounded down, or one if that is more, can stay so, and never the only one. Beyond that fail the job, as on a failed reduction or any output limit hit, even with parseable JSON. Leave the previous result intact.
6. Keep the first repeated sentence when wording, ignoring case, spaces and punctuation, and evidence match. Flag near duplicates sharing a row at P53's Dice threshold of 0.5 over adjacent letter and digit pairs ignoring case, spaces and punctuation. Count them for review. Distinct sentences can cite the same rows, and a repeated phrase elsewhere can be a separate event. Drop and count a sentence that does not end in `니다`, or that has at most 35 letters and digits and only says that someone spoke, greeted, thanked or reacted. Keep at least one sentence per segment. Drop such overview sentences too, uncounted, while two remain. Remove a leading `진행자는` or `진행자가`. Order a segment's sentences by their evidence.
7. Send the first 100 characters of the item's title on one line with both passes as data. Match the channel's name with words introduced as `Xです` and similar in the first 5 minutes of talk. A word matches when it is a word of the name or the second of two script runs in one. Ordinary words of channel names, such as `チャンネル`, `ライブ` and `部屋`, never match. Otherwise ask the model once for the Latin reading of up to 8 such words and match readings against the name's Latin words. Show a matched word, and its runs of one script, as `私` in prompts. Also show `歌ってみた` as `カバー動画`, `歌枠` as `カラオケ配信` and `スパチャ` as `スーパーチャット`. Evidence keeps the original text. The title and channel never make a summary stale.
8. Before saving, recheck the input, named source content, song barriers, segment coverage and every citation against the current item. Discard changed input. On later reads check the recorded source for staleness and resolve each citation independently under **Summaries**. Keep saved segment bounds and topic targets even if R6 analysis disappears or the setlist changes. Never attach old prose to newly computed windows by ordinal.

## Delivery order

P50-P55 describe the first implementation. P57 replaces P50's record shape. P58 supersedes P53's claim extraction and selection and updates P54 progress. P59 replaces the P55 tabs and keeps citation playback. P60 and P61 ship together so the playlist never adds a fifth tab in a release. Keep the runtime, package, lane, publication safeguards and sound checks below.

## P50 · Summary records

Owns `crates/fermata-core/src/archive/` and `src/index/` in that crate. Review with `thermos` and run `mise run check:archive`.

- [x] Save, scan and reopen the approved record. Test a name collision, a malformed record, a mismatched item, a source edit during a run, an interrupted replacement and a copied Archive without models.
- [x] Check stale detection after a correction, a hidden row, a rerun with the same row count and a replaced caption file. Promote a live recording and replace a non-live representative with a cut version. Check each citation against the original sound and a missing range.

## P51 · Local runtime

Waits for nothing. Owns the sidecar pins, installer, notices, new `src-tauri/src/language/` and the request contract in `crates/fermata-core/src/language.rs`. Run `interrogate` on the process boundary first and `thermos` on the diff.

- [x] Use the official llama.cpp Windows x64 Vulkan build. Pin [`b13368`](https://github.com/ggml-org/llama.cpp/releases/tag/b13368) and the [asset and file hashes](../tools/dev/llama.mjs). Ship the executable and required DLLs with the app. Include the MIT license and bundled notices through `mise run notices:sidecars`.
- [x] Install the Visual C++ runtime DLLs that llama.cpp and ONNX Runtime import beside the executables under the **Language model** rule. Pin them with [hashes](../tools/dev/vcruntime.mjs), name their terms through `mise run notices:sidecars` and check that every bundled program's runtime imports are bundled.
- [x] Start one version-checked child per job with a local GGUF. Keep it across chunks, send typed requests, validate replies and stop it on success, error, cancellation or quit. Test offline, a wrong version, malformed output, a crash, a hung child and cancellation during shader compilation.
- [x] Use Vulkan first. Without a device, start on CPU. On GPU failure discard the attempt and rerun the whole job once on CPU with the same snapshot and model. Cancellation, invalid claims and output limits never trigger fallback. Test a CPU-only machine and a GPU failure midway through the merge.

## P52 · Summary model (superseded by R9 P62)

Waits for nothing. Owns `tools/summary/`, which P62 deletes, and package installation under `src-tauri/src/language/`. Review with `thermos`.

- [x] Follow the [speech publication procedure](../tools/speech/README.md#verify-before-publication). Pin the upstream revision and hashes of Gemma 4 E2B QAT Q4_0 GGUF. Split the GGUF into immutable parts under 2 GiB each. Include Apache-2.0 and all Gemma notices. Sign `summary.json` with the music key. Cover schema, model ID, integer version, ordered part names, every part's size and SHA-256, and the size and SHA-256 of each assembled file.
- [x] Download on first demand. Verify the signed manifest and each part before assembly in app-local staging, then verify the assembled model before atomic activation under the **Language model** rule. Test offline first use, reconnect, a missing, reordered or truncated part, bad signature or hash, incompatible schema, low disk, interruption and an update during a run.

## P53 · Generate and cite (superseded by P58)

Waits for P50 and the request types from P51. Owns new `crates/fermata-core/src/summaries/`. One fresh agent reviews the pure rules.

- [x] Implement the original claim and ID selection passes. Test source choice, edited and hidden rows, rolling captions, repeated phrases, a skipped song at the overlap, a clock gap and transcript text that looks like instructions.
- [x] Test reversed, out-of-chunk and overlong ranges, one retry, duplicate claims, invented merge IDs, no evidence and a token limit in each pass. Compare structure and citations across CPU and Vulkan. CPU wording can vary with batch shape.

## P54 · Summary jobs

Waits for P51-P53. Owns the shared lane in `src-tauri/src/music/`, job orchestration in `src-tauri/src/language/` and `src/downloads/`. Review with `thermos`.

- [x] Queue under the **Summaries** rule. Keep automatic runs disabled until acceptance. Run one job at a time, manual first, then oldest ready job. Test manual and automatic transcription, a provisional live item, automation off, a pending model download that leaves the lane free, a stale summary and competing manual jobs. Rest as long as the last chunk took while capture or download writes.
- [x] Show `요약 자동 생성` beside `스크립트 자동 생성`. In Downloads show `요약 생성` with model transfer progress across parts, preparation, chunks completed, merge, `취소`, `결과 보기` and `다시 시도`. Keep the last result on cancel, failure and quit.
- [x] Log package, runtime and summary events under **Diagnostics**. Check that neither a rejected reply nor a child failure puts text in the log.

## P55 · Read and follow citations (superseded by P59)

Waits for P50 and P54. Owns new `src/player/summaries/` and citation navigation in `src/player/transcripts/`. One fresh agent reviews.

- [x] Show `요약` after `스크립트` under the **Summaries** rule. Offer `요약 생성` and find within claims. Mark a stale summary `스크립트 변경됨` and offer `다시 생성`. Test manual replacement and a failed rerun. Keep the old summary readable during a run.
- [x] Open a citation on the original rows without changing the person's source choice. Test the second of two identical phrases, an excerpt, a source replaced since generation and a range no longer playable.

## P56 · Original captions

Owns `crates/fermata-core/src/transcripts/`, `src/player/player.tsx`, `src/player/online/` and `src/player/transcripts/`. One fresh agent reviews.

- [x] Resolve **Captions** independently of the R7 reader choice. Test a translated publisher track before the spoken one, unknown language, a corrected transcript, hidden rows, automatic captions alone and a later transcription. Keep P47 downloads unchanged.
- [x] Add the CC popover and timed overlay, including fullscreen. Test seeking, gaps, overlapping cues, a cut VOD, playback on another version alone and the embed. Clear the old cue on a switch and disable CC when playback moves to the separate signed-in window. Keep P48 reachable until P59. Ship `끄기 / 원문` first. R9 adds `한국어 / 원문+한국어`.

## P57 · Talk segments and summary records

Waits for P56. Owns `crates/fermata-core/src/archive/summary/`, `src/music/` and `src/index/` in that crate. Review with `thermos` and run `mise run check:archive`.

- [x] Share the [segmentation rules](#from-rows-to-a-timeline) between the timeline before generation and the generation snapshot. Test a medley, estimated end, a late setlist correction, short breaks, a long monologue, overlapping cues, a skipped song and a change of clock. Keep the reader usable without the model.
- [x] Validate [format 2](#archive-records) on scan and write. Exercise P50's safeguards with nested evidence, duplicate IDs, dangling topics, a source or boundary edit during generation, promotion and interruption during replacement.

## P58 · Two-pass summaries

Waits for P57. Owns `crates/fermata-core/src/summaries/`, `src-tauri/src/language/`, `src-tauri/src/music/`, `src-tauri/src/diagnostics/` and `src/downloads/`. Review with `thermos`.

- [x] Replace the P53 prompts and validators. Test five short rows, exactly 60 seconds, 60.001 seconds across two rows, a lone 75-second cue between songs with other eligible talk elsewhere, reversed and foreign indexes, duplicate wording, prompt injection, an invalid retry, a dense passage, multiple overview batches and token limits in both passes.
- [x] Update summary IPC, generated bindings and Downloads together. Report completed segments then overview progress. Keep P54 cancellation, rest between requests, retry, diagnostic privacy and automation gate. Exercise CPU, Vulkan and a full CPU restart after a GPU failure during pass 2. Compare citation structure and coverage across devices, allowing wording to vary.

## P59 · One broadcast timeline

Waits for P58. Owns `src/player/player-screen.tsx`, `src/player/timeline/`, `src/player/setlists/`, `src/player/transcripts/`, `src/player/summaries/`, `src/library/`, `src/channels/channels-app.tsx` and `src/downloads/`. One fresh agent reviews UI changes. Review changes to persistence or concurrent edits with `thermos`.

- [x] Replace `세트리스트`, `스크립트` and `요약` with `타임라인`. Test following, filtering without skipping playback, seeking and editing a repeated song. Keep source selection, refresh, correction, restore, song menus and extraction from P38-P40. Check a timeline with no summary, no songs or no transcript.
- [x] Expand a talk row to the original Japanese rows. Keep [P48](seventh-release.md#p48--read-and-edit) generation, source choice, find and editing, including adding at the playhead and restoring the last hidden row. Keep rows outside summary ranges reachable. Test typing during a rerun and a stale edit.
- [x] Show `한눈에`, topics, headings and paragraphs. Open a sentence's saved evidence separately from editable rows. Test the second identical phrase, a missing excerpt, a stale result during a failed rerun and a changed setlist. Reveal both rows of a split phrase from global search, even across windows. Open Downloads `결과 보기` on the generated rows for transcription and `한눈에` for summaries. Keep `메모` mounted.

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

- [ ] Request a first summary offline, reconnect, interrupt the [R9 P62](ninth-release.md#p62--models-from-hugging-face) download from Hugging Face and finish it. Change the model during a run, then generate offline with the installed one.
- [ ] Summarize a two-hour broadcast on CPU and on cold and warm Vulkan. Force a GPU failure, cancel and retry. Record time per media hour, peak memory, disk use and fallback outcome in the [evidence table](roadmap.md#evidence-to-gather-before-expanding-scope).
- [ ] Compare playback and capture with and without summary work on both devices. Record temperatures, throttling, dropped frames and missed capture segments. Enable automatic runs only after confirming acceptable heat, no added frame drops and reliable capture. Then check the default with both manual and automatic transcription.
- [ ] On a singing stream and a talk-only broadcast, check every Korean sentence against its Japanese rows and listen to the whole citation. A small model can invent details even with valid indexes. Count unsupported details, wrong speakers, names, numbers and negation. Verify headings and every overview sentence against supported paragraphs and follow every topic. Report supported sentences, correct audio jumps and correct links separately with denominators. Resolve unsupported statements before shipping.
- [ ] Edit, hide, restore, retranscribe, promote, change a song boundary and regenerate. Check saved evidence stays apart from current text. Copy the Archive into a fresh offline Workspace without models. Read, find, follow citations and play without downloading anything.
- [ ] Check original CC priority before and after transcription. Jump from global search, edit both kinds of timeline rows, switch broadcasts on repeat and shuffle, then revisit a screenshot, clip and timed note from `내 기록`. Check direct entry without a playlist. Review Watch, Downloads and `내 기록` with the user in light and dark.
