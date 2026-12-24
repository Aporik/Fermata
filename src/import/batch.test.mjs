import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { flush } from "solid-js";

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

let frame;
let frames = 0;
globalThis.requestAnimationFrame = (callback) => {
  frame = callback;
  return ++frames;
};
globalThis.cancelAnimationFrame = () => {
  frame = undefined;
};
function draw() {
  frame?.();
  frame = undefined;
  flush();
}

const { followBatch } = await import("./batch.ts");

const target = { kind: "existing", channel: "channel-1" };
const channels = [{ id: "channel-1", name: "Channel" }];
const entry = (id) => ({ id, title: `Video ${id}`, verdict: { kind: "ready" } });
const failure = { state: "failed", reason: "copy", detail: "Disk full" };

function follow(...ids) {
  let done = 0;
  const batch = followBatch([{ target, entries: ids.map(entry) }], channels, () => done++);
  return { batch, report: (entry, status) => batch.report({ entry, status }), done: () => done };
}
const shown = ({ progress }) => ({
  active: progress.active && [progress.active.entry.id, progress.active.status.state],
  ended: progress.ended,
  finished: progress.blocks.flat().map((job) => [job.entry.id, job.status.state]),
  failed: progress.failed,
  cancelled: progress.cancelled,
});

test("shows the running entry, the last one to end first, and how many failed", () => {
  const { batch, report } = follow(1, 2, 3, 4);
  draw();
  assert.deepEqual(shown(batch), {
    active: undefined,
    ended: 0,
    finished: [],
    failed: 0,
    cancelled: 0,
  });

  report(1, { state: "probing" });
  draw();
  assert.deepEqual(shown(batch).active, [1, "probing"]);

  report(1, { state: "done", item: "item-1" });
  draw();
  assert.deepEqual(shown(batch).active, undefined);

  report(2, { state: "probing" });
  report(2, failure);
  report(3, { state: "cancelled" });
  report(4, { state: "copying", positionMs: 1, durationMs: null });
  draw();
  assert.deepEqual(shown(batch), {
    active: [4, "copying"],
    ended: 3,
    finished: [
      [3, "cancelled"],
      [2, "failed"],
      [1, "done"],
    ],
    failed: 1,
    cancelled: 1,
  });
  assert.equal(batch.progress.blocks[0][1].status.detail, "Disk full");
  assert.equal(batch.progress.active.channel, "Channel");
  assert.equal(batch.total, 4);
});

test("statuses that arrive together change what shows once", () => {
  const ids = Array.from({ length: 50 }, (_, id) => id);
  const { batch, report } = follow(...ids);
  const before = frames;
  for (const id of ids.slice(1)) report(id, { state: "cancelled" });
  flush();
  assert.equal(frames, before + 1);
  assert.equal(batch.progress.cancelled, 0);
  draw();
  assert.equal(batch.progress.cancelled, 49);
});

test("the entries that ended before keep their blocks", () => {
  const ids = Array.from({ length: 130 }, (_, id) => id);
  const { batch, report } = follow(...ids);
  const sizes = () => batch.progress.blocks.map((block) => block.length);
  for (const id of ids.slice(0, 120)) report(id, failure);
  draw();
  assert.deepEqual(sizes(), [20, 50, 50]);
  assert.deepEqual(
    batch.progress.blocks.flat().map((job) => job.entry.id),
    ids.slice(0, 120).reverse(),
  );
  const [first, ...full] = batch.progress.blocks;
  report(120, failure);
  draw();
  assert.deepEqual(sizes(), [21, 50, 50]);
  assert.deepEqual(batch.progress.blocks[0].slice(1), first);
  full.forEach((block, at) => assert.equal(batch.progress.blocks[at + 1], block));
});

test("ends with the last entry without waiting for a frame, which a hidden window has none of", () => {
  const { batch, report, done } = follow(1, 2);
  report(1, failure);
  report(1, { state: "cancelled" });
  assert.equal(batch.done, false);
  assert.equal(done(), 0);
  report(2, { state: "done", item: "item-2" });
  assert.equal(batch.done, true);
  assert.equal(done(), 1);
  assert.equal(frame, undefined);
  assert.deepEqual(batch.statuses, { 1: failure, 2: { state: "done", item: "item-2" } });
});
