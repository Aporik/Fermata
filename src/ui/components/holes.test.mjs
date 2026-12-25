import assert from "node:assert/strict";
import { test } from "node:test";
import { onHole } from "./holes.ts";

test("a pointer is on a hole across its drawn width, which a short one widens", () => {
  // A 3-hour bar 800 px wide, with 30 seconds missing in the middle: about 2.2 px.
  const holes = [{ start: 5400, end: 5430 }];
  const middle = (5415 / 10800) * 800;
  assert.equal(onHole(holes, middle, 800, 0, 10800), true);
  assert.equal(onHole(holes, middle + 2.9, 800, 0, 10800), true);
  assert.equal(onHole(holes, middle + 3.1, 800, 0, 10800), false);
  // A long hole is on the pointer over its own seconds.
  const long = [{ start: 0, end: 1080 }];
  assert.equal(onHole(long, 79, 800, 0, 10800), true);
  assert.equal(onHole(long, 81, 800, 0, 10800), false);
});
