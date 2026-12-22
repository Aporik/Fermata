import assert from "node:assert/strict";
import test from "node:test";
import { createEdits } from "./edits.ts";

const settled = () => new Promise((resolve) => setTimeout(resolve, 5));

test("a read that an edit was queued behind is read again after the edit", async () => {
  const held = new Set();
  const shown = [];
  const edits = createEdits({
    read: async () => [...held],
    show: (answer) => shown.push(answer),
    onError: assert.fail,
  });
  void edits.reload();
  void edits.enqueue(async () => void held.add("a"));
  await settled();
  assert.deepEqual(shown, [["a"]]);
});

test("a failed edit reads again what is held", async () => {
  const shown = [];
  const edits = createEdits({
    read: async () => "held",
    show: (answer) => shown.push(answer),
    onError: assert.fail,
  });
  await edits.enqueue(() => Promise.reject(new Error("disk"))).catch(edits.spoil);
  await settled();
  assert.deepEqual(shown, ["held"]);
});
