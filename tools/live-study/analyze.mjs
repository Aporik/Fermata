// Compares the captures of each study folder and writes a Markdown summary that holds no video
// ID, channel name, URL, path, or key.

import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
  appendFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { basename, join, resolve } from "node:path";
import { bundled, capture, readLog, repo, videoId } from "./common.mjs";
import { segmentName } from "./hls.mjs";

/** Analyzes one study folder and writes `analysis.json` into it. */
async function analyzeFolder(folder, { compare = true } = {}) {
  const result = { label: basename(resolve(folder)) };
  const live = tracks(join(folder, "record", "direct"));
  const replay = tracks(join(folder, "postlive", "direct"));
  result.recording = Object.fromEntries(
    Object.entries(live).map(([id, track]) => [id, track.stats]),
  );
  result.replay = Object.fromEntries(
    Object.entries(replay).map(([id, track]) => [id, track.stats]),
  );
  result.identity = {};
  for (const [id, track] of Object.entries(live)) {
    if (replay[id]) result.identity[id] = identity(track.segments, replay[id].segments);
  }
  const saveDirs = new Map(saveFolders(folder));
  result.saves = {};
  for (const [name, dir] of saveDirs) result.saves[name] = await saveStats(dir);
  result.fragments = fragmentIdentity(
    join(folder, "record", "dash"),
    join(folder, "postlive", "ytdlp"),
  );
  result.processing = processing(folder);
  if (compare) result.comparisons = await comparisons(folder, live, saveDirs, result.saves);
  writeFileSync(join(folder, "analysis.json"), `${JSON.stringify(result, null, 2)}\n`);
  return result;
}

/** Every direct track in `dir`: its segments by sequence and their statistics. */
function tracks(dir) {
  if (!existsSync(dir)) return {};
  const info = existsSync(join(dir, "info.json"))
    ? JSON.parse(readFileSync(join(dir, "info.json"), "utf8"))
    : null;
  const result = {};
  for (const id of readdirSync(dir, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => entry.name)) {
    const format = info?.formats?.find((item) => item.format_id === id);
    const audio = format ? format.acodec !== "none" : true;
    const video = format ? format.vcodec !== "none" : true;
    result[id] = {
      dir: join(dir, id),
      audio,
      ...trackStats(readLog(join(dir, id, "log.jsonl")), { audio, video }),
    };
  }
  return result;
}

export function trackStats(entries, kind = {}) {
  const segments = new Map();
  const errors = {};
  const playlistErrors = {};
  const recovered = new Set();
  const failed = new Set();
  let skipped = 0;
  let discontinuities = 0;
  const polls = [];
  for (const entry of entries) {
    switch (entry.event) {
      case "playlist":
        polls.push(entry);
        break;
      case "segment":
        segments.set(entry.sequence, entry);
        if (entry.attempt > 1) recovered.add(entry.sequence);
        if (entry.discontinuity) discontinuities++;
        break;
      case "segment_error":
        errors[entry.status ?? entry.error] = (errors[entry.status ?? entry.error] ?? 0) + 1;
        break;
      case "segment_lost":
        failed.add(entry.sequence);
        break;
      case "window_skipped":
        skipped += entry.to - entry.from + 1;
        break;
      case "playlist_error":
        playlistErrors[entry.status ?? entry.error] =
          (playlistErrors[entry.status ?? entry.error] ?? 0) + 1;
        break;
    }
  }
  const sequences = [...segments.keys()].sort((a, b) => a - b);
  const durations = sequences
    .map((sequence) => segments.get(sequence).duration)
    .filter(Number.isFinite);
  const first = sequences[0] ?? null;
  const last = sequences.at(-1) ?? null;
  const gaps = [];
  for (let index = 1; index < sequences.length; index++) {
    if (sequences[index] > sequences[index - 1] + 1)
      gaps.push([sequences[index - 1] + 1, sequences[index] - 1]);
  }
  const widest = polls.reduce(
    (best, poll) => (poll.count > (best?.count ?? -1) ? poll : best),
    undefined,
  );
  const start = polls[0];
  return {
    segments,
    stats: {
      ...kind,
      first,
      last,
      saved: sequences.length,
      gaps,
      missing: gaps.reduce((sum, [from, to]) => sum + to - from + 1, 0),
      lost: [...failed].sort((a, b) => a - b),
      skippedBeforeSeen: skipped,
      discontinuities,
      segment:
        durations.length > 0
          ? { median: median(durations), min: Math.min(...durations), max: Math.max(...durations) }
          : null,
      seconds: round(durations.reduce((sum, value) => sum + value, 0)),
      targets: [...new Set(polls.map((poll) => poll.target))],
      polls: polls.length,
      startWindow: start
        ? { first: start.first, last: start.last, count: start.count, seconds: start.seconds }
        : null,
      widestWindow: widest
        ? { first: widest.first, last: widest.last, count: widest.count, seconds: widest.seconds }
        : null,
      endWindow: polls.at(-1)
        ? {
            first: polls.at(-1).first,
            last: polls.at(-1).last,
            count: polls.at(-1).count,
            ended: Boolean(polls.at(-1).ended),
          }
        : null,
      fromZero: start ? start.first === 0 : null,
      errors,
      recovered: recovered.size,
      playlistErrors,
      began: entries[0]?.t ?? null,
      finished: entries.at(-1)?.t ?? null,
    },
  };
}

