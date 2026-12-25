import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";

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

const { pictureAt } = await import("./deck.ts");

const pieces = [
  { start: 10, end: 70, picture: "recording", at: 5 },
  { start: 70, end: 80, picture: "vod", at: 100, sound: { src: "excerpt", at: 0 } },
  { start: 90, end: 120, picture: "vod", at: 120 },
];

test("finds the file and its seconds that show on the bar", () => {
  assert.deepEqual(pictureAt(pieces, 10), { src: "recording", at: 5 });
  assert.deepEqual(pictureAt(pieces, 75), { src: "vod", at: 105 });
  assert.deepEqual(pictureAt([{ start: 0, end: Infinity, picture: "file", at: 0 }], 9_000), {
    src: "file",
    at: 9_000,
  });
});

test("shows nothing where nothing plays", () => {
  for (const seconds of [0, 85, 120]) assert.equal(pictureAt(pieces, seconds), undefined);
});
