import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { assertClean, identity, sequenceClock, trackStats } from "./analyze.mjs";
import { cadence } from "./capture.mjs";
import { redact, videoId } from "./common.mjs";
import { parsePlaylist } from "./hls.mjs";
import { ChunkReader, FlvReader, amfDecode, amfEncode, chunkMessage } from "./rtmp.mjs";
import { parseOutages, sessions } from "./stream.mjs";
import { isProcessed, watchState } from "./youtube.mjs";

test("a live playlist lists segments by media sequence", () => {
  const playlist = parsePlaylist(
    [
      "#EXTM3U",
      "#EXT-X-TARGETDURATION:2",
      "#EXT-X-MEDIA-SEQUENCE:120",
      "#EXTINF:2.0,",
      "https://host/a/sq/120/seg.ts",
      "#EXT-X-DISCONTINUITY",
      "#EXTINF:1.5,",
      "seg121.ts",
    ].join("\n"),
    "https://host/a/b/playlist.m3u8",
  );
  assert.equal(playlist.target, 2);
  assert.equal(playlist.ended, false);
  assert.deepEqual(
    playlist.segments.map(({ sequence, duration, uri, discontinuity }) => [
      sequence,
      duration,
      uri,
      discontinuity,
    ]),
    [
      [120, 2, "https://host/a/sq/120/seg.ts", false],
      [121, 1.5, "https://host/a/b/seg121.ts", true],
    ],
  );
  assert.throws(
    () => parsePlaylist("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nx.m3u8", "https://host/"),
    /master/,
  );
});

test("AMF0 values survive a round trip", () => {
  const values = ["connect", 1, { app: "live2", nested: { ok: true } }, null, undefined, false];
  assert.deepEqual(amfDecode(amfEncode(values)), values);
});

test("chunked messages reassemble, including extended timestamps", () => {
  const reader = new ChunkReader();
  reader.chunkSize = 64;
  const payload = Buffer.alloc(200, 7);
  const bytes = Buffer.concat([
    chunkMessage({ csid: 3, timestamp: 5, type: 20, streamId: 0, payload }, 64),
    chunkMessage(
      { csid: 4, timestamp: 0x1000000, type: 8, streamId: 1, payload: payload.subarray(0, 90) },
      64,
    ),
  ]);
  const messages = [];
  for (let offset = 0; offset < bytes.length; offset += 7)
    messages.push(...reader.push(bytes.subarray(offset, offset + 7)));
  assert.deepEqual(
    messages.map(({ type, streamId, timestamp, payload: data }) => [
      type,
      streamId,
      timestamp,
      data.length,
    ]),
    [
      [20, 0, 5, 200],
      [8, 1, 0x1000000, 90],
    ],
  );
});

test("FLV tags come out whole across chunk boundaries", () => {
  const tag = (type, timestamp, data) => {
    const header = Buffer.alloc(11);
    header[0] = type;
    header.writeUIntBE(data.length, 1, 3);
    header.writeUIntBE(timestamp & 0xffffff, 4, 3);
    header[7] = timestamp >>> 24;
    const size = Buffer.alloc(4);
    size.writeUInt32BE(11 + data.length);
    return Buffer.concat([header, data, size]);
  };
  const flv = Buffer.concat([
    Buffer.from([0x46, 0x4c, 0x56, 1, 5, 0, 0, 0, 9, 0, 0, 0, 0]),
    tag(9, 40, Buffer.from("video")),
    tag(8, 0x01000020, Buffer.from("audio!")),
  ]);
  const reader = new FlvReader();
  const tags = [...reader.push(flv.subarray(0, 20)), ...reader.push(flv.subarray(20))];
  assert.deepEqual(
    tags.map(({ type, timestamp, data }) => [type, timestamp, data.toString()]),
    [
      [9, 40, "video"],
      [8, 0x01000020, "audio!"],
    ],
  );
});

