// Fetches an HLS media playlist directly and saves each segment under its media sequence number,
// logging every playlist window, segment, and HTTP error.

import { createHash } from "node:crypto";
import { mkdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { sleep } from "./common.mjs";

/** The parts of a media playlist that the study reads. */
export function parsePlaylist(text, base) {
  const lines = text.split(/\r?\n/).map((line) => line.trim());
  if (lines[0] !== "#EXTM3U") throw new Error("Not an HLS playlist");
  if (lines.some((line) => line.startsWith("#EXT-X-STREAM-INF"))) {
    throw new Error("A master playlist, not a media playlist");
  }
  const playlist = { sequence: 0, target: null, ended: false, type: null, map: null, segments: [] };
  let next = { duration: null, date: null, discontinuity: false };
  for (const line of lines) {
    if (!line) continue;
    const [tag, value = ""] = splitTag(line);
    switch (tag) {
      case "#EXT-X-MEDIA-SEQUENCE":
        playlist.sequence = Number(value);
        break;
      case "#EXT-X-TARGETDURATION":
        playlist.target = Number(value);
        break;
      case "#EXT-X-ENDLIST":
        playlist.ended = true;
        break;
      case "#EXT-X-PLAYLIST-TYPE":
        playlist.type = value;
        break;
      case "#EXT-X-MAP":
        playlist.map = new URL(value.match(/URI="([^"]+)"/)?.[1] ?? "", base).href;
        break;
      case "#EXTINF":
        next.duration = Number.parseFloat(value);
        break;
      case "#EXT-X-PROGRAM-DATE-TIME":
        next.date = value;
        break;
      case "#EXT-X-DISCONTINUITY":
        next.discontinuity = true;
        break;
      default:
        if (!line.startsWith("#")) {
          playlist.segments.push({
            sequence: playlist.sequence + playlist.segments.length,
            uri: new URL(line, base).href,
            ...next,
          });
          next = { duration: null, date: null, discontinuity: false };
        }
    }
  }
  return playlist;
}

function splitTag(line) {
  const colon = line.indexOf(":");
  return colon < 0 ? [line] : [line.slice(0, colon), line.slice(colon + 1)];
}

export const segmentName = (sequence, extension = "ts") =>
  `seg-${String(sequence).padStart(8, "0")}.${extension}`;

/**
 * Polls `manifest` and saves every segment it lists into `folder` until the playlist ends, no
 * new segment appears for `idle` seconds, or `signal` aborts. `refresh` may return a new
 * manifest URL after the playlist keeps failing, as a signed URL that expired would.
 */
export async function fetchPlaylist({
  manifest,
  folder,
  headers = {},
  log,
  idle = 120,
  signal,
  refresh,
}) {
  mkdirSync(folder, { recursive: true });
  const saved = new Map();
  const queued = new Set();
  const active = new Set();
  const pending = [];
  let url = manifest;
  let highest = -1;
  let lastNew = Date.now();
  let failures = 0;
  let refreshedAt = 0;
  let ended = false;
  let extension = "ts";
  let target = null;

  const download = async (segment) => {
    for (let attempt = 1; attempt <= 5 && !signal?.aborted; attempt++) {
      const started = Date.now();
      try {
        const response = await fetch(segment.uri, { headers, signal: AbortSignal.timeout(30_000) });
        if (!response.ok) {
          log("segment_error", { sequence: segment.sequence, status: response.status, attempt });
          await response.body?.cancel();
        } else {
          const data = Buffer.from(await response.arrayBuffer());
          const name = segmentName(segment.sequence, extension);
          writeFileSync(join(folder, `${name}.part`), data);
          renameSync(join(folder, `${name}.part`), join(folder, name));
          const sha256 = createHash("sha256").update(data).digest("hex");
          saved.set(segment.sequence, { bytes: data.length, sha256 });
          log("segment", {
            sequence: segment.sequence,
            duration: segment.duration,
            bytes: data.length,
            sha256,
            attempt,
            ms: Date.now() - started,
            ...(segment.date ? { date: segment.date } : {}),
            ...(segment.discontinuity ? { discontinuity: true } : {}),
          });
          return;
        }
      } catch (error) {
        log("segment_error", { sequence: segment.sequence, error: error.name, attempt });
      }
      await sleep(1000 * 2 ** (attempt - 1), signal);
    }
    log("segment_lost", { sequence: segment.sequence });
  };

  const pump = () => {
    while (active.size < 4 && pending.length > 0) {
      const segment = pending.shift();
      const task = download(segment).finally(() => {
        active.delete(task);
        pump();
      });
      active.add(task);
    }
  };

  while (!signal?.aborted) {
    const polled = Date.now();
    try {
      const response = await fetch(url, { headers, signal: AbortSignal.timeout(15_000) });
      if (!response.ok) {
        await response.body?.cancel();
        throw Object.assign(new Error(`HTTP ${response.status}`), { status: response.status });
      }
      const playlist = parsePlaylist(await response.text(), url);
      failures = 0;
      target = playlist.target ?? target;
      if (playlist.map && !saved.has("init")) {
        extension = "m4s";
        const init = await fetch(playlist.map, { headers });
        if (init.ok) {
          writeFileSync(join(folder, "init.mp4"), Buffer.from(await init.arrayBuffer()));
          saved.set("init", {});
        }
      }
      const segments = playlist.segments;
      const first = segments[0]?.sequence ?? playlist.sequence;
      const last = segments.at(-1)?.sequence ?? first - 1;
      log("playlist", {
        first,
        last,
        count: segments.length,
        seconds: round(segments.reduce((sum, segment) => sum + (segment.duration ?? 0), 0)),
        target: playlist.target,
        ...(playlist.type ? { type: playlist.type } : {}),
        ...(playlist.ended ? { ended: true } : {}),
      });
      if (highest >= 0 && first > highest + 1) {
        log("window_skipped", { from: highest + 1, to: first - 1 });
      }
      for (const segment of segments) {
        if (queued.has(segment.sequence)) continue;
        queued.add(segment.sequence);
        pending.push(segment);
        lastNew = Date.now();
      }
      highest = Math.max(highest, last);
      pump();
      if (playlist.ended) {
        ended = true;
        break;
      }
    } catch (error) {
      failures++;
      log("playlist_error", {
        status: error.status,
        error: error.status ? undefined : error.name,
        failures,
      });
      if (refresh && failures >= 3 && Date.now() - refreshedAt > 300_000) {
        refreshedAt = Date.now();
        const fresh = await refresh().catch((refreshError) => {
          log("refresh_error", { error: refreshError.message.slice(0, 200) });
          return undefined;
        });
        if (fresh) {
          url = fresh;
          log("refreshed", {});
        }
      }
    }
    if (Date.now() - lastNew > idle * 1000) {
      log("idle", { seconds: idle });
      break;
    }
    const wait = Math.min(5, Math.max(0.5, (target ?? 2) / 2)) * 1000;
    await sleep(Math.max(0, wait - (Date.now() - polled)), signal);
  }
  while (active.size > 0 || (pending.length > 0 && !signal?.aborted)) {
    pump();
    await Promise.all(active);
  }
  const sequences = [...saved.keys()].filter((key) => key !== "init").sort((a, b) => a - b);
  const summary = {
    ended,
    stopped: Boolean(signal?.aborted),
    saved: sequences.length,
    first: sequences[0] ?? null,
    last: sequences.at(-1) ?? null,
    target,
  };
  writeFileSync(join(folder, "result.json"), `${JSON.stringify(summary, null, 2)}\n`);
  log("fetch_end", summary);
  return summary;
}

const round = (value) => Math.round(value * 1000) / 1000;