/** Sequences in both captures, and whether their bytes match. */
export function identity(recorded, replayed) {
  const result = { both: 0, identical: 0, different: [], onlyRecording: 0, onlyReplay: 0 };
  for (const [sequence, segment] of recorded) {
    const other = replayed.get(sequence);
    if (!other) {
      result.onlyRecording++;
      continue;
    }
    result.both++;
    if (other.sha256 === segment.sha256) result.identical++;
    else
      result.different.push({ sequence, recordedBytes: segment.bytes, replayBytes: other.bytes });
  }
  for (const sequence of replayed.keys()) if (!recorded.has(sequence)) result.onlyReplay++;
  return result;
}

function saveFolders(folder) {
  const found = [
    ["hls", join(folder, "record", "hls")],
    ["dash", join(folder, "record", "dash")],
    ["replay", join(folder, "postlive", "ytdlp")],
  ];
  if (existsSync(folder)) {
    for (const name of readdirSync(folder).sort()) {
      if (name.startsWith("vod")) found.push([name, join(folder, name, "ytdlp")]);
    }
  }
  return found.filter(([, dir]) => existsSync(join(dir, "result.json")));
}

/** The merged file a yt-dlp save produced, or a partial one when it was stopped. */
function mediaFile(dir) {
  const names = readdirSync(dir).filter(
    (name) =>
      name.startsWith("media.") && !/\.(json|jsonl|jpg|webp|png|ytdl)$|part-Frag/.test(name),
  );
  const finished = names.filter((name) => !name.endsWith(".part") && !/\.f[\w-]+\.\w+$/.test(name));
  const pick = finished.length > 0 ? finished : names;
  return pick.length > 0 ? join(dir, pick.sort()[0]) : undefined;
}

async function saveStats(dir) {
  const result = JSON.parse(readFileSync(join(dir, "result.json"), "utf8"));
  const lines = readLog(join(dir, "log.jsonl"))
    .filter((entry) => entry.event === "out")
    .map((entry) => entry.line);
  const httpErrors = {};
  for (const line of lines) {
    for (const match of line.matchAll(/HTTP Error (\d{3})/g))
      httpErrors[match[1]] = (httpErrors[match[1]] ?? 0) + 1;
  }
  const startLine = lines.find((line) => /Duration: N\/A, start: [\d.]+/.test(line));
  const file = mediaFile(dir);
  return {
    exit: result.code ?? null,
    stopped: Boolean(result.stopped),
    seconds: round((Date.parse(result.ended) - Date.parse(result.started)) / 1000),
    started: result.started,
    httpErrors,
    skippedFragments: lines.filter((line) =>
      /[Ss]kipping fragment|fragment not found|Giving up/.test(line),
    ).length,
    ffmpegStart: startLine ? Number(startLine.match(/start: ([\d.]+)/)[1]) : null,
    file: file ? basename(file) : null,
    probe: file ? await probeFile(file) : null,
  };
}

async function probeFile(path) {
  try {
    const { stdout } = await capture(bundled("ffprobe"), [
      "-v",
      "error",
      "-show_entries",
      "format=duration,start_time:stream=codec_type,codec_name,height",
      "-of",
      "json",
      path,
    ]);
    const data = JSON.parse(stdout);
    return {
      duration: round(Number(data.format?.duration)),
      start: round(Number(data.format?.start_time)),
      streams: (data.streams ?? []).map((stream) =>
        [stream.codec_type, stream.codec_name, stream.height].filter(Boolean).join(" "),
      ),
    };
  } catch (error) {
    return { error: error.message.slice(0, 200) };
  }
}

