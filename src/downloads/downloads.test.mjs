import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { createRoot, flush } from "solid-js";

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
const { createDownloads } = await import("./downloads.ts");

/** What Downloads says ended after the promotion of a video went through `states`. */
async function promoted(states, onSaved = () => {}) {
  let tell;
  const source = {
    subscribe: async () => {},
    subscribePromotions: async (listener) => {
      tell = listener;
    },
    running: async () => [],
    promotions: async () => [],
  };
  const { downloads, dispose } = createRoot((dispose) => ({
    dispose,
    downloads: createDownloads({
      source: () => source,
      onSaved,
      onAsked() {},
      onError: assert.fail,
    }),
  }));
  flush();
  await new Promise((resolve) => setImmediate(resolve));
  for (const state of states) {
    tell({ item: "a", state: { state, version: "vod" } });
    flush();
  }
  const ended = downloads.ended().map(({ item, status }) => [item, status.state]);
  dispose();
  return ended;
}

test("a replay that joined the video is done, and one that failed is not", async () => {
  assert.deepEqual(await promoted(["saving", "comparing", "applying", "idle"]), [["a", "done"]]);
  assert.deepEqual(await promoted(["waiting", "saving", "idle"]), []);
  // The replay joined, and the VOD after it failed.
  assert.deepEqual(await promoted(["saving", "applying", "saving", "idle"]), [["a", "done"]]);
});

test("a promotion that ends after its replay failed brought nothing", async () => {
  const saved = [];
  await promoted(["replayFailed", "idle"], (item) => saved.push(item));
  assert.deepEqual(saved, []);
  await promoted(["replayFailed", "saving", "idle"], (item) => saved.push(item));
  assert.deepEqual(saved, ["a"]);
});

test("a watch page read that tells the same wait keeps the promotion a cleared row holds", async () => {
  let tell;
  const source = {
    subscribe: async () => {},
    subscribePromotions: async (listener) => {
      tell = listener;
    },
    running: async () => [],
    promotions: async () => [],
  };
  const { downloads, dispose } = createRoot((dispose) => ({
    dispose,
    downloads: createDownloads({
      source: () => source,
      onSaved() {},
      onAsked() {},
      onError: assert.fail,
    }),
  }));
  flush();
  await new Promise((resolve) => setImmediate(resolve));
  const failed = (error) => ({ item: "a", state: { state: "replayFailed", error } });
  tell(failed("503"));
  flush();
  const first = downloads.promotion("a");
  tell(failed("503"));
  flush();
  assert.equal(downloads.promotion("a"), first);
  tell(failed("403"));
  flush();
  assert.notEqual(downloads.promotion("a"), first);
  dispose();
});
