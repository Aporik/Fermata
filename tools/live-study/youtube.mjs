// yt-dlp probes and saves, and the watch page's processing state.

import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  capture,
  cookieCopy,
  jsonLog,
  removeTemp,
  run,
  videoId,
  ytDlpArgs,
  ytDlpEnv,
} from "./common.mjs";

/** HLS tracks of the selected formats, as `bv*+ba/b` would pick among HLS formats. */
export const HLS_SELECTOR = "bv*[protocol^=m3u8]+ba[protocol^=m3u8]/b[protocol^=m3u8]";

/**
 * Asks yt-dlp for the video's formats without saving, and returns a description without URLs
 * and the tracks it selected, whose URLs stay in memory.
 */
export async function probe({ url, ytDlp, temp, cookies, filter, selector = HLS_SELECTOR }) {
  const args = [
    ...ytDlpArgs({ cookies: cookieCopy(cookies, temp, "probe") }),
    "--match-filters",
    filter,
    "--no-wait-for-video",
    "--format",
    selector,
    "--dump-json",
    "--",
    url,
  ];
  const { stdout } = await capture(ytDlp.path, args, { env: ytDlpEnv(temp), cwd: temp });
  const text = stdout.trim();
  if (!text) return undefined;
  const info = JSON.parse(text);
  const selected = info.requested_formats ?? [info];
  return {
    info: {
      probed_at: new Date().toISOString(),
      yt_dlp: ytDlp.source,
      live_status: info.live_status,
      release_timestamp: info.release_timestamp ?? null,
      duration: info.duration ?? null,
      selected: selected.map((format) => format.format_id),
      formats: (info.formats ?? []).map((format) => ({
        format_id: format.format_id,
        protocol: format.protocol,
        vcodec: format.vcodec,
        acodec: format.acodec,
        height: format.height ?? null,
        fps: format.fps ?? null,
      })),
    },
    tracks: selected.map((format) => ({
      id: format.format_id,
      url: format.url,
      headers: format.http_headers ?? {},
      audio: Boolean(format.acodec && format.acodec !== "none"),
      video: Boolean(format.vcodec && format.vcodec !== "none"),
    })),
  };
}

/**
 * Starts a yt-dlp save of `url` into `folder` as `media.<ext>`, logging every output line in
 * `log.jsonl` and the exit in `result.json`. Returns `{done, stop}`.
 */
export function save({ url, folder, ytDlp, temp, cookies, args, label }) {
  mkdirSync(folder, { recursive: true });
  const log = jsonLog(join(folder, "log.jsonl"), { quiet: true });
  const work = join(temp, label);
  // yt-dlp's Windows build unpacks itself into its temporary folder, which must exist.
  mkdirSync(work, { recursive: true });
  const started = new Date().toISOString();
  const child = run(
    ytDlp.path,
    [
      ...ytDlpArgs({ cookies: cookieCopy(cookies, work, label) }),
      ...args,
      "--paths",
      folder,
      "--output",
      "media.%(ext)s",
      "--",
      url,
    ],
    { log, env: ytDlpEnv(work), cwd: folder, describe: `yt-dlp (${ytDlp.source})` },
  );
  console.log(`${label}: started`);
  const done = child.done.then((exit) => {
    const result = {
      label,
      started,
      ended: new Date().toISOString(),
      yt_dlp: ytDlp.source,
      ...exit,
      files: files(folder),
    };
    writeFileSync(join(folder, "result.json"), `${JSON.stringify(result, null, 2)}\n`);
    console.log(`${label}: exit ${exit.code}${exit.stopped ? " (stopped)" : ""}`);
    removeTemp(work);
    return result;
  });
  return { done, stop: () => child.stop() };
}

function files(folder) {
  return readdirSync(folder)
    .filter((name) => !["log.jsonl", "result.json"].includes(name))
    .map((name) => ({ name, bytes: statSync(join(folder, name)).size }));
}

/** The JSON object assigned to `name` in a page's script, such as `ytInitialPlayerResponse`. */
function scriptObject(html, name) {
  const at = html.search(new RegExp(`${name}\\s*=\\s*\\{`));
  if (at < 0) return undefined;
  const start = html.indexOf("{", at);
  let depth = 0;
  let quoted = false;
  for (let index = start; index < html.length; index++) {
    const char = html[index];
    if (quoted) {
      if (char === "\\") index++;
      else if (char === '"') quoted = false;
    } else if (char === '"') quoted = true;
    else if (char === "{") depth++;
    else if (char === "}" && --depth === 0) return JSON.parse(html.slice(start, index + 1));
  }
  return undefined;
}

/** What the watch page says about a broadcast, with no title, channel, or ID. */
export function watchState(html) {
  const player = scriptObject(html, "ytInitialPlayerResponse");
  if (!player) return { parsed: false };
  const details = player.videoDetails ?? {};
  const broadcast = player.microformat?.playerMicroformatRenderer?.liveBroadcastDetails ?? {};
  const durations = (player.streamingData?.adaptiveFormats ?? [])
    .map((format) => Number(format.approxDurationMs))
    .filter(Number.isFinite);
  const state = {
    parsed: true,
    playability: player.playabilityStatus?.status ?? null,
    isLive: details.isLive === true,
    isLiveContent: details.isLiveContent === true,
    isPostLiveDvr: details.isPostLiveDvr === true,
    lengthSeconds: Number(details.lengthSeconds) || 0,
    approxDurationMs: durations.length > 0 ? Math.max(...durations) : null,
    adaptiveFormats: player.streamingData?.adaptiveFormats?.length ?? 0,
    hlsManifest: Boolean(player.streamingData?.hlsManifestUrl),
    dashManifest: Boolean(player.streamingData?.dashManifestUrl),
    liveNow: broadcast.isLiveNow ?? null,
    startTimestamp: broadcast.startTimestamp ?? null,
    endTimestamp: broadcast.endTimestamp ?? null,
  };
  return { ...state, processed: isProcessed(state) };
}

/** Processed: not live, not a post-live DVR, a length, and format durations. */
export const isProcessed = (state) =>
  state.playability === "OK" &&
  !state.isLive &&
  !state.isPostLiveDvr &&
  state.lengthSeconds > 0 &&
  state.approxDurationMs !== null;

/** Fetches the watch page signed out, or with the youtube.com cookies of a Netscape file. */
export async function fetchWatchState(url, cookies) {
  const id = videoId(url);
  const jar = ["SOCS=CAI", ...(cookies ? netscapeCookies(cookies) : [])];
  const response = await fetch(
    `https://www.youtube.com/watch?v=${id}&hl=en&has_verified=1&bpctr=9999999999`,
    {
      headers: {
        "User-Agent":
          "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36",
        "Accept-Language": "en-US,en;q=0.9",
        Cookie: jar.join("; "),
      },
      signal: AbortSignal.timeout(20_000),
    },
  );
  if (!response.ok) return { parsed: false, status: response.status };
  return { status: response.status, ...watchState(await response.text()) };
}

function netscapeCookies(path) {
  if (!existsSync(path)) throw new Error("The cookie file does not exist.");
  return readFileSync(path, "utf8")
    .split(/\r?\n/)
    .map((line) => line.replace(/^#HttpOnly_/, ""))
    .filter((line) => line && !line.startsWith("#"))
    .map((line) => line.split("\t"))
    .filter((fields) => fields.length >= 7 && /(^|\.)youtube\.com$/.test(fields[0]))
    .map((fields) => `${fields[5]}=${fields[6]}`);
}
