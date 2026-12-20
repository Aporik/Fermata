# R7 delivery checklist

Draft. Transcribe Japanese speech locally, keep the person's corrections, and find a phrase across broadcasts. The [feature map](roadmap.md) holds the decisions under `Transcripts`, `Speech model`, `Attachments` and `Search`. Check the release once in [R7 acceptance](#r7-acceptance). Keep every check that protects Archive data. Start P43 only after the user approves the [Archive records](#archive-records).

OshiArchive never transcribed speech. Its cards cover only publisher caption fetching and a subtitle overlay. Follow the setlist tab and [design rules](design.md) for the watch tab. Use synthetic or permitted speech fixtures, and keep transcripts of real broadcasts out of the repo. Report only aggregates.

## Archive records

Both records use JSON format 1 beside `item.json`. Scans report unreadable records and writes leave them alone. A time is seconds with millisecond precision on the item's clock, or with `version` that version's own seconds where no map places it, as R6 authored rows do.

- **Generated.** `transcript-generated.json` holds the item's ID and its last successful transcript: `model` as `{name, version}` from the package manifest with an integer `version`, `input` as the transcribed version ID, `singing` as the integer detector model version whose analysis set the skipped spans (omitted without one), `skipped` spans as `{start, end}`, `started` and `finished` in UTC, and `segments` in time order on each clock as `{start, end, text}` with non-blank text. A span or segment adds `version` where no map places it. Every time is a whole number of milliseconds, at least 0, and each start precedes its end. No attachment may take either record's name. Place times through the version's map when the run ends. Only a successful run writes it, replacing the file atomically without history. Keep no tokens, scores or partial runs.
- **Edits.** `transcript.json` holds the item's ID, edit revision, `edited` in UTC, the person's `source` choice (`generated` or a caption attachment's file name, omitted until chosen) and `segments`, each `{id, start, end, text}` with a permanent UUID `id` and `version` where no map places it. The first edit writes `revision` 1. A newly chosen caption must be a `subtitles` or `automatic_captions` attachment the item lists, and a new or moved segment must name a version it lists. A segment of the person's hides every generated segment whose middle it covers. Empty text only hides. Removing it restores what it hid. Automatic work never writes this file, and a rerun leaves it alone, so edits stay at their times over the new text. Reject stale edits. Keep replaced records in `history/transcript/` with the same numbering and 10-minute grouping as `user.json`.
- **Captions.** Publisher `subtitles` and YouTube `automatic_captions` attachments stay as served and parse on read from srv3, WebVTT, SubRip, ASS and LRC into rows in time order, leaving out a cue that does not parse. An LRC line lasts until the next one, at most 10 seconds. Automatic captions roll, so each of their cues ends by the next one's start, and outside srv3, which lists each line once, a cue drops the lines that repeat the end of the cue before. Their times count the YouTube video's own seconds and place through R6's remote VOD rule. On an item with saved media that Fermata never downloaded, with no download record and no `vod` or `download` version, they count the item's clock. Without saved media they count only the online video's seconds.
- **Workspace only.** Keep the setting, due and running runs, progress, model download state and the `transcript_segments` search cache. A fresh Workspace on a copied Archive reads both records and every caption without the model and rebuilds the cache. The cache holds each record's segments, whether a generated record exists, the person's choice and each caption file's cues, by the stamp of the records' bytes and the caption files' names, kinds, sizes and modification times, so a scan never reads caption bytes. It applies placement when read, and hiding too where a segment of the person's and a generated segment count different clocks. An item with an unreadable record or caption file has no cached rows until a scan reads it. Search narrows rows through an SQLite FTS5 index of overlapping letter and digit pairs before checking them.

## Transcription

- Decode the representative's audio to 16 kHz mono as detection does. Leave out skipped singing spans. Cut the rest into chunks of at most 30 seconds at the quietest 100 ms in each chunk's last 5 seconds, never across a skipped span.
- Port Haas's log-mel frontend, the encoder and decoder graphs' greedy loop and detokenization to Rust. Run on the CPU with 4 threads.
- Subtract the package's timestamp lag, 0.24 seconds for version 1, from token times and keep them inside their chunk. Split segments at `。`, `！`, `？`, `!` and `?`, at gaps of 0.8 seconds or more between tokens and at chunk ends. A segment ends 80 ms after its last token, no later than the next segment's start.
- Stop a chunk at the decoder's token limit. Drop a chunk's text when one run of 1 to 20 characters repeats more than 8 times in a row. An empty chunk writes no segment.

## P43 · Transcript records

Waits for the user's approval of the records. Owns `crates/fermata-core/src/archive/` and `src/index/` in that crate. Review with `thermos` and run `mise run check:archive`.

- [x] Save, scan and index both records before and after promotion. Reject stale edits. Keep the generated file when a write is interrupted or the existing file cannot be read.
- [x] Reopen a copied Archive offline without the model. Check generated, edited, hidden and added segments, an unplaced version time and captions placed through a VOD's map.

## P44 · Speech package and downloads

Waits for nothing. Owns new `tools/speech/` and `src-tauri/src/speech/`. Run `interrogate` on sharing R6's download code and runtime first and `thermos` on the diff.

- [x] Build a signed `speech.json` and `speech-<model-version>.bin.zst` with the music key. List each member's size and SHA-256: `onnxruntime.dll`, the Haas encoder and decoder graphs, the tokenizer, a config with the timestamp lag and language, Haas's license and notices, and ONNX Runtime's license and notices. Refuse a runtime whose SHA-256 differs from the detector's pin.
- [x] Download under the roadmap's **Speech model** rule. Test the first request offline, interruption, a wrong signature, truncation, a bad hash, an incompatible schema, too little disk for staging and an update during a run.
- [x] Load the runtime once per process from whichever verified package comes first. A bad or missing package stops new transcription only.

## P45 · Recognition

Waits for P44's package layout. Owns new `crates/fermata-core/src/speech/`. One fresh agent reviews.

- [x] Generate reference features, token IDs, times and text from the official Python pipeline outside the repo. Commit synthetic audio with its expected output only. Match features within 1e-3 and token IDs exactly on each fixture.
- [x] Test chunk cuts, skipped spans at chunk edges, the lag, segment splits, a repetition loop, silence, music without speech and cancellation inside a chunk.

## P46 · Transcription jobs

Waits for P43 and P45. Owns the transcription job in `src-tauri/src/speech/`, the shared analysis lane in `src-tauri/src/music/` and `src/downloads/`. Review with `thermos`.

- [x] Queue automatic runs under the **Transcripts** rule, including a save with automation off, a non-Japanese item, a live item that settles, and a `singing` item whose detection runs first. Fetch the model when the first run waits for it.
- [x] Share one lane with detection, manual first. Rest while capture or download writes. Test cancellation, a failure and a quit, each keeping the last result, and a rerun after a model update.
- [x] Show `스크립트 생성` in Downloads beside `노래 구간 분석`, with the model download, progress over the seconds left to transcribe, `취소`, `결과 보기` and `다시 시도`. Put `스크립트 자동 생성` beside `노래 구간 자동 분석`.
- [x] Log each run as a `transcript` event and the package as a `music_download` event with asset `speech`, without text.

## P47 · Captions

Waits for P43. Owns `crates/fermata-core/src/youtube/download/` and caption parsing in new `crates/fermata-core/src/transcripts/`. Review with `thermos`.

- [x] Fetch the original-language automatic track (`<lang>-orig` in yt-dlp) in its own `--skip-download` run from the save's info.json, never a translation or `live_chat`. Test a video whose publisher and automatic tracks share a language, a video without automatic captions, an empty file and a 429 between the two runs.
- [x] Parse every caption format into time-ordered rows. Collapse rolling repeats in automatic captions. Test overlapping cues, styling tags, a bad cue and placement through a cut VOD.

## P48 · Read and edit

Waits for P46 and P47. Owns new `src/player/transcripts/`. One fresh agent reviews.

- [x] Show the `스크립트` tab under the **Transcripts** rule with sources, following, placement, dimmed unplaced times and one row per skipped singing span. Start empty with `스크립트 생성`, which shows its progress while it runs.
- [x] Edit text, hide, restore and add a row at the playhead that ends at the next row, at most 10 seconds later. Freeze following while typing. Keep the playing row when a rerun replaces the text.
- [x] Find in the shown source with search folding, highlight matches and step between them.

## P49 · Search

Waits for P43 and P47. Owns transcript search in `crates/fermata-core/src/index/` and `src/library/`. Review indexing with `thermos`.

- [x] Rebuild an item's rows in `transcript_segments` when its records or captions change. Time a phrase search on a generated 1,000-hour Workspace before choosing a full-text index.
- [x] Add the `스크립트` tab after `노래` with the matched text marked, its time badge, the item and channel. Test a phrase split across two segments, a hidden segment, a hit in captions, an unplaced time and an item without saved media.

## R7 acceptance

Run once before tagging R7 on a packaged build with a fresh profile and a disposable Archive.

- [x] Publish `speech-v1` on GitHub Releases after the user approves, before installing a build for acceptance or alpha use.
- [ ] Ask for a transcript offline, then reconnect. After the first download succeeds, interrupt an update and check the installed model still transcribes. Copy the Archive into a fresh offline Workspace without the model and read and search every transcript and edit.
- [ ] Transcribe a long singing broadcast with and without R6 analysis. Repeat during playback and during a recording, and add elapsed time per media hour, peak memory, disk use and missed capture segments to the [evidence row](roadmap.md#evidence-to-gather-before-expanding-scope).
- [ ] Cancel and retry. Edit, rerun with a newer model version, then promote the media. The edits keep their times and generated text stays distinct from publisher and automatic captions.
- [ ] Search a phrase and jump to it in a saved item and in an online-only item with captions.
- [ ] Review the tab, Downloads and search with the user in light and dark.
