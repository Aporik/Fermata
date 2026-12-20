import assert from "node:assert/strict";
import test from "node:test";
import { createRoot, createSignal, flush } from "solid-js";
import { captionTrack, createCaptions } from "./captions.ts";

test("seeks in either direction through gaps, overlaps and exclusive ends", () => {
  const at = captionTrack(
    [
      { start: 1, end: 8, text: "long" },
      { start: 2, end: 3, text: "short" },
      { start: 2, end: 4, text: "also" },
      { start: 10, end: 11, text: "last" },
    ],
    false,
  );
  assert.equal(at(0), "");
  assert.equal(at(2), "long\nshort\nalso");
  assert.equal(at(3), "long\nalso");
  assert.equal(at(10), "last");
  assert.equal(at(8), "");
  assert.equal(at(7.999), "long");
  assert.equal(at(1), "long");
  assert.equal(at(11), "");
  assert.equal(captionTrack([], false), undefined);
});

test("a switch clears the old cue and only the latest clock can supply the embed", async (t) => {
  const pending = [];
  const source = {
    captions: (item, clock, alone) =>
      new Promise((resolve) => pending.push({ item, clock, alone, resolve })),
  };
  const [request, switchTo] = createSignal({
    item: "a",
    clock: { on: "item" },
    alone: null,
    changes: 0,
  });
  const cues = createRoot((dispose) => {
    t.after(dispose);
    return createCaptions(request, source);
  });
  flush();
  const reply = async (index, text) => {
    pending[index].resolve([{ start: 0, end: 4, text }]);
    await Promise.resolve();
    flush();
  };
  await reply(0, "automatic");
  assert.equal(captionTrack(cues(), false)(1), "automatic");
  switchTo({ ...request(), changes: 1 });
  flush();
  assert.equal(captionTrack(cues(), false)(1), "automatic");
  await reply(1, "transcribed");
  assert.equal(captionTrack(cues(), false)(1), "transcribed");
  switchTo({ ...request(), alone: "other" });
  flush();
  assert.equal(pending[2].alone, "other");
  assert.deepEqual(cues(), []);
  switchTo({ item: "b", clock: { on: "remote", length: 10 }, alone: null, changes: 0 });
  flush();
  assert.equal(pending[3].clock.on, "remote");
  await reply(3, "embed");
  await reply(2, "late");
  assert.equal(captionTrack(cues(), false)(1), "embed");
  assert.equal(captionTrack(cues(), true), undefined);
});
