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

const view = await import("./view.ts");

const now = new Date(2026, 11, 20, 1, 30);
const at = (...parts) => new Date(...parts).getTime();

const items = new Map(
  [
    ["a", "Winter Live", "moon", "달빛 작업실"],
    ["b", "カバー集", "sun", "Sora Ch."],
  ].map(([id, title, channel, channelName]) => [id, { id, title, channel, channelName }]),
);
const shot = (id, item, taken, seconds = 0) => ({
  id,
  item,
  file: `Saved name ${id}.png`,
  seconds,
  picture: taken ? { width: 16, height: 9 } : null,
  taken,
});
const ids = (groups) => groups.map(({ label, shots }) => [label, ...shots.map((s) => s.shot.id)]);

test("headings get coarser as the list goes back", () => {
  const cases = [
    [at(2026, 11, 20, 0, 5), "오늘"],
    // Less than two hours ago, but before midnight.
    [at(2026, 11, 19, 23, 59), "어제"],
    [at(2026, 11, 18), "12월 18일 금요일"],
    [at(2026, 10, 21), "11월 21일 토요일"],
    [at(2026, 10, 20), "11월"],
    [at(2025, 11, 31), "2025년 12월"],
    [at(2024, 11, 31), "2024년"],
    // The clock went back since.
    [at(2026, 11, 21), "오늘"],
  ];
  for (const [when, label] of cases) assert.equal(view.periodOf(when, now), label);
  assert.equal(view.periodOf(at(2026, 11, 20), new Date(2027, 0, 5)), "2026년 12월 20일 일요일");
});

test("a screenshot without its PNG stays beside its neighbours", () => {
  const found = {
    screenshots: [
      shot("1", "a", new Date(2026, 11, 20).toISOString()),
      shot("2", "a", null),
      shot("3", "gone", new Date(2026, 11, 18).toISOString()),
      shot("4", "b", null),
    ],
  };
  const shots = view.shotsOf(found, items);
  assert.equal(shots[2].title, "Saved name 3");
  assert.deepEqual(ids(view.groupShots(shots, "newest", now)), [
    ["오늘", "1"],
    ["12월 18일 금요일", "2", "3", "4"],
  ]);
  assert.deepEqual(ids(view.groupShots(shots, "oldest", now)), [
    ["12월 18일 금요일", "4", "3", "2"],
    ["오늘", "1"],
  ]);
  const none = view.shotsOf({ screenshots: [shot("5", "a", null)] }, items);
  assert.deepEqual(ids(view.groupShots(none, "newest", now)), [["날짜 미상", "5"]]);
});

test("by video, screenshots go in the order they are in it", () => {
  const taken = new Date(2026, 11, 20).toISOString();
  const found = {
    screenshots: [shot("1", "b", taken, 90), shot("2", "a", taken, 5), shot("3", "b", taken, 10)],
  };
  assert.deepEqual(ids(view.groupShots(view.shotsOf(found, items), "video", now)), [
    ["カバー集", "3", "1"],
    ["Winter Live", "2"],
  ]);
});

test("each word may be in the record, its video's title or its channel", () => {
  const notes = [
    { id: "a", item: items.get("a"), text: "앙코르 다시" },
    { id: "b", item: items.get("b"), text: "ひかり" },
    { id: "gone", item: undefined, text: "앙코르" },
  ];
  const search = (query, channel = "") =>
    view.narrow(notes, { query, channel }, (note) => note.text).map(({ id }) => id);
  assert.deepEqual(search("  "), ["a", "b", "gone"]);
  assert.deepEqual(search("앙코르"), ["a", "gone"]);
  assert.deepEqual(search("WINTER 앙코르 달빛"), ["a"]);
  assert.deepEqual(search("かばー ヒカリ"), ["b"]);
  assert.deepEqual(search("", "sun"), ["b"]);
  assert.deepEqual(search("앙코르", "sun"), []);
});

const clip = (id, name, start, end, created) => ({ id, name, start, end, created });
const work = (item, edited, clips, notes = "") => ({ item, edited, video: true, notes, clips });
const day = (date) => `2026-12-${date}T00:00:00Z`;
const nothing = new Map();

test("clips sort by when they were made, by name and by length", () => {
  const found = {
    work: [
      work("a", day(20), [clip("1", "곡 10", 0, 5, day(10)), clip("2", "곡 2", 0, 60, day(19))]),
      work("b", day(18), [clip("3", "가", 10, 20, day(15))]),
    ],
  };
  const clips = view.clipsOf(found, items, nothing);
  const sorted = (sort) => view.sortClips(clips, sort).map((found) => found.clip.id);
  assert.deepEqual(sorted("newest"), ["2", "3", "1"]);
  assert.deepEqual(sorted("oldest"), ["1", "3", "2"]);
  assert.deepEqual(sorted("name"), ["3", "2", "1"]);
  assert.deepEqual(sorted("longest"), ["2", "3", "1"]);
});

test("a clip without a time counts as made at its item's last change, before the next clip", () => {
  const found = {
    work: [
      // The change was the newest clip, so the clips from before it are no newer.
      work("a", day(20), [clip("1", "", 0, 1), clip("2", "", 0, 1), clip("3", "", 0, 1, day(12))]),
      work("b", day(18), [clip("4", "", 0, 1, day(11)), clip("5", "", 0, 1), clip("6", "", 0, 1)]),
    ],
  };
  const clips = view.clipsOf(found, items, nothing);
  const sorted = (sort) => view.sortClips(clips, sort).map((found) => found.clip.id);
  assert.deepEqual(sorted("newest"), ["6", "5", "3", "2", "1", "4"]);
  assert.deepEqual(sorted("oldest"), ["4", "1", "2", "3", "5", "6"]);
});

test("an item edited here shows what it holds now", () => {
  const found = {
    work: [
      work("a", day(20), [clip("1", "앙코르", 0, 5)], "다시 듣기"),
      work("b", day(18), [], "ひかり"),
    ],
  };
  const saved = new Map([["a", { notes: "", clips: [clip("1", "앙코르", 0, 5)] }]]);
  assert.deepEqual(
    view.notesOf(found, items, saved).map(({ id, text }) => [id, text]),
    [["b", "ひかり"]],
  );
  assert.equal(view.clipsOf(found, items, saved).length, 1);
});
