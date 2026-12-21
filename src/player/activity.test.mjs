import assert from "node:assert/strict";
import test from "node:test";
import { activityPath, shares } from "./activity.ts";

test("parts of a bar are measured against the busiest, and a silent bar has no curve", () => {
  assert.deepEqual(shares([0, 2, 4]), [0, 0.5, 1]);
  assert.equal(shares([0, 0]), undefined);
  assert.equal(shares([]), undefined);
});

test("the curve passes through every part and never leaves its box", () => {
  const parts = [0, 1, 0.98, 0, 0, 0.4, 1, 0.1];
  const path = activityPath(parts);
  const points = [...path.matchAll(/(-?[\d.]+),(-?[\d.]+)/g)].map(([, x, y]) => [+x, +y]);
  for (const [x, y] of points) {
    assert.ok(x >= 0 && x <= parts.length, `x ${x}`);
    assert.ok(y >= 0 && y <= 1, `y ${y}`);
  }
  for (const [index, part] of parts.entries())
    assert.ok(points.some(([x, y]) => x === index + 0.5 && Math.abs(y - (1 - part)) < 0.001));
  assert.ok(path.endsWith("V1H0Z"));
});
