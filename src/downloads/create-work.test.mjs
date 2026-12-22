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

test("a scheduled recording follows its broadcast when it moves", async (t) => {
  let at = soon(60);
  let reads = 0;
  const { work, look, dispose } = createRoot((dispose) => {
    const [state, setState] = createSignal({ state: "waiting", next: soon(58), said: null });
    const work = createWork({
      live: {
        items: () => ["a"],
        open: () => ["a"],
        recording: state,
        listed: () => "read",
      },
      downloads: {
        items: () => [],
        chatItems: () => [],
        ended: () => [],
        listed: () => "read",
        status: () => undefined,
        promotion: () => undefined,
      },
      source: () => ({
        singingJobs: async () => ({ jobs: [], prefetch: null }),
        transcriptJobs: async () => [],
        summaryJobs: async () => [],
      }),
      organize: () => ({
        items: async () => {
          reads++;
          return [{ id: "a", title: "A", published: { precision: "exact", at } }];
        },
      }),
      shown: () => true,
      changes: () => 0,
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
