// Runs the study end to end without YouTube: `stream` publishes to a local ffmpeg RTMP server
// that writes a live HLS playlist, a local HTTP server serves it, `record` and `postlive` fetch
// it directly, ffmpeg makes two stand-in VODs from the segments, and `analyze` compares them.
// The server refuses one segment once with 403 and alters one segment of the replay, so the
// logs and the byte comparison must show both.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { analyze } from "./analyze.mjs";
import { postlive, record } from "./capture.mjs";
import { bundled, capture, jsonLog, killTree, readLog, sleep } from "./common.mjs";
import { parsePlaylist } from "./hls.mjs";
import { stream } from "./stream.mjs";

const KEY = "selftest-key-0123";
const DURATION = 90;
const OUTAGE = { at: 60, length: 6 };
const LEAD = 1.5;
const TRIM = 4;
// The comparator needs a piece of about 20 seconds or more before a cut to place it.
const CUT = [30, 40];

export async function selftest({ keep, signal }) {
  const work = keep ?? mkdtempSync(join(tmpdir(), "fermata-live-study-"));
  const study = join(work, "standin");
  const hls = join(work, "hls");
  mkdirSync(hls, { recursive: true });
  console.log(`Working in ${work}`);

  let ended = false;
  const refused = new Set();
  const http = createServer((request, response) => {
    const [, mode, name] = new URL(request.url, "http://localhost").pathname.split("/");
    const file = join(hls, name ?? "");
    if (!["live", "replay"].includes(mode) || !existsSync(file) || (mode === "replay" && !ended)) {
      response.writeHead(404).end();
      return;
    }
    let data = readFileSync(file);
    const sequence = Number(name.match(/^seg(\d+)\.ts$/)?.[1]);
    if (mode === "live" && sequence === 3 && !refused.has(sequence)) {
      refused.add(sequence);
      response.writeHead(403).end();
      return;
    }
    if (mode === "replay" && sequence === 5) {
      data = Buffer.from(data);
      data[data.length - 1] ^= 0xff;
    }
    response.writeHead(200).end(data);
  });
  const httpPort = await listen(http);
  const rtmpPort = await freePort();

  let listening = true;
  let listener;
  const listeners = (async () => {
    while (listening && !signal?.aborted) {
      listener = spawn(
        bundled("ffmpeg"),
        [
          "-hide_banner",
          "-loglevel",
          "error",
          "-listen",
          "1",
          "-i",
          `rtmp://127.0.0.1:${rtmpPort}/live2/standin`,
          "-c",
          "copy",
          "-f",
          "hls",
          "-hls_time",
          "2",
          "-hls_list_size",
          "0",
          "-start_number",
          "0",
          "-hls_flags",
          "append_list+omit_endlist+temp_file+program_date_time",
          "-hls_segment_filename",
          join(hls, "seg%05d.ts"),
          join(hls, "live.m3u8"),
        ],
        { stdio: "ignore", windowsHide: true },
      );
      await new Promise((resolveExit) => listener.on("close", resolveExit));
    }
  })();

  await sleep(1000, signal);
  try {
    const streamLog = jsonLog(join(study, "stream.jsonl"), { secrets: [KEY], prefix: "stream: " });
    const streaming = stream({
      server: `rtmp://127.0.0.1:${rtmpPort}/live2`,
      key: KEY,
      duration: DURATION,
      outages: [OUTAGE],
      size: "640x360",
      log: streamLog,
      signal,
    });
    await sleep(8000, signal);
    const recording = record({
      folder: study,
      manifest: `http://127.0.0.1:${httpPort}/live/live.m3u8`,
      idle: 20,
      signal,
    });
    await streaming;
    await sleep(3000, signal);
    listening = false;
    killTree(listener?.pid);
    await listeners;
    appendFileSync(join(hls, "live.m3u8"), "#EXT-X-ENDLIST\n");
    ended = true;
    await recording;
    await postlive({
      folder: study,
      manifest: `http://127.0.0.1:${httpPort}/replay/live.m3u8`,
      signal,
    });
    await makeVods(hls, study);
    assert.ok(
      !readFileSync(join(study, "stream.jsonl"), "utf8").includes(KEY),
      "the stream log holds the key",
    );

    const [result] = await analyze([study], { out: join(work, "summary.md") });
    const summaryText = readFileSync(join(work, "summary.md"), "utf8");
    console.log(`\n${summaryText}`);
    check(result, hls, study);
    console.log("Selftest passed.");
  } finally {
    listening = false;
    killTree(listener?.pid);
    http.close();
  }
}

