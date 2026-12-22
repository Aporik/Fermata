import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { createRoot } from "solid-js";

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
const { createProblems, problemBadge } = await import("./problems.ts");

/** What stops collection in an app where `states` are the saves and yt-dlp is `tool`. */
function problems(account, states, tool) {
  return createRoot((dispose) => {
    const found = createProblems({
      account: { status: () => account },
      downloads: { items: () => Object.keys(states), status: (item) => ({ state: states[item] }) },
      ytDlp: { status: () => tool },
    })();
    dispose();
    return found;
  });
}

const here = { current: { version: "1" }, checking: false };
const gone = { current: null, checking: false };

test("a sign-in counts once it expired or a save waits for it", () => {
  assert.deepEqual(problems("signedOut", { a: "failed" }, here), []);
  assert.deepEqual(problems("signedOut", { a: "blocked", b: "blocked", c: "failed" }, here), [
    { kind: "signInNeeded", saves: 2 },
  ]);
  assert.deepEqual(problems("expired", {}, here), [{ kind: "signInExpired", saves: 0 }]);
  // The first save after a sign-in still waits for its turn.
  assert.deepEqual(problems("signedIn", { a: "blocked" }, here), []);
});

test("yt-dlp counts while it is missing and nothing fetches it", () => {
  assert.deepEqual(problems("signedIn", {}, gone), [{ kind: "toolMissing" }]);
  assert.deepEqual(problems("signedIn", {}, { ...gone, checking: true }), []);
  // A failed check with a yt-dlp in place stops nothing.
  const failed = { ...here, lastCheck: { outcome: { kind: "failed", failure: "network" } } };
  assert.deepEqual(problems("signedIn", {}, failed), []);
  assert.deepEqual(problems(undefined, {}, undefined), []);
});

test("the badge names one problem and counts more", () => {
  assert.equal(problemBadge([]), undefined);
  assert.equal(problemBadge(problems("expired", {}, here)), "로그인 만료");
  assert.equal(problemBadge(problems("expired", {}, gone)), "문제 2개");
});
