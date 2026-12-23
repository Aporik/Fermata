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

const { pageOf, routeFromHash } = await import("./route.ts");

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