/** A VOD with a lead-in of silence, and one with its start trimmed and a middle range cut. */
async function makeVods(hls, study) {
  const playlist = parsePlaylist(readFileSync(join(hls, "live.m3u8"), "utf8"), "file:///");
  const all = join(hls, "all.ts");
  writeFileSync(
    all,
    Buffer.concat(
      playlist.segments.map((segment) => readFileSync(join(hls, segment.uri.split("/").at(-1)))),
    ),
  );
  const normalize = "asetpts=PTS-STARTPTS";
  const versions = {
    vod: [
      "-filter_complex",
      `anullsrc=r=48000:cl=stereo:d=${LEAD}[lead];[0:a]${normalize}[main];[lead][main]concat=n=2:v=0:a=1[a]`,
      "-map",
      "[a]",
    ],
    "vod-edited": [
      "-af",
      `${normalize},aselect='gte(t,${TRIM})*not(between(t,${CUT[0]},${CUT[1]}))',asetpts=N/SR/TB`,
    ],
  };
  for (const [name, filter] of Object.entries(versions)) {
    const dir = join(study, name, "ytdlp");
    mkdirSync(dir, { recursive: true });
    const started = new Date().toISOString();
    await capture(bundled("ffmpeg"), [
      "-hide_banner",
      "-loglevel",
      "error",
      "-y",
      "-i",
      all,
      ...filter,
      "-c:a",
      "libopus",
      "-b:a",
      "96k",
      join(dir, "media.mka"),
    ]);
    writeFileSync(
      join(dir, "result.json"),
      JSON.stringify({
        label: name,
        started,
        ended: new Date().toISOString(),
        code: 0,
        stopped: false,
      }),
    );
  }
}

function check(result, hls, study) {
  const listed = parsePlaylist(readFileSync(join(hls, "live.m3u8"), "utf8"), "file:///").segments
    .length;
  const recorded = result.recording.manifest;
  assert.equal(recorded.saved, listed, "the recording saved every listed segment");
  assert.deepEqual(recorded.gaps, [], "the recording has no gaps");
  assert.equal(recorded.first, 0);
  assert.equal(recorded.errors[403], 1, "the refused segment was logged");
  assert.equal(recorded.recovered, 1, "the refused segment was retried");
  const identical = result.identity.manifest;
  assert.equal(identical.both, listed);
  assert.deepEqual(
    identical.different.map((item) => item.sequence),
    [5],
    "only the altered segment differs",
  );

  const plain = result.comparisons.vod;
  assert.equal(plain.verdict, "equivalent", `the stand-in VOD compared ${JSON.stringify(plain)}`);
  assert.ok(
    plain.spans.every((span) => Math.abs(span.offset + LEAD) < 0.3),
    `the lead-in shows as an offset: ${JSON.stringify(plain.spans)}`,
  );
  const edited = result.comparisons["vod-edited"];
  const kinds = new Set(edited.defects.map((defect) => defect.kind));
  assert.equal(edited.verdict, "defects", `the edited VOD compared ${JSON.stringify(edited)}`);
  assert.ok(
    kinds.has("missing_start") && kinds.has("cut"),
    `the trim and the cut were found: ${[...kinds].join(", ")}`,
  );

  const sessions = readLog(join(study, "stream.jsonl")).filter(
    (entry) => entry.event === "session_start",
  );
  assert.equal(sessions.length, 2, "the outage split the stream into two sessions");
}

function listen(server) {
  return new Promise((resolveListen) =>
    server.listen(0, "127.0.0.1", () => resolveListen(server.address().port)),
  );
}

async function freePort() {
  const server = net.createServer();
  const port = await listen(server);
  await new Promise((resolveClose) => server.close(resolveClose));
  return port;
}
