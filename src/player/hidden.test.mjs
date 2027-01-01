import assert from "node:assert/strict";
import test from "node:test";
import { createRoot, flush } from "solid-js";

globalThis.window ??= globalThis;
const page = new EventTarget();
for (const method of ["addEventListener", "removeEventListener", "dispatchEvent"])
  globalThis[method] ??= page[method].bind(page);

const { closedToTray, pauseWhenHidden } = await import("./hidden.ts");

test("closing the window to the tray pauses each player until it goes, and holds new ones", () => {
  const paused = [];
  const dispose = createRoot((dispose) => {
    pauseWhenHidden(() => paused.push("old"));
    return dispose;
  });
  dispatchEvent(new Event("fermata-hidden"));
  assert.deepEqual(paused, ["old"]);
  flush();
  // A player that starts in the tray starts paused.
  assert.equal(closedToTray(), true);
  dispatchEvent(new Event("fermata-shown"));
  flush();
  assert.equal(closedToTray(), false);
  dispose();
  dispatchEvent(new Event("fermata-hidden"));
  assert.deepEqual(paused, ["old"]);
  dispatchEvent(new Event("fermata-shown"));
});
