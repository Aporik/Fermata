import assert from "node:assert/strict";
import test from "node:test";
import { ACTIVITY_WIDTH, activityPath, shares } from "./activity.ts";

test("parts of a bar are measured against the busiest, and a silent bar has no curve", () => {
  assert.deepEqual(shares([0, 2, 4]), [0, 0.5, 1]);
  assert.equal(shares([0, 0]), undefined);
  assert.equal(shares([]), undefined);
});

test("the curve stays in its box and settles smoothly onto the baseline at both ends", () => {
  const parts = [0.6, 1, 0.98, 0, 0, 0.4, 1, 0.5];
  const path = activityPath(parts);
  const points = [...path.matchAll(/(-?[\d.]+),(-?[\d.]+)/g)].map(([, x, y]) => [+x, +y]);
  assert.ok(points.length > 0);
  for (const [x, y] of points) {
    assert.ok(x >= 0 && x <= ACTIVITY_WIDTH, `x ${x}`);
    assert.ok(y >= 0 && y <= 1, `y ${y}`);
  }
  assert.ok(path.startsWith("M0,1"));
  assert.ok(path.endsWith(`${ACTIVITY_WIDTH},1Z`));
});

test("holes split the curve into separate baseline-anchored runs", () => {
  const parts = Array.from({ length: 40 }, () => 0.7);
  const path = activityPath(parts, [{ start: 180, end: 220 }], 400);
  const subpaths = path.split(" ").filter((token) => token.startsWith("M"));
  assert.equal(subpaths.length, 2);
  assert.ok(subpaths[0].startsWith("M0,1"));
  assert.ok(path.includes("450,1Z M550,1"));
  assert.ok(path.endsWith(`${ACTIVITY_WIDTH},1Z`));
});
