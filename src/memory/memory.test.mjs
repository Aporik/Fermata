import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";

// The app's modules name their imports without extensions, as the bundler resolves them.
registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (error) {
      if (!specifier.startsWith(".")) throw error;
      return next(`${specifier}.ts`, context);
    }
  },
});

const { soundAt, spansOf } = await import("./clock.ts");
const rows = await import("./rows.ts");
const { appendNote } = await import("./source.ts");

const broadcast = { item: "5", title: "Radio", date: "2026-03-02", hasMedia: true };
const line = (startS, text, extra = {}) => ({
  startS,
  endS: startS + 5,
  text,
  textKo: null,
  afterSong: null,
  beforeSong: null,
  ...extra,
});

test("a live recording plays from the file that holds each part of the broadcast", () => {
  const spans = spansOf({
    version: "a",
    program: {
      length: 3700,
      pieces: [
        { start: 751, end: 2000, version: "a", at: 0, sound: null },
        { start: 2060, end: 3700, version: "b", at: 30, sound: { version: "c", at: 5 } },
      ],
    },
  });
  const at = (seconds) => {
    const found = soundAt(spans, seconds);
    return found && [found.span.version, found.file];
  };
  assert.deepEqual(at(800), ["a", 49]);
  // The recording began late, and later missed a minute.
  assert.deepEqual(at(0), ["a", 0]);
  assert.deepEqual(at(2030), ["c", 5]);
  // An excerpt sounds over a silent picture.
  assert.deepEqual(at(2070), ["c", 15]);
  assert.equal(at(3700), undefined);
});

test("a lone version plays on its own clock, and an unsaved item has no sound", () => {
  assert.equal(soundAt(spansOf({ version: "a", program: null }), 90).file, 90);
  assert.deepEqual(spansOf({ version: null, program: null }), []);
});

test("broadcasts narrow to a song, and a search shows its hits or where they fall", () => {
  const streams = [
    { ...broadcast, item: "1", songs: ["rain"] },
    { ...broadcast, item: "2", songs: [] },
  ];
  const keys = (found, options) => rows.rowsOf(found, options).map(({ key }) => key);
  const listed = { kind: "streams", streams };
  assert.deepEqual(keys(listed, { spread: false }), ["1", "2"]);
  assert.deepEqual(keys(listed, { song: "rain", spread: false }), ["1"]);
  const hit = { ...broadcast, chunkIdx: 3, lineIdx: 14, line: line(90, "hi") };
  const search = {
    kind: "search",
    results: { hits: [hit], streams: [{ ...broadcast, cells: [] }] },
  };
  assert.equal(rows.rowsOf(search, { spread: false })[0].kind, "hit");
  assert.equal(rows.rowsOf(search, { spread: true })[0].kind, "spread");
});

test("the arrow keys stop at both ends of the list", () => {
  const list = [{ key: "a" }, { key: "b" }, { key: "c" }];
  const beside = (key, delta) => rows.rowBeside(list, key, delta)?.key;
  assert.equal(beside("a", 1), "b");
  assert.equal(beside("a", -1), "a");
  assert.equal(beside("c", 1), "c");
  assert.equal(rows.rowBeside([], undefined, 1), undefined);
});

test("a hit opens a minute on both sides of its line, and a strip its best five minutes", () => {
  const hit = { ...broadcast, startS: 80, line: line(90, "hi", { textKo: "안녕" }) };
  const scene = rows.sceneOf({ key: "h", kind: "hit", hit });
  assert.deepEqual([scene.at, scene.center, scene.reach], [90, 90, 60]);
  assert.equal(scene.said.textKo, "안녕");
  const cells = [0, 0.4, 1, 0.2].map((intensity, index) => ({ startS: index * 300, intensity }));
  const row = { key: "5", kind: "spread", stream: { ...broadcast, cells } };
  const best = rows.sceneOf(row);
  assert.deepEqual([best.at, best.center, best.reach], [600, 750, 150]);
  assert.equal(rows.sceneOf(row, 300).at, 300);
});

test("the script shows the songs that start inside it between the lines", () => {
  const lines = [line(100, "before"), line(160, "after")];
  const songs = [20, 130, 400].map((startS) => ({ key: `s${startS}`, title: "Rain", startS }));
  const script = rows.scriptOf(lines, songs, 60, 180);
  assert.deepEqual(
    script.map(({ kind, start }) => [kind, start]),
    [
      ["line", 100],
      ["song", 130],
      ["line", 160],
    ],
  );
  assert.equal(rows.lineAt(lines, 159.97).text, "after");
  assert.equal(rows.lineAt(lines, 120).text, "before");
  assert.equal(rows.lineAt(lines, 10), undefined);
});

test("a highlight says what was said, once, and never a bare count", () => {
  const moment = (kind, tS, label, quote) => ({ kind, tS, label, quote, quoteKo: null });
  const found = rows.highlightsOf([
    moment("announcement", 10, "発表", "A concert in May"),
    moment("reaction_peak", 20, "58", "A concert in May"),
    moment("reaction_peak", 30, "41", ""),
    moment("fan_stamp", 40, "The encore", ""),
    moment("summary_topic", 50, "Concerts", ""),
  ]);
  assert.deepEqual(
    found.map(({ at, said }) => [at, said.text]),
    [
      [10, "A concert in May"],
      [40, "The encore"],
    ],
  );
});

test("a line names the song it follows or leads to", () => {
  assert.equal(rows.songBeside({ afterSong: "k", beforeSong: null }, "Rain"), "Rain 직후");
  assert.equal(rows.songBeside({ afterSong: null, beforeSong: "k" }, "Rain"), "Rain 직전");
  assert.equal(rows.songBeside({ afterSong: "k", beforeSong: null }, null), undefined);
});

test("Watch opens at the moment, online where nothing is saved", () => {
  assert.equal(rows.watchHref(broadcast), "#play/5");
  assert.equal(rows.watchHref(broadcast, 754.8), "#play/5@754");
  assert.equal(rows.watchHref({ ...broadcast, hasMedia: false }, 754), "#play/5/online@754");
});

test("periods offer the last days and each month with a broadcast", () => {
  assert.deepEqual(
    rows.periodsOf([{ year: 2026, month: 3, count: 2 }]).map(({ label }) => label),
    ["전체", "최근 7일", "최근 30일", "2026년 3월"],
  );
});

test("a note goes on a line of its own, below what the person wrote", async () => {
  let notes = "";
  const organize = {
    userWork: async () => ({ notes }),
    setNotes: async (_, next) => {
      notes = next;
    },
  };
  const said = { text: "hello", textKo: "반가운\n인사" };
  await appendNote(organize, "5", rows.noteLine(754.2, said));
  assert.equal(notes, "12:34 반가운 인사");
  notes = "Mine";
  await appendNote(organize, "5", rows.noteLine(3605, { text: "hello", textKo: null }));
  assert.equal(notes, "Mine\n1:00:05 hello");
  notes = "Mine\n";
  await appendNote(organize, "5", "0:09 bye");
  assert.equal(notes, "Mine\n0:09 bye");
});