/** Fragments that yt-dlp kept, by format and index, live against post-live. */
function fragmentIdentity(recorded, replayed) {
  const read = (dir) => {
    const result = new Map();
    if (!existsSync(dir)) return result;
    for (const name of readdirSync(dir)) {
      const match = name.match(/\.f([\w-]+)\.\w+\.part-Frag(\d+)$/);
      if (match) result.set(`${match[1]}#${match[2]}`, sha256(join(dir, name)));
    }
    return result;
  };
  const live = read(recorded);
  const post = read(replayed);
  if (live.size === 0 || post.size === 0) return { recorded: live.size, replay: post.size };
  let both = 0;
  let identical = 0;
  for (const [key, hash] of live) {
    if (!post.has(key)) continue;
    both++;
    if (post.get(key) === hash) identical++;
  }
  return { recorded: live.size, replay: post.size, both, identical };
}

const sha256 = (path) => createHash("sha256").update(readFileSync(path)).digest("hex");

/** When the replay appeared and when processing ended, against the stream's end. */
function processing(folder) {
  const entries = [];
  if (existsSync(folder)) {
    for (const name of readdirSync(folder)) {
      entries.push(
        ...readLog(join(folder, name, "watch.jsonl")).filter(
          (entry) => entry.event === "watch" && entry.parsed,
        ),
      );
    }
  }
  if (entries.length === 0) return null;
  entries.sort((a, b) => Date.parse(a.t) - Date.parse(b.t));
  const endText = entries.find((entry) => entry.endTimestamp)?.endTimestamp;
  const startText = entries.find((entry) => entry.startTimestamp)?.startTimestamp;
  const end = Date.parse(endText ?? "");
  const minutes = (time) =>
    Number.isFinite(end) ? round((Date.parse(time) - end) / 60_000) : null;
  const firstProcessed = entries.findIndex((entry) => entry.processed);
  const replay = entries.find((entry) => entry.isPostLiveDvr);
  const before = firstProcessed > 0 ? entries[firstProcessed - 1] : null;
  const processed = firstProcessed >= 0 ? entries[firstProcessed] : null;
  return {
    polls: entries.length,
    broadcastSeconds:
      Number.isFinite(end) && startText ? round((end - Date.parse(startText)) / 1000) : null,
    replaySeenAfterMinutes: replay ? minutes(replay.t) : null,
    replayLengthSeconds: replay?.lengthSeconds ?? null,
    lastUnprocessedAfterMinutes: before ? minutes(before.t) : null,
    processedSeenAfterMinutes: processed ? minutes(processed.t) : null,
    processedLengthSeconds: processed?.lengthSeconds ?? null,
    processedApproxDurationMs: processed?.approxDurationMs ?? null,
  };
}

/** Where each sequence starts on the sequence clock, filling unknown lengths with the median. */
export function sequenceClock(segments) {
  const known = [...segments.values()].map((segment) => segment.duration).filter(Number.isFinite);
  const fill = known.length > 0 ? median(known) : 2;
  const length = (sequence) => segments.get(sequence)?.duration ?? fill;
  const cache = new Map();
  return (sequence) => {
    if (cache.has(sequence)) return cache.get(sequence);
    let position = 0;
    for (let index = 0; index < sequence; index++) position += length(index);
    cache.set(sequence, position);
    return position;
  };
}

/** Contiguous runs of the recorded sequences as files on the sequence clock. */
function representative(track, dir) {
  const sequences = [...track.segments.keys()].sort((a, b) => a - b);
  const clock = sequenceClock(track.segments);
  const runs = [];
  for (const sequence of sequences) {
    const run = runs.at(-1);
    if (run && sequence === run.at(-1) + 1) run.push(sequence);
    else runs.push([sequence]);
  }
  mkdirSync(dir, { recursive: true });
  const init = join(track.dir, "init.mp4");
  return runs.map((run, index) => {
    const extension = existsSync(init) ? "mp4" : "ts";
    const path = join(dir, `representative-${index}.${extension}`);
    rmSync(path, { force: true });
    if (existsSync(init)) appendFileSync(path, readFileSync(init));
    for (const sequence of run) {
      appendFileSync(
        path,
        readFileSync(join(track.dir, segmentName(sequence, existsSync(init) ? "m4s" : "ts"))),
      );
    }
    const length = run.reduce(
      (sum, sequence) => sum + (track.segments.get(sequence).duration ?? 0),
      0,
    );
    return { path, map: [{ at: 0, broadcast: round(clock(run[0])), length: round(length) }] };
  });
}

