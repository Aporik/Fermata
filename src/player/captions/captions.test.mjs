import assert from "node:assert/strict";
import test from "node:test";
import { createRoot, createSignal, flush } from "solid-js";
import { captionTrack, createCaptions } from "./captions.ts";

test("seeks in either direction through gaps, overlaps and exclusive ends", () => {
  const cues = [
    { start: 1, end: 8, text: "long" },
    { start: 2, end: 3, text: "short" },
    { start: 2, end: 4, text: "also" },
    { start: 10, end: 11, text: "last" },
  ];
  const track = captionTrack({ cues });
  const at = (seconds) => track(seconds, "original").original;
  assert.equal(at(0), "");
  assert.equal(at(2), "long\nshort\nalso");
  assert.equal(at(3), "long\nalso");
  assert.equal(at(10), "last");
  assert.equal(at(8), "");
  assert.equal(at(7.999), "long");
  assert.equal(at(1), "long");
  assert.equal(at(11), "");
  assert.equal(captionTrack({ cues: [] }), undefined);
});

test("a switch clears the old cue and only the latest clock can supply the embed", async (t) => {
  const pending = [];
  const read = (item, clock, alone) =>
    new Promise((resolve) => pending.push({ item, clock, alone, resolve }));
  const source = { captions: read, translated: read, listen: () => () => {} };
  const [request, switchTo] = createSignal({
    item: "a",
    clock: { on: "item" },
    alone: null,
    korean: false,
  });
  const shown = () => captionTrack(cues())(1, "original").original;
  const cues = createRoot((dispose) => {
    t.after(dispose);
    return createCaptions(request, source);
  });
  flush();
  const reply = async (index, text) => {
    pending[index].resolve([{ start: 0, end: 4, text }]);
    await new Promise(setImmediate);
    flush();
  };
  await reply(0, "automatic");
  assert.equal(shown(), "automatic");
  switchTo({ ...request() });
  flush();
  assert.equal(shown(), "automatic");
  await reply(1, "read again");
  assert.equal(shown(), "read again");
  switchTo({ ...request(), alone: "other" });
  flush();
  assert.equal(pending[2].alone, "other");
  assert.deepEqual(cues().cues, []);
  switchTo({
    item: "b",
    clock: { on: "remote", length: 10 },
    alone: null,
    korean: false,
  });
  flush();
  assert.equal(pending[3].clock.on, "remote");
  await reply(3, "embed");
  await reply(2, "late");
  assert.equal(shown(), "embed");
});

/** One sentence over two rows, an overlapping row that stays, and one more sentence. */
const cues = [
  { start: 0, end: 2, text: "前半" },
  { start: 3, end: 5, text: "後半。" },
  { start: 4, end: 6, text: "ok" },
  { start: 8, end: 9, text: "次。" },
];
const sentences = [
  { from: 0, to: 2, start: 0, end: 5, korean: "앞뒤 전부." },
  { from: 3, to: 4, start: 8, end: 9, korean: null },
];

test("the Korean of a sentence stays while its rows pass, and each mode keeps what has none", () => {
  const at = captionTrack({ revision: "r", cues, sentences });
  const lines = (original, korean, room) => ({ original, korean, room });
  assert.deepEqual(at(1, "both"), lines("前半", "앞뒤 전부.", true));
  // Between its rows, and where a seek lands inside it.
  assert.deepEqual(at(2.5, "both"), lines("", "앞뒤 전부.", true));
  assert.deepEqual(at(4.5, "both"), lines("後半。\nok", "앞뒤 전부.", true));
  assert.deepEqual(at(4.5, "korean"), lines("ok", "앞뒤 전부.", false));
  assert.deepEqual(at(5.5, "both"), lines("ok", "", false));
  // The original waits for its Korean without either moving later.
  assert.deepEqual(at(8, "korean"), lines("次。", "", false));
  assert.deepEqual(at(8, "both"), lines("次。", "", true));
  assert.deepEqual(at(1, "original"), lines("前半", "", false));
});

