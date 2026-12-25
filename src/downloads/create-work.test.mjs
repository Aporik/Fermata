import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { createRoot, createSignal, flush } from "solid-js";

globalThis.document ??= { hidden: false };
globalThis.window ??= globalThis;
registerHooks({
  resolve(specifier, context, next) {
    // Errors go to toasts, which need a page.
    if (specifier.endsWith("components/error-text"))
      return { url: "data:text/javascript,export const toastError = () => {}", shortCircuit: true };
    try {
      return next(specifier, context);
    } catch (error) {
      if (!specifier.startsWith(".")) throw error;
      return next(`${specifier}.ts`, context);
    }
  },
});
const { createWork } = await import("./create-work.ts");

const soon = (minutes) => new Date(Date.now() + minutes * 60_000).toISOString();
const settle = async () => {
  await new Promise((resolve) => setImmediate(resolve));
  flush();
};

/** The work with no analyses and only the saves and recordings that a test names. */
const follow = ({ live, downloads, items, changes = () => 0 }) =>
  createWork({
    live: {
      items: () => [],
      open: () => [],
      recording: () => undefined,
      listed: () => "read",
      ...live,
    },
    downloads: {
      items: () => [],
      chatItems: () => [],
      ended: () => [],
      listed: () => "read",
      status: () => undefined,
      promotion: () => undefined,
      ...downloads,
    },
    source: () => ({
      singingJobs: async () => ({ jobs: [], prefetch: null }),
      transcriptJobs: async () => [],
      summaryJobs: async () => [],
    }),
    organize: () => ({ items }),
    shown: () => true,
    changes,
  });

test("a scheduled recording follows its broadcast when it moves", async (t) => {
  let at = soon(60);
  let reads = 0;
  const { work, look, dispose } = createRoot((dispose) => {
    const [state, setState] = createSignal({ state: "waiting", next: soon(58), said: null });
    const work = follow({
      live: { items: () => ["a"], open: () => ["a"], recording: state },
      items: async () => {
        reads++;
        return [{ id: "a", title: "A", published: { precision: "exact", at } }];
      },
    });
    return { work, look: (next) => setState({ state: "waiting", next, said: null }), dispose };
  });
  // The work reads on a timer, which would keep a failed test from ending.
  t.after(dispose);
  flush();
  await settle();
  await settle();
  const first = work.entries()[0].lead.reason;
  assert.match(first, /시작 예정$/);
  assert.equal(reads, 1);
  // A look that is due names no next one, and asks for nothing.
  look(null);
  await settle();
  assert.equal(reads, 1);
  at = soon(30);
  look(soon(28));
  flush();
  await settle();
  assert.equal(reads, 2);
  assert.match(work.entries()[0].lead.reason, /시작 예정$/);
  assert.notEqual(work.entries()[0].lead.reason, first);
});

test("videos are read one read at a time, and once more for what came meanwhile", async (t) => {
  const asked = [];
  let answer;
  const { work, save, change, dispose } = createRoot((dispose) => {
    const [saves, save] = createSignal(["a"]);
    const [changes, change] = createSignal(0);
    const work = follow({
      downloads: { items: saves, status: () => ({ state: "queued" }) },
      items: (ids) => {
        asked.push(ids.join(" "));
        return new Promise((resolve, reject) => {
          answer = (error) => (error ? reject(error) : resolve(ids.map((id) => ({ id }))));
        });
      },
      changes,
    });
    return { work, save, change, dispose };
  });
  t.after(dispose);
  const shown = () => work.entries().map(({ video }) => video.id);
  const land = async (error) => {
    answer(error);
    await settle();
    await settle();
  };
  flush();
  await settle();
  for (const saves of [
    ["a", "b"],
    ["a", "b", "c"],
  ]) {
    save(saves);
    await settle();
  }
  assert.deepEqual(asked, ["a"]);
  await land();
  assert.deepEqual(shown(), ["a"]);
  assert.deepEqual(asked, ["a", "a b c"]);
  // What is left was asked for already.
  save(["b"]);
  await settle();
  await land();
  assert.deepEqual(shown(), ["b"]);
  assert.equal(asked.length, 2);

  // A read that brings fewer videos takes no row away that shows again meanwhile.
  change(1);
  await settle();
  save(["b", "c"]);
  await settle();
  await land();
  assert.deepEqual(asked.slice(2), ["b", "b c"]);
  assert.deepEqual(shown().sort(), ["b", "c"]);
  // A change during a read is not in its answer.
  change(2);
  await settle();
  await land();
  assert.deepEqual(asked.slice(4), ["b c"]);
  // A failure shows only when no read follows it.
  change(3);
  await settle();
  await land(new Error("lost"));
  assert.deepEqual(work.lost(), []);
  assert.equal(asked.length, 6);
  await land(new Error("lost"));
  assert.deepEqual(work.lost(), ["영상 다운로드"]);
});

test("a retry after a failed read asks for no videos once no work is left", async (t) => {
  const asked = [];
  let lost = false;
  const { work, save, change, dispose } = createRoot((dispose) => {
    const [saves, save] = createSignal(["a"]);
    const [changes, change] = createSignal(0);
    const work = follow({
      downloads: { items: saves, status: () => ({ state: "queued" }) },
      items: async (ids) => {
        asked.push(ids);
        if (lost) throw new Error("lost");
        return ids.map((id) => ({ id }));
      },
      changes,
    });
    return { work, save, change, dispose };
  });
  t.after(dispose);
  flush();
  await settle();
  await settle();
  lost = true;
  change(1);
  await settle();
  await settle();
  assert.deepEqual(work.lost(), ["영상 다운로드"]);
  save([]);
  await settle();
  await work.read();
  flush();
  assert.deepEqual(asked, [["a"], ["a"]]);
  assert.deepEqual(work.lost(), []);
});

test("clearing a replay that failed too often takes it off the list", async (t) => {
  const { work, dispose } = createRoot((dispose) => {
    const promotion = { state: "replayFailed", error: "ERROR: HTTP Error 503" };
    const work = follow({
      downloads: { items: () => ["a"], promotion: () => promotion, forgetEnd: () => {} },
      items: async () => [{ id: "a", title: "A" }],
    });
    return { work, dispose };
  });
  t.after(dispose);
  flush();
  await settle();
  const [entry] = work.entries();
  assert.equal(entry.lead.phase, "problem");
  work.dismiss([{ item: "a", step: entry.lead }]);
  flush();
  assert.deepEqual(work.entries(), []);
});
