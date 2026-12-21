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
const { distinct, tagNamed, withTag } = await import("./tags.ts");

test("a typed name of a built-in tag means that tag", () => {
  assert.equal(tagNamed(" 게임 "), "game");
  assert.equal(tagNamed("ＡＳＭＲ"), "asmr");
  assert.equal(tagNamed("Singing"), "singing");
  assert.equal(tagNamed(" 게임 음악 "), "게임 음악");
});

test("tags that differ only in case, width or kana script are one", () => {
  assert.deepEqual(distinct(["Live", "ＬＩＶＥ", "カバー", "かばー"]), ["Live", "カバー"]);
  assert.deepEqual(withTag(["game", "Live"], "ＬＩＶＥ", true), ["game", "Live"]);
  assert.deepEqual(withTag(["game", "Live"], "live", false), ["game"]);
});

test("an MV is no cover", () => {
  assert.deepEqual(withTag(["mv", "눈"], "cover", true), ["눈", "cover"]);
  assert.deepEqual(withTag(["game"], "chat", true), ["game", "chat"]);
});
