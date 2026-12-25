import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { createMemo, createRoot, createSignal, flush } from "solid-js";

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
const { createPlayable } = await import("./playable.ts");
const { playbackOf } = await import("./playback.ts");

const settle = async () => {
  for (let turn = 0; turn < 4; turn++) {
    flush();
    await new Promise((resolve) => setImmediate(resolve));
  }
  flush();
};
const day = (on) => ({ precision: "day", on });
const stream = (date, version = null) => ({
  version,
  seekable: true,
  video: true,
  youtube: "synthetic01",
  duration: null,
  program: null,
  published: day(date),
});

/** A page that follows a stream online, whose first read said the day it was listed. */
async function page(t) {
  const reads = [];
  const made = createRoot((dispose) => {
    const [changes, setChanges] = createSignal(3);
    const item = createPlayable({
      read: () => new Promise((resolve, reject) => reads.push({ resolve, reject })),
      changes,
      onUnread: () => assert.fail("the first read failed"),
    });
    let starts = 0;
    const playback = createMemo(() => {
      const found = playbackOf({
        item: "item",
        playable: item.playable(),
        source: { mediaUrl: () => "file" },
        online: false,
        live: true,
      });
      starts += 1;
      return found;
    });
    return { dispose, item, playback, starts: () => starts, setChanges };
  });
  t.after(made.dispose);
  await settle();
  reads[0].resolve(stream("2026-12-17"));
  await settle();
  return {
    ...made,
    reads,
    change: async () => {
      made.setChanges((count) => count + 1);
      await settle();
    },
    answer: async (at, found) => {
      reads[at].resolve(found);
      await settle();
    },
  };
}

test("the date follows a start learned later, and what plays goes on", async (t) => {
  const { item, playback, starts, reads, change, answer } = await page(t);
  assert.equal(reads.length, 1);
  assert.deepEqual(item.latest().published, day("2026-12-17"));
  const [playing, before] = [playback(), starts()];
  await change();
  assert.equal(reads.length, 2);
  await answer(1, stream("2026-12-26"));
  assert.deepEqual(item.latest().published, day("2026-12-26"));
  assert.equal(playback(), playing);
  assert.equal(starts(), before);
});

test("a read that the saved item overtook does not take its place", async (t) => {
  const { item, reads, answer } = await page(t);
  item.readAgain();
  item.play(stream("2026-12-26", "saved"));
  await settle();
  assert.equal(reads.length, 2);
  await answer(1, stream("2026-12-17"));
  assert.equal(item.latest().version, "saved");
  assert.equal(item.reread(), undefined);
});
