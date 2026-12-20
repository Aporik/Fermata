# R8 delivery checklist

Draft. Read a Korean summary of a saved broadcast and jump from each claim to the original Japanese rows and their sound. The [feature map](roadmap.md) holds the decisions under `Summaries`, `Language model`, `Transcripts` and `Analysis`. Check the release once in [R8 acceptance](#r8-acceptance). Keep every check that protects Archive data.

Follow the [R7 transcript tab](seventh-release.md#p48--read-and-edit) and [design rules](design.md). Use synthetic transcripts and captions in the repo. Run listening checks on permitted material in a disposable Archive and report only aggregates.

## Archive records

Each item can have one `summary-generated.json` beside `item.json`. Reserve the name against attachments. Scans report an unreadable record and writes leave it alone. Write the first complete result atomically. Only a successful manual `다시 생성` replaces it, without history.

- **Record.** JSON `{format, item, input, source, model, prompt, decoding, runtime, created, claims}`. `format` is 1, `item` the permanent item ID and `input` the representative version ID at the start. `created` is RFC 3339 UTC. All SHA-256 values are lowercase hex.
- **Source.** `source` is `{name, sha256, revision, edits}`. When `name` is `generated`, `sha256` covers the bytes of `transcript-generated.json` (null for the person's rows alone), `revision` is the integer revision of `transcript.json` (0 before the first edit) and `edits` the SHA-256 of the person's segments. Hash a compact UTF-8 JSON array of `[id, start_ms, end_ms, version, text]` in file order, with integer milliseconds, null for the item clock and `[]` without edits. Use the revision for provenance and both hashes for staleness so choosing another source alone changes nothing. For captions, `name` is the attachment file name and `sha256` covers its bytes. Omit `revision` and `edits` for captions.
- **Run.** `model` is `{id, version, sha256}` from the signed manifest, with the integer package version and hash of the assembled GGUF. `prompt` is the integer version of both prompts and their schemas. `decoding` is `{temperature, top_k, top_p, seed, context_tokens, claim_tokens, merge_tokens}` with the sampling settings, context size and output limits actually used. `runtime` is `{tag, device}` with the llama.cpp release tag and `vulkan` or `cpu` for the successful run.
- **Claims.** `claims` is a nonempty list in timeline order. Each `{text, evidence}` holds one nonblank Korean claim and one inclusive range of consecutive source rows. `evidence` is `{version, start, end, rows}`. `version` names the saved media version covering the range when cited. `start` and `end` bound the rows on the item's clock, in seconds with millisecond precision, from the earliest start to the latest end. Every start is at least 0 and precedes its end.
- **Rows.** `rows` holds the cited rows in order, each `{kind, id, start, end, text}` with the same clock and the exact original text. For `segment` and `cue`, `id` is the one-based position in that source's generated segments or parsed R7 cues before hiding or placement. For `edit` it is the person's segment UUID. Resolve these IDs only within the recorded source revision and hashes. Keep no chunk indexes, prompts or intermediate claims.
- **Workspace only.** Keep the setting, waiting and running jobs, progress and download state here. A fresh Workspace reads the record, checks the named source and opens the cited rows offline without either model.

## From transcript to claims

- Snapshot the saved item's shown R7 source once, including corrections and additions. Leave out hidden and blank rows. Use only rows that map in full to playable sound. Split at skipped singing, unplaced rows, cuts and changes of media version. Never join the two sides of a gap.
- Take about 120 rows at a time with 3 rows of overlap inside a continuous span. Fit the input and output budget before sending. Number the rows in each chunk from 1. Treat transcript text as data. Use llama.cpp's JSON-schema grammar to request up to 4 atomic Korean claims, each `{text, first, last}` with inclusive local indexes.
- Check the response shape, nonblank text, integer bounds `1 ≤ first ≤ last ≤ chunk length` and initially at most 4 rows per claim. Require every row in the snapshot, in order on one continuous clock with visible text and playable evidence. Fermata copies quotations, IDs and times from those rows. Retry rejected claims once and drop any still invalid.
- Give validated claims distinct temporary IDs. Merge by asking for a selection of those IDs only, in batches if needed. Reject unknown or duplicate IDs. Keep the selected wording and evidence together and sort by start time, then extraction order. Drop a claim when an earlier kept claim cites exactly its rows, or shares a cited row and reaches a Dice coefficient of 0.5 over adjacent letter and digit pairs, ignoring case, spaces and punctuation. An output token limit hit in any pass fails the job, even with parseable output. Never save an empty or partial result.
- Before saving, recheck the input, source and evidence against the item. Discard a run whose input changed. On read, a missing, unreadable or changed source marks the summary stale. Check the recorded source even when R7 now shows another. A representative change alone leaves the summary current. Resolve the range through the item's maps, including kept excerpts. Leave a time unplayable if no version covers it.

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

## P52 · Summary model

Waits for nothing. Owns new `tools/summary/` and package installation under `src-tauri/src/language/`. Review with `thermos`.

- [x] Follow the [speech publication procedure](../tools/speech/README.md#verify-before-publication). Pin the upstream revision and hashes of Gemma 4 E2B QAT Q4_0 GGUF. Split the GGUF into immutable parts under 2 GiB each. Include Apache-2.0 and all Gemma notices. Sign `summary.json` with the music key. Cover schema, model ID, integer version, ordered part names, every part's size and SHA-256, and the size and SHA-256 of each assembled file.
- [x] Download on first demand. Verify the signed manifest and each part before assembly in app-local staging, then verify the assembled model before atomic activation under the **Language model** rule. Test offline first use, reconnect, a missing, reordered or truncated part, bad signature or hash, incompatible schema, low disk, interruption and an update during a run.

## P53 · Generate and cite

Waits for P50 and the request types from P51. Owns new `crates/fermata-core/src/summaries/`. One fresh agent reviews the pure rules.

- [x] Implement the [two passes](#from-transcript-to-claims). Test source choice, edited and hidden rows, rolling captions, repeated phrases, a skipped song at the overlap, a clock gap and transcript text that looks like instructions.
- [x] Test reversed, out-of-chunk and overlong ranges, one retry, duplicate claims, invented merge IDs, no evidence and a token limit in each pass. Compare structure and citations across CPU and Vulkan. CPU wording can vary with batch shape.

## P54 · Summary jobs

Waits for P51-P53. Owns the shared lane in `src-tauri/src/music/`, job orchestration in `src-tauri/src/language/` and `src/downloads/`. Review with `thermos`.

- [x] Queue under the **Summaries** rule. Keep automatic runs disabled until acceptance. Run one job at a time, manual first, then oldest ready job. Test manual and automatic transcription, a provisional live item, automation off, a pending model download that leaves the lane free, a stale summary and competing manual jobs. Rest as long as the last chunk took while capture or download writes.
- [x] Show `요약 자동 생성` beside `스크립트 자동 생성`. In Downloads show `요약 생성` with model transfer progress across parts, preparation, chunks completed, merge, `취소`, `결과 보기` and `다시 시도`. Keep the last result on cancel, failure and quit.
- [x] Log package, runtime and summary events under **Diagnostics**. Check that neither a rejected reply nor a child failure puts text in the log.

## P55 · Read and follow citations

Waits for P50 and P54. Owns new `src/player/summaries/` and citation navigation in `src/player/transcripts/`. One fresh agent reviews.

- [x] Show `요약` after `스크립트` under the **Summaries** rule. Offer `요약 생성` and find within claims. Mark a stale summary `스크립트 변경됨` and offer `다시 생성`. Test manual replacement and a failed rerun. Keep the old summary readable during a run.
- [x] Open a citation on the original rows without changing the person's source choice. Test the second of two identical phrases, an excerpt, a source replaced since generation and a range no longer playable.

## R8 acceptance

Run once before tagging R8 on a packaged build with a fresh profile and a disposable Archive.

- [ ] Publish the proposed `summary-v1` GitHub prerelease after approval. Upload immutable parts first and replace the signed manifest last. Request a summary offline, reconnect, interrupt an update and generate offline with the last verified model.
- [ ] Summarize a two-hour broadcast on CPU and on cold and warm Vulkan. Force a GPU failure, cancel and retry. Record time per media hour, peak memory, disk use and fallback outcome in the [evidence table](roadmap.md#evidence-to-gather-before-expanding-scope).
- [ ] Compare playback and capture with and without summary work on both devices. Record temperatures, throttling, dropped frames and missed capture segments. Enable automatic runs only after confirming acceptable heat, no added frame drops and reliable capture. Then check the default with both manual and automatic transcription.
- [ ] Check each Korean claim against its Japanese rows and listen at each citation. Report supported claims and correct jumps separately, with totals. Edit, retranscribe, promote and regenerate. Verify stale evidence stays distinct from current text.
- [ ] Copy the Archive into a fresh offline Workspace without models. Read, find and follow citations and play without downloading anything. Review Watch and Downloads with the user in light and dark.