test("Korean lands on the list it was made for, also when a read crosses it", async (t) => {
  const pending = [];
  let tell;
  const source = {
    captions: () => new Promise((resolve) => pending.push(resolve)),
    translated: () => new Promise((resolve) => pending.push(resolve)),
    listen: (listener) => {
      tell = listener;
      return () => {};
    },
  };
  const [request, change] = createSignal({
    item: "a",
    clock: { on: "item" },
    alone: null,
    korean: true,
  });
  const captions = createRoot((dispose) => {
    t.after(dispose);
    return createCaptions(request, source);
  });
  flush();
  const reply = async (found) => {
    pending.shift()(found);
    await new Promise(setImmediate);
    flush();
  };
  const arrive = (revision, index, text) => {
    tell({ kind: "captions", revision, sentences: [{ index, text }] });
    flush();
  };
  const korean = () => captions().sentences?.map((sentence) => sentence.korean);
  await reply({ revision: "r", cues, sentences });
  arrive("older", 1, "늦은 것.");
  assert.deepEqual(korean(), ["앞뒤 전부.", null]);

  change({ ...request() });
  flush();
  arrive("r", 1, "다음.");
  await reply({ revision: "r", cues, sentences });
  assert.deepEqual(korean(), ["앞뒤 전부.", "다음."]);

  // Korean for the list before finds no place by its number in the next one.
  change({ ...request() });
  flush();
  await reply({ revision: "s", cues, sentences });
  arrive("r", 1, "이전 것.");
  assert.deepEqual(korean(), ["앞뒤 전부.", "다음."]);

  change({ ...request(), korean: false });
  flush();
  assert.deepEqual(korean(), ["앞뒤 전부.", "다음."]);
  await reply(cues);
  assert.equal(korean(), undefined);
});

test("a list that grew keeps the cues and the Korean of what did not change", async (t) => {
  const pending = [];
  let tell;
  const read = () => new Promise((resolve, reject) => pending.push({ resolve, reject }));
  const source = {
    captions: read,
    translated: read,
    listen: (listener) => {
      tell = listener;
      return () => {};
    },
  };
  const [request, change] = createSignal({
    item: "a",
    clock: { on: "item" },
    alone: null,
    korean: true,
    made: 0,
  });
  const captions = createRoot((dispose) => {
    t.after(dispose);
    return createCaptions(request, source);
  });
  flush();
  const settle = async (answer) => {
    answer(pending.shift());
    await new Promise(setImmediate);
    flush();
  };
  const grow = () => {
    change((now) => ({ ...now, made: now.made + 1 }));
    flush();
  };
  const arrive = (revision, index, text) => {
    tell({ kind: "captions", revision, sentences: [{ index, text }] });
    flush();
  };
  /** A list with one cue and one sentence for each `[start, text]`. */
  const list = (revision, ...rows) => ({
    revision,
    cues: rows.map(([start, text]) => ({ start, end: start + 2, text })),
    sentences: rows.map(([start], index) => ({
      from: index,
      to: index + 1,
      start,
      end: start + 2,
      korean: null,
    })),
  });
  const korean = () => captions().sentences.map((sentence) => sentence.korean);

  await settle(({ resolve }) => resolve(list("1", [30, "いち。"], [40, "に"], [50, "さん。"])));
  arrive("1", 0, "하나.");
  grow();
  // What shows stays while the longer list is read, and Korean for it still lands.
  assert.equal(captions().cues.length, 3);
  arrive("1", 1, "둘");
  arrive("1", 2, "셋.");
  assert.deepEqual(korean(), ["하나.", "둘", "셋."]);
  await settle(({ resolve }) =>
    resolve(list("2", [5, "ぜろ。"], [30, "いち。"], [40, "に、そして。"], [51, "さん。"])),
  );
  // One came before, one got a longer text and one another start.
  assert.deepEqual(korean(), [null, "하나.", null, null]);
  arrive("2", 2, "둘, 그리고.");
  assert.deepEqual(korean(), [null, "하나.", "둘, 그리고.", null]);

  grow();
  await settle(({ reject }) => reject(new Error("busy")));
  assert.equal(captions().cues.length, 4);

  change({ ...request(), item: "b" });
  flush();
  assert.deepEqual(captions().cues, []);
  await settle(({ resolve }) => resolve(list("3", [30, "いち。"])));
  assert.deepEqual(korean(), [null]);
});
