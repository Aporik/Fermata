import assert from "node:assert/strict";
import test from "node:test";
import { createRoot, flush } from "solid-js";
import { createReloads } from "./reloads.ts";

/** Reloads whose every read takes `took` ms, and what each read covered. */
function setup(t, took) {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"] });
  const reads = [];
  let running = 0;
  let most = 0;
  const { reloads, dispose } = createRoot((dispose) => {
    const reloads = createReloads({
      read: (touches) => {
        reads.push({ at: Date.now(), a: touches("a"), b: touches("b") });
        most = Math.max(most, ++running);
        const answer = new Promise((resolve) => setTimeout(resolve, took));
        void reloads.track(answer.then(() => running--));
      },
    });
    return { reloads, dispose };
  });
  flush();
  t.after(dispose);
  /** Lets `ms` pass, with the promises that settle on the way. */
  async function pass(ms) {
    for (let at = 0; at < ms; at += 10) {
      t.mock.timers.tick(10);
      for (let turn = 0; turn < 4; turn++) await Promise.resolve();
    }
  }
  return { reloads, reads, pass, dispose, most: () => most };
}

test("a burst of events reads at once, then one read at a time, and last after the last event", async (t) => {
  const { reloads, reads, pass, most } = setup(t, 100);
  for (let event = 0; event < 200; event++) {
    reloads.soon("a");
    if (event === 0) assert.equal(reads.length, 1);
    await pass(50);
  }
  const last = Date.now() - 50;
  await pass(2000);
  assert.equal(most(), 1);
  // Each round takes the read of 100 ms and the shortest rest of 250 ms.
  assert.ok(reads.length >= 28 && reads.length <= 31, `${reads.length} reads`);
  assert.ok(reads.at(-1).at >= last);
});

test("reads rest as long as the last one took, and a second at most", async (t) => {
  for (const [took, rest] of [
    [600, 600],
    [3000, 1000],
  ]) {
    await t.test(`${took} ms`, async (t) => {
      const { reloads, reads, pass } = setup(t, took);
      reloads.soon("a");
      reloads.soon("a");
      await pass(took + rest - 20);
      assert.equal(reads.length, 1);
      await pass(40);
      assert.equal(reads.length, 2);
    });
  }
});

test("one read covers every channel that waited, and only those", async (t) => {
  const { reloads, reads, pass } = setup(t, 10);
  const covered = () => reads.map(({ a, b }) => [a, b]);
  reloads.soon("a");
  reloads.soon("b");
  await pass(500);
  assert.deepEqual(covered(), [
    [true, false],
    [false, true],
  ]);
  await pass(500);
  reloads.soon("c");
  reloads.soon("a");
  // No ID stands for any channel.
  reloads.soon();
  await pass(500);
  assert.deepEqual(covered().slice(2), [
    [false, false],
    [true, true],
  ]);
});

test("an action reads at once and takes along what waited", async (t) => {
  const { reloads, reads, pass } = setup(t, 100);
  reloads.soon("a");
  await pass(200);
  reloads.soon("b");
  assert.equal(reads.length, 1);
  reloads.now("a");
  assert.equal(reads.length, 2);
  assert.deepEqual([reads[1].a, reads[1].b], [true, true]);
  await pass(2000);
  assert.equal(reads.length, 2);
});

test("a failed read does not stop later ones, and nothing reads after the end", async (t) => {
  const { reloads, reads, pass, dispose } = setup(t, 10);
  reloads.track(Promise.reject(new Error("away"))).catch(() => {});
  reloads.soon("a");
  await pass(500);
  assert.equal(reads.length, 1);
  reloads.soon("a");
  reloads.soon("a");
  dispose();
  flush();
  const before = reads.length;
  await pass(2000);
  assert.equal(reads.length, before);
});
