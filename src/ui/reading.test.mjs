import assert from "node:assert/strict";
import test from "node:test";
import { createRoot, flush } from "solid-js";
import { createReading } from "./reading.ts";

/** A reading whose reads the test answers, in the order they were asked. */
async function reading(subscribes = false) {
  const reads = [];
  let tell;
  const { dispose, made } = createRoot((dispose) => ({
    dispose,
    made: createReading({
      read: () => new Promise((resolve, reject) => reads.push({ resolve, reject })),
      subscribe: subscribes
        ? async (listener) => {
            tell = listener;
          }
        : undefined,
    }),
  }));
  const settle = async () => {
    flush();
    await new Promise((resolve) => setImmediate(resolve));
    flush();
  };
  await settle();
  return {
    dispose,
    made,
    settle,
    ask: () => void made.reload(),
    tell: (value) => tell(value),
    answer: (at, value) => reads[at].resolve(value),
    refuse: (at) => reads[at].reject("no"),
    seen: () => [made.value()?.name, made.unread()],
  };
}

test("the answer to the latest read wins", async () => {
  const r = await reading();
  r.ask();
  r.answer(1, { name: "new" });
  await r.settle();
  r.answer(0, { name: "old" });
  await r.settle();
  assert.deepEqual(r.seen(), ["new", undefined]);
  r.dispose();
});

test("a change told during a read is not undone by its answer", async () => {
  const r = await reading(true);
  r.tell({ name: "told" });
  r.answer(0, { name: "before" });
  await r.settle();
  assert.deepEqual(r.seen(), ["told", undefined]);
  r.dispose();
});

test("a failed read stands beside the last value until one answers", async () => {
  const r = await reading();
  r.refuse(0);
  await r.settle();
  assert.deepEqual(r.seen(), [undefined, "no"]);
  r.ask();
  await r.settle();
  assert.deepEqual(r.seen(), [undefined, undefined]);
  r.answer(1, { name: "first" });
  await r.settle();
  r.ask();
  r.refuse(2);
  await r.settle();
  assert.deepEqual(r.seen(), ["first", "no"]);
  r.ask();
  await r.settle();
  assert.deepEqual(r.seen(), ["first", "no"]);
  r.answer(3, { name: "second" });
  await r.settle();
  assert.deepEqual(r.seen(), ["second", undefined]);
  r.dispose();
});