test("outages split the stream into sessions", () => {
  assert.deepEqual(sessions(600, parseOutages("240:60", 600)), [
    { from: 0, to: 240 },
    { from: 300, to: 600 },
  ]);
  assert.throws(() => parseOutages("100:30,120:10", 600), /overlap/);
  assert.throws(() => parseOutages("590:30", 600), /end before/);
});

test("the watch page state reads processing without identifiers", () => {
  const player = {
    playabilityStatus: { status: "OK" },
    videoDetails: {
      videoId: "abcdefghijk",
      title: "secret title",
      isPostLiveDvr: true,
      lengthSeconds: "612",
    },
    streamingData: { adaptiveFormats: [{ approxDurationMs: "612000" }] },
    microformat: {
      playerMicroformatRenderer: {
        liveBroadcastDetails: { endTimestamp: "2026-12-18T01:00:00+00:00" },
      },
    },
  };
  const html = `<script>var ytInitialPlayerResponse = ${JSON.stringify(player)};var other = {"a": "}"};</script>`;
  const state = watchState(html);
  assert.equal(state.isPostLiveDvr, true);
  assert.equal(state.lengthSeconds, 612);
  assert.equal(state.processed, false);
  assert.ok(
    !JSON.stringify(state).includes("abcdefghijk") && !JSON.stringify(state).includes("secret"),
  );
  assert.equal(isProcessed({ ...state, isPostLiveDvr: false }), true);
  assert.equal(isProcessed({ ...state, isPostLiveDvr: false, approxDurationMs: null }), false);
});

test("processing checks follow the card's cadence", () => {
  const minute = 60_000;
  assert.equal(cadence(10 * minute), 5 * minute);
  assert.equal(cadence(90 * minute), 15 * minute);
  assert.equal(cadence(400 * minute), 60 * minute);
});

test("track statistics find gaps, errors, and the window", () => {
  const entries = [
    { event: "playlist", first: 0, last: 3, count: 4, seconds: 8, target: 2 },
    { event: "segment_error", sequence: 1, status: 403, attempt: 1 },
    ...[0, 1, 3].map((sequence) => ({
      event: "segment",
      sequence,
      duration: 2,
      sha256: `h${sequence}`,
      attempt: sequence === 1 ? 2 : 1,
    })),
    { event: "playlist", first: 2, last: 6, count: 5, seconds: 10, target: 2, ended: true },
  ];
  const { stats, segments } = trackStats(entries);
  assert.deepEqual(stats.gaps, [[2, 2]]);
  assert.deepEqual(stats.errors, { 403: 1 });
  assert.equal(stats.recovered, 1);
  assert.equal(stats.fromZero, true);
  assert.deepEqual(stats.widestWindow, { first: 2, last: 6, count: 5, seconds: 10 });
  const replay = new Map([
    [0, { sha256: "h0" }],
    [1, { sha256: "other" }],
    [4, { sha256: "h4" }],
  ]);
  const match = identity(segments, replay);
  assert.equal(match.identical, 1);
  assert.deepEqual(
    match.different.map((item) => item.sequence),
    [1],
  );
  assert.equal(match.onlyRecording, 1);
  assert.equal(match.onlyReplay, 1);
  assert.equal(sequenceClock(segments)(4), 8);
});

test("the summary guard refuses identifiers", () => {
  const folder = mkdtempSync(join(tmpdir(), "live-study-test-"));
  writeFileSync(
    join(folder, "source.json"),
    JSON.stringify({ url: "https://www.youtube.com/watch?v=abcdefghijk" }),
  );
  assert.throws(() => assertClean("video abcdefghijk", [folder]), /leak/);
  assert.throws(() => assertClean("see https://example.com", [folder]), /leak/);
  assertClean("| HTTP errors | 403 ×1 |", [folder]);
});

test("helpers", () => {
  assert.equal(videoId("https://youtu.be/abcdefghijk"), "abcdefghijk");
  assert.equal(videoId("https://www.youtube.com/live/abcdefghijk?si=x"), "abcdefghijk");
  assert.equal(redact("key=s3cr3t-key here", ["s3cr3t-key"]), "key=<redacted> here");
});
