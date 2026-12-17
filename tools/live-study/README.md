# Live capture study

Tooling for [P17](../../docs/third-release.md#p17--live-capture-study). Each broadcast gets its own study folder outside the repo, such as `M:\study\clean`. The scripts run the bundled ffmpeg and Deno. They resolve yt-dlp as a save would: the active or previous download of this checkout's development app, then of the installed app, then the bundled copy. They never contact YouTube except through the commands below.

Never commit a study folder. It holds the video URL, media, and logs with signed URLs.

## Run

1. In YouTube Studio, create an unlisted stream on the test channel. Set DVR as the broadcast needs. Turn off auto-stop for the outage broadcast, so a 60-second outage does not end it.
2. Stream. The key comes from a file or stdin, never from the command line, and no log holds it. `--outage 240:60` stops the encoder at 240 s for 60 s. `--mode stall` keeps the connection open during an outage instead of closing it.

   ```sh
   Get-Clipboard | mise run live-study:stream -- M:\study\clean --key-file - --duration 600
   ```

3. Once the stream is live, record. To start late, run it a few minutes in. `--cookies <file>` passes a Netscape cookie file to yt-dlp, which gets a copy per run that is deleted after, and `postlive` and `vod` send its youtube.com cookies with the watch page. Nothing logs it.

   ```sh
   mise run live-study:record -- M:\study\clean https://www.youtube.com/watch?v=<id>
   ```

4. After the stream ends, start both of these at once. `postlive` waits for the replay. `vod` polls processing every 5 minutes for the first hour, every 15 minutes to 6 hours, then hourly. `--every 60` polls every minute instead.

   ```sh
   mise run live-study:postlive -- M:\study\clean
   mise run live-study:vod -- M:\study\clean --every 60
   ```

5. After trimming and cutting the VOD in Studio, save it again: `mise run live-study:vod -- M:\study\clean --name vod-edited --now`.
6. Analyze every broadcast into one summary for P17. The first run builds the comparator, and `--no-compare` skips it:

   ```sh
   mise run live-study:analyze -- M:\study\clean M:\study\outage M:\study\dvr-off --out M:\study\summary.md
   ```

Ctrl+C stops any command and keeps what it saved.

## Study folder

| Path                         | Holds                                                                                                               |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `stream.jsonl`               | Sessions and outages                                                                                                |
| `record/hls/`                | yt-dlp over HLS from sequence 0, with `--hls-use-mpegts`                                                            |
| `record/dash/`               | yt-dlp `--live-from-start` over DASH, with `--abort-on-unavailable-fragments` and its fragments                     |
| `record/direct/<format>/`    | `seg-<sequence>.ts` from yt-dlp's manifest URL, and `log.jsonl` with every playlist window, segment, and HTTP error |
| `postlive/`                  | The replay by yt-dlp in `ytdlp/` and by sequence in `direct/`, and `watch.jsonl`                                    |
| `vod/`, `vod-edited/`        | The VOD and `watch.jsonl` with `isPostLiveDvr`, `lengthSeconds`, and `approxDurationMs` per poll                    |
| `analysis.json`, `analysis/` | What `analyze` found, and the recording joined for the comparator                                                   |

`analyze` reports sequence coverage, gaps, and playlist windows, whether replay segments and DASH fragments are byte-identical to the recorded ones, each saved version's offset against the sequence clock from the `promotion` comparator, and the processing time against the stream's end. It refuses to write a summary that holds a URL, a host, a video ID, or a local path.

## Check

`mise run live-study:selftest` runs everything but YouTube in about two minutes: `stream` publishes to a local ffmpeg RTMP server that writes a live HLS playlist, `record` and `postlive` fetch it from a local HTTP server, and ffmpeg makes two stand-in VODs. The server refuses one segment once and alters one replay segment, and the check fails unless the logs, byte comparison, offsets, and defects show it.
