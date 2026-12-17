// `record`, `postlive`, and `vod`: the captures of one broadcast, each in its own folder of the
// study folder with a JSON lines log.

import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { jsonLog, resolveYtDlp, sleep } from "./common.mjs";
import { fetchPlaylist } from "./hls.mjs";
import { HLS_SELECTOR, fetchWatchState, probe, save } from "./youtube.mjs";

const BEST = "bv*+ba/b";
const chatty = (event) => ["segment", "playlist", "out"].includes(event);

/**
 * Records a live stream three ways at once, in `record/`: yt-dlp over HLS from sequence
 * `startIndex` into `hls/`, yt-dlp over DASH from the start into `dash/`, and the HLS segments
 * of yt-dlp's manifest URLs into `direct/<format>/`. yt-dlp's ffmpeg keeps polling an ended
 * playlist, so `grace` seconds after the direct fetch ends, both yt-dlp runs are stopped.
 * With `manifest`, fetches only that playlist, which a local check serves.
 */
export async function record({
  folder,
  url,
  cookies,
  manifest,
  startIndex = 0,
  idle = 120,
  grace = 120,
  wait = 15,
  signal,
}) {
  const base = join(folder, "record");
  const log = jsonLog(join(base, "record.jsonl"));
  if (manifest) {
    const dir = join(base, "direct", "manifest");
    const trackLog = jsonLog(join(dir, "log.jsonl"), { quiet: chatty, prefix: "direct: " });
    return fetchPlaylist({ manifest, folder: dir, log: trackLog, idle, signal });
  }
  const temp = mkdtempSync(join(tmpdir(), "fermata-live-"));
  try {
    const ytDlp = resolveYtDlp(temp);
    log("yt_dlp", { source: ytDlp.source });
    const live = (selector) =>
      probe({ url, ytDlp, temp, cookies, filter: "live_status=is_live", selector });
    const deadline = Date.now() + wait * 60_000;
    let probed;
    while (!signal?.aborted && Date.now() < deadline) {
      probed = await live().catch((error) =>
        log("probe_error", { error: error.message.slice(0, 300) }),
      );
      if (probed) break;
      log("waiting", { reason: "not live yet" });
      await sleep(15_000, signal);
    }
    if (!probed) throw new Error("The stream was not live.");
    log("live", {
      selected: probed.info.selected,
      release_timestamp: probed.info.release_timestamp,
    });
    mkdirSync(join(base, "direct"), { recursive: true });
    writeFileSync(join(base, "direct", "info.json"), `${JSON.stringify(probed.info, null, 2)}\n`);

    const common = [
      "--match-filters",
      "live_status=is_live",
      "--no-wait-for-video",
      "--format",
      BEST,
    ];
    const saves = [
      save({
        url,
        folder: join(base, "hls"),
        ytDlp,
        temp,
        cookies,
        label: "hls",
        args: [
          ...common,
          "--hls-use-mpegts",
          "--downloader-args",
          `ffmpeg_i:-live_start_index ${startIndex}`,
        ],
      }),
      save({
        url,
        folder: join(base, "dash"),
        ytDlp,
        temp,
        cookies,
        label: "dash",
        args: [
          ...common,
          "--live-from-start",
          "--abort-on-unavailable-fragments",
          "--keep-fragments",
        ],
      }),
    ];
    const stopAll = () => saves.forEach((child) => child.stop());
    signal?.addEventListener("abort", stopAll, { once: true });
    await Promise.all(
      probed.tracks.map((track) => {
        const dir = join(base, "direct", track.id);
        return fetchPlaylist({
          manifest: track.url,
          folder: dir,
          headers: track.headers,
          log: jsonLog(join(dir, "log.jsonl"), { quiet: chatty, prefix: `direct ${track.id}: ` }),
          idle,
          signal,
          refresh: async () => (await live(track.id))?.tracks[0]?.url,
        });
      }),
    );
    log("direct_end", { grace });
    const timer = setTimeout(stopAll, grace * 1000);
    await Promise.all(saves.map((child) => child.done));
    clearTimeout(timer);
    signal?.removeEventListener("abort", stopAll);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

/**
 * Waits for the post-live replay, then saves it in `postlive/`: with yt-dlp from the start into
 * `ytdlp/`, keeping its fragments, and as HLS segments of the same formats as the recording into
 * `direct/<format>/`. Polls the watch page every `every` seconds into `watch.jsonl`.
 */
export async function postlive({ folder, url, cookies, manifest, every = 30, wait = 120, signal }) {
  const base = join(folder, "postlive");
  const log = jsonLog(join(base, "postlive.jsonl"));
  if (manifest) {
    const dir = join(base, "direct", "manifest");
    const trackLog = jsonLog(join(dir, "log.jsonl"), { quiet: chatty, prefix: "replay: " });
    return fetchPlaylist({ manifest, folder: dir, log: trackLog, idle: 30, signal });
  }
  const watch = jsonLog(join(base, "watch.jsonl"));
  const deadline = Date.now() + wait * 60_000;
  let state;
  while (!signal?.aborted && Date.now() < deadline) {
    state = await fetchWatchState(url, cookies).catch((error) => ({
      parsed: false,
      error: error.name,
    }));
    watch("watch", state);
    if (state.isPostLiveDvr || state.processed) break;
    await sleep(every * 1000, signal);
  }
  if (!state?.isPostLiveDvr) {
    log("no_replay", { processed: Boolean(state?.processed) });
    return;
  }
  const temp = mkdtempSync(join(tmpdir(), "fermata-live-"));
  try {
    const ytDlp = resolveYtDlp(temp);
    log("yt_dlp", { source: ytDlp.source });
    const filter = "live_status=post_live";
    const replay = save({
      url,
      folder: join(base, "ytdlp"),
      ytDlp,
      temp,
      cookies,
      label: "replay",
      args: [
        "--match-filters",
        filter,
        "--live-from-start",
        "--abort-on-unavailable-fragments",
        "--keep-fragments",
        "--format",
        BEST,
      ],
    });
    const stop = () => replay.stop();
    signal?.addEventListener("abort", stop, { once: true });
    const recorded = join(folder, "record", "direct", "info.json");
    const ids = existsSync(recorded) ? JSON.parse(readFileSync(recorded, "utf8")).selected : [];
    const selector = ids.length > 0 ? `${ids.join("+")}/${HLS_SELECTOR}` : HLS_SELECTOR;
    const probed = await probe({ url, ytDlp, temp, cookies, filter, selector }).catch((error) => {
      log("no_hls", { error: error.message.slice(0, 300) });
      return undefined;
    });
    if (probed) {
      mkdirSync(join(base, "direct"), { recursive: true });
      writeFileSync(join(base, "direct", "info.json"), `${JSON.stringify(probed.info, null, 2)}\n`);
      await Promise.all(
        probed.tracks.map((track) => {
          const dir = join(base, "direct", track.id);
          return fetchPlaylist({
            manifest: track.url,
            folder: dir,
            headers: track.headers,
            log: jsonLog(join(dir, "log.jsonl"), { quiet: chatty, prefix: `replay ${track.id}: ` }),
            idle: 60,
            signal,
          });
        }),
      );
    }
    await replay.done;
    signal?.removeEventListener("abort", stop);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

/** How long to wait before the next processing check, after `sinceEnd` milliseconds. */
export function cadence(sinceEnd) {
  const minute = 60_000;
  if (sinceEnd < 60 * minute) return 5 * minute;
  if (sinceEnd < 360 * minute) return 15 * minute;
  return 60 * minute;
}

/**
 * Polls the watch page until the broadcast is processed, at the cadence of `cadence` from the
 * stream's end or every `every` seconds, for at most `days`, then saves the VOD into
 * `<name>/ytdlp/`. With `now`, saves at once, as after an edit in YouTube Studio.
 */
export async function vod({
  folder,
  url,
  cookies,
  name = "vod",
  every,
  now = false,
  days = 7,
  signal,
}) {
  const base = join(folder, name);
  const watch = jsonLog(join(base, "watch.jsonl"));
  const started = Date.now();
  while (!now && !signal?.aborted) {
    const state = await fetchWatchState(url, cookies).catch((error) => ({
      parsed: false,
      error: error.name,
    }));
    watch("watch", state);
    if (state.processed) break;
    const end = Date.parse(state.endTimestamp ?? "") || started;
    if (Date.now() - end > days * 86_400_000) {
      watch("gave_up", { days });
      return;
    }
    await sleep(every ? every * 1000 : cadence(Date.now() - end), signal);
  }
  if (signal?.aborted) return;
  const temp = mkdtempSync(join(tmpdir(), "fermata-live-"));
  try {
    const ytDlp = resolveYtDlp(temp);
    const child = save({
      url,
      folder: join(base, "ytdlp"),
      ytDlp,
      temp,
      cookies,
      label: name,
      args: [
        "--match-filters",
        "live_status=was_live",
        "--format",
        BEST,
        "--merge-output-format",
        "mkv",
      ],
    });
    const stop = () => child.stop();
    signal?.addEventListener("abort", stop, { once: true });
    await child.done;
    signal?.removeEventListener("abort", stop);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}
