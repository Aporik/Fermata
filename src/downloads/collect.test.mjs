import assert from "node:assert/strict";
import test from "node:test";
import { registerHooks } from "node:module";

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
const { nothing, plansFor, takesNew, takesPast } = await import("./collect.ts");

const condition = (kinds, more) => ({ sources: null, kinds, words: [], ...more });

test("choosing nothing adds no rule or batch", () => {
  const collecting = nothing();
  // A playlist line that is on without a playlist takes nothing either.
  collecting.playlists.auto = true;
  assert.deepEqual(plansFor(collecting), { rules: [], batches: [] });
  assert.equal(takesNew(collecting), false);
  assert.equal(takesPast(collecting), false);
});

test("kinds of one quality share a rule and a batch, after the chosen playlists", () => {
  const collecting = nothing();
  for (const kind of Object.values(collecting.kinds))
    Object.assign(kind, { auto: true, past: "all" });
  collecting.posts = true;
  collecting.playlists = { auto: true, ids: ["PLone"], quality: "audio" };
  const best = { kind: "save", quality: { kind: "best" } };
  assert.deepEqual(plansFor(collecting), {
    rules: [
      {
        id: null,
        condition: condition([], { playlists: ["PLone"] }),
        action: { kind: "save", quality: { kind: "audio" } },
      },
      { id: null, condition: condition([]), action: best },
      { id: null, condition: condition(["posts"]), action: best },
    ],
    batches: [{ condition: condition([]), quality: { kind: "best" }, recent: null }],
  });
  assert.equal(takesNew(collecting), true);
  assert.equal(takesPast(collecting), true);
});

test("each kind counts its own newest items, and qualities stay apart", () => {
  const collecting = nothing();
  collecting.kinds.videos = { auto: true, past: "10", quality: "best" };
  collecting.kinds.shorts = { auto: true, past: "all", quality: "720" };
  collecting.kinds.live = { auto: false, past: "10", quality: "best" };
  const { rules, batches } = plansFor(collecting);
  assert.deepEqual(
    rules.map((rule) => rule.condition.kinds),
    [["videos"], ["shorts"]],
  );
  assert.deepEqual(batches, [
    { condition: condition(["shorts"]), quality: { kind: "height", height: 720 }, recent: null },
    { condition: condition(["videos"]), quality: { kind: "best" }, recent: 10 },
    { condition: condition(["live"]), quality: { kind: "best" }, recent: 10 },
  ]);
});
