import assert from "node:assert/strict";
import { test } from "node:test";
import { gridStep } from "./grid-keys.ts";

test("arrow keys, Home and End move through a grid whose last row is short", () => {
  const step = (key, from) => gridStep(key, from, 4, 10);
  assert.equal(step("ArrowRight", 3), 4);
  assert.equal(step("ArrowDown", 1), 5);
  assert.equal(step("ArrowDown", 7), 9);
  assert.equal(step("ArrowUp", 9), 5);
  assert.equal(step("Home", 6), 0);
  assert.equal(step("End", 2), 9);
});

test("a key at an edge leads nowhere", () => {
  assert.equal(gridStep("ArrowLeft", 0, 4, 10), undefined);
  assert.equal(gridStep("ArrowUp", 2, 4, 10), undefined);
  assert.equal(gridStep("ArrowDown", 8, 4, 10), undefined);
  assert.equal(gridStep("ArrowRight", 9, 4, 10), undefined);
  assert.equal(gridStep("Enter", 1, 4, 10), undefined);
});