async function comparisons(folder, live, saveDirs, saves) {
  const track = Object.values(live).find((item) => item.audio && item.segments.size > 0);
  if (!track) return { skipped: "no recorded segments with audio" };
  const dir = join(folder, "analysis");
  const parts = representative(track, dir);
  const candidates = {};
  for (const [name, save] of Object.entries(saves)) {
    if (save.file) candidates[name] = join(saveDirs.get(name), save.file);
  }
  if (Object.keys(candidates).length === 0) return { skipped: "no saved versions" };
  const request = join(dir, "compare-request.json");
  writeFileSync(request, JSON.stringify({ parts, candidates }, null, 2));
  const { stdout } = await capture(
    process.execPath,
    [
      "tools/dev/run.mjs",
      "core",
      "run",
      "--quiet",
      "--locked",
      "--release",
      "-p",
      "fermata-core",
      "--example",
      "live-study-compare",
      "--",
      request,
    ],
    { cwd: repo },
  );
  const results = JSON.parse(stdout);
  return Object.fromEntries(
    Object.entries(results).map(([name, comparison]) => [name, summarizeComparison(comparison)]),
  );
}

function summarizeComparison(comparison) {
  const seconds = (ranges) =>
    round(ranges.reduce((sum, range) => sum + range.end - range.start, 0));
  return {
    verdict: comparison.verdict,
    reasons: comparison.reasons.map((reason) => reason.kind),
    defects: comparison.defects.map((defect) => ({
      kind: defect.kind,
      start: round(defect.start, 1),
      end: round(defect.end, 1),
    })),
    spans: comparison.map.map((span) => ({
      at: round(span.at, 2),
      broadcast: round(span.broadcast, 2),
      length: round(span.length, 1),
      offset: round(span.broadcast - span.at, 2),
    })),
    recorded: round(comparison.recorded, 1),
    candidateLength: round(comparison.candidate_length, 1),
    coveredRecording: seconds(comparison.coverage.representative),
    coveredCandidate: seconds(comparison.coverage.candidate),
    matchRate: comparison.match_rate === null ? null : round(comparison.match_rate, 3),
    elapsed: round(comparison.elapsed.secs + comparison.elapsed.nanos / 1e9, 1),
  };
}

/** The Markdown summary of analyzed folders. */
function summary(results) {
  const lines = ["## P17 results", ""];
  for (const result of results) {
    lines.push(`### ${result.label}`, "");
    for (const [kind, tracksById] of [
      ["Recording", result.recording],
      ["Post-live replay", result.replay],
    ]) {
      for (const [id, stats] of Object.entries(tracksById))
        lines.push(...trackLines(kind, id, stats));
    }
    for (const [id, match] of Object.entries(result.identity)) {
      const different = match.different.length;
      lines.push(
        `- Replay against recording, format ${id}: ${match.both} sequences in both, ${match.identical} byte-identical, ${different} different${
          different
            ? ` (${match.different
                .slice(0, 5)
                .map((item) => item.sequence)
                .join(", ")}${different > 5 ? ", …" : ""})`
            : ""
        }, ${match.onlyRecording} only recorded, ${match.onlyReplay} only in the replay.`,
      );
    }
    if (result.fragments.both !== undefined) {
      lines.push(
        `- DASH fragments kept live and post-live: ${result.fragments.both} in both, ${result.fragments.identical} byte-identical.`,
      );
    }
    const saves = Object.entries(result.saves);
    if (saves.length > 0) {
      lines.push(
        "",
        "| yt-dlp save | Exit | Media | Start | HTTP errors | Skipped fragments |",
        "| --- | --- | --- | --- | --- | --- |",
      );
      for (const [name, save] of saves) {
        const media = save.probe?.duration
          ? `${save.probe.duration} s, ${save.probe.streams.join(", ")}`
          : "none";
        const start = save.ffmpegStart === null ? "-" : `${save.ffmpegStart} s`;
        lines.push(
          `| ${name} | ${save.exit ?? "-"}${save.stopped ? " (stopped)" : ""} | ${media} | ${start} | ${counts(save.httpErrors)} | ${save.skippedFragments} |`,
        );
      }
    }
    const comparisonsByName = result.comparisons ?? {};
    if (comparisonsByName.skipped)
      lines.push("", `Comparison skipped: ${comparisonsByName.skipped}.`);
    else if (Object.keys(comparisonsByName).length > 0) {
      lines.push(
        "",
        "| Against the sequence clock | Verdict | Offset (broadcast - file) | Covered | Defects | Match | Time |",
        "| --- | --- | --- | --- | --- | --- | --- |",
      );
      for (const [name, item] of Object.entries(comparisonsByName)) {
        const offsets =
          item.spans.map((span) => `${sign(span.offset)} s from ${span.at} s`).join("; ") || "-";
        const defects =
          item.defects.map((defect) => `${defect.kind} ${defect.start}-${defect.end}`).join("; ") ||
          "none";
        const verdict = [item.verdict, ...item.reasons].join(", ");
        lines.push(
          `| ${name} | ${verdict} | ${offsets} | ${item.coveredCandidate} of ${item.recorded} s | ${defects} | ${item.matchRate ?? "-"} | ${item.elapsed} s |`,
        );
      }
    }
    const timing = result.processing;
    if (timing) {
      lines.push(
        "",
        `- Watch page: ${timing.polls} polls. Broadcast ${timing.broadcastSeconds ?? "?"} s. Post-live replay seen ${after(timing.replaySeenAfterMinutes)} with \`lengthSeconds\` ${timing.replayLengthSeconds ?? "-"}. Processed between ${after(timing.lastUnprocessedAfterMinutes)} and ${after(timing.processedSeenAfterMinutes)}, \`lengthSeconds\` ${timing.processedLengthSeconds ?? "-"}, \`approxDurationMs\` ${timing.processedApproxDurationMs ?? "-"}.`,
      );
    }
    lines.push("");
  }
  return `${lines.join("\n").trimEnd()}\n`;
}

