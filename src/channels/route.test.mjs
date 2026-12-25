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

const { openTab, pageOf, routeFromHash, tabsOf } = await import("./route.ts");

const page = (hash) => pageOf(routeFromHash(hash));

test("another tab, another search and another moment stay on their page", () => {
  assert.equal(page("#channel/studio"), page("#channel/studio/posts"));
  assert.equal(page("#search?q=a"), page("#search?q=ab"));
  assert.equal(page("#play/5"), page("#play/5@90"));
});

test("another channel, another video and another kind of page are other pages", () => {
  assert.notEqual(page("#channel/studio"), page("#channel/walk"));
  assert.notEqual(page("#play/5"), page("#play/6"));
  assert.notEqual(page("#home"), page("#channels"));
  assert.notEqual(page("#playlists"), page("#records"));
});

test("a local channel has no playlists or posts, and opens its first tab in their place", () => {
  const labels = tabsOf(true).map(({ label }) => label);
  assert.deepEqual(labels, ["동영상", "라이브", "Shorts", "기억", "통계"]);
  assert.equal(openTab("posts", true), "videos");
  assert.equal(openTab("playlists", true), "videos");
  assert.equal(openTab("statistics", true), "statistics");
  assert.equal(openTab("posts", false), "posts");
});

test("every channel has a memory, between its posts and its statistics", () => {
  const values = tabsOf(false).map(({ value }) => value);
  assert.deepEqual(values.slice(-3), ["posts", "memory", "statistics"]);
  assert.equal(openTab("memory", true), "memory");
  assert.deepEqual(routeFromHash("#channel/studio/memory"), {
    kind: "channel",
    id: "studio",
    tab: "memory",
  });
});
