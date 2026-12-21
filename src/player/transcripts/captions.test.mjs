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
  const track = captionTrack({ cues }, false);
  const at = (seconds) => track(seconds, "original").original;
  assert.equal(at(0), "");
  assert.equal(at(2), "long\nshort\nalso");
  assert.equal(at(3), "long\nalso");
  assert.equal(at(10), "last");
  assert.equal(at(8), "");
  assert.equal(at(7.999), "long");
  assert.equal(at(1), "long");
  assert.equal(at(11), "");
  assert.equal(captionTrack({ cues: [] }, false), undefined);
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
    changes: 0,
    korean: false,
  });
  const shown = () => captionTrack(cues(), false)(1, "original").original;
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
  switchTo({ ...request(), changes: 1 });
  flush();
  assert.equal(shown(), "automatic");
  await reply(1, "transcribed");
  assert.equal(shown(), "transcribed");
  switchTo({ ...request(), alone: "other" });
  flush();
  assert.equal(pending[2].alone, "other");
  assert.deepEqual(cues().cues, []);
  switchTo({
    item: "b",
    clock: { on: "remote", length: 10 },
    alone: null,
    changes: 0,
    korean: false,
  });
  flush();
  assert.equal(pending[3].clock.on, "remote");
  await reply(3, "embed");
  await reply(2, "late");
  assert.equal(shown(), "embed");
  assert.equal(captionTrack(cues(), true), undefined);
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
  const at = captionTrack({ revision: "r", cues, sentences }, false);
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
    changes: 0,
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

  change({ ...request(), changes: 1 });
  flush();
  arrive("r", 1, "다음.");
  await reply({ revision: "r", cues, sentences });
  assert.deepEqual(korean(), ["앞뒤 전부.", "다음."]);

  // A corrected row makes another list, which keeps only the Korean it was read with.
  change({ ...request(), changes: 2 });
  flush();
  await reply({ revision: "s", cues, sentences });
  arrive("r", 1, "이전 것.");
  assert.deepEqual(korean(), ["앞뒤 전부.", null]);

  change({ ...request(), korean: false });
  flush();
  assert.deepEqual(korean(), ["앞뒤 전부.", null]);
  await reply(cues);
  assert.equal(korean(), undefined);
});