function trackLines(kind, id, stats) {
  const what = [stats.video ? "video" : null, stats.audio ? "audio" : null]
    .filter(Boolean)
    .join(" and ");
  const segment = stats.segment
    ? `${stats.segment.median} s segments (${stats.segment.min}-${stats.segment.max}), target ${stats.targets.join("/")}`
    : "no segments";
  const gaps =
    stats.gaps.length > 0
      ? stats.gaps.map(([from, to]) => (from === to ? from : `${from}-${to}`)).join(", ")
      : "none";
  const window = (item) =>
    item
      ? `${item.first}-${item.last} (${item.count} segments${item.seconds !== undefined ? `, ${item.seconds} s` : ""})`
      : "-";
  return [
    `- ${kind}, format ${id} (${what || "unknown"}): sequences ${stats.first ?? "-"}-${stats.last ?? "-"}, ${stats.saved} saved, ${stats.seconds} s, gaps ${gaps}, ${segment}.`,
    `  Window at start ${window(stats.startWindow)}, widest ${window(stats.widestWindow)}, at end ${window(stats.endWindow)}${stats.endWindow?.ended ? " ended" : ""}. Starts at sequence 0: ${stats.fromZero ? "yes" : "no"}. Left the window before being seen: ${stats.skippedBeforeSeen}. Discontinuities: ${stats.discontinuities}.`,
    `  Segment errors ${counts(stats.errors)}, ${stats.recovered} recovered on retry, ${stats.lost.length} lost. Playlist errors ${counts(stats.playlistErrors)}.`,
  ];
}

const counts = (object) =>
  Object.entries(object)
    .map(([key, value]) => `${key} ×${value}`)
    .join(", ") || "none";
const after = (minutes) => (minutes === null ? "?" : `${minutes} min after the end`);
const sign = (value) => (value >= 0 ? `+${value}` : `${value}`);

/** Throws when `text` holds a URL, a host, a video ID of the study, or a local path. */
export function assertClean(text, folders) {
  const forbidden = ["://", "www.", "youtube", "googlevideo", "youtu.be", "127.0.0.1", homedir()];
  for (const folder of folders) {
    forbidden.push(resolve(folder));
    const source = join(folder, "source.json");
    if (existsSync(source)) {
      try {
        forbidden.push(videoId(JSON.parse(readFileSync(source, "utf8")).url));
      } catch {
        // A source without an ID adds nothing to look for.
      }
    }
  }
  const found = forbidden.filter((item) => item && text.toLowerCase().includes(item.toLowerCase()));
  if (found.length > 0)
    throw new Error(`The summary would leak ${found.length} identifying string(s). Not written.`);
}

/** Analyzes each folder and writes the summary to `out`, or prints it. */
export async function analyze(folders, { out, compare = true } = {}) {
  const results = [];
  for (const folder of folders) results.push(await analyzeFolder(folder, { compare }));
  const text = summary(results);
  assertClean(text, folders);
  if (out) writeFileSync(out, text);
  else console.log(text);
  return results;
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

function round(value, digits = 3) {
  if (!Number.isFinite(value)) return null;
  const scale = 10 ** digits;
  return Math.round(value * scale) / scale;
}
