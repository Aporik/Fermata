import assert from "node:assert/strict";
import test from "node:test";
import { checkout } from "./checkout.mjs";

test("a long checkout path does not lengthen build or data paths", () => {
  const root = "/repos/fermata";
  const other = "/repos/worktree with spaces/" + "a".repeat(100);
  const first = checkout(root, {});
  const second = checkout(other, {});
  assert.deepEqual(checkout(root, {}), first);
  assert.equal(first.CARGO_TARGET_DIR.length, second.CARGO_TARGET_DIR.length);
  for (const field of Object.keys(first)) assert.notEqual(first[field], second[field]);
  assert.notEqual(first.coreTarget, first.CARGO_TARGET_DIR);
  assert.notEqual(first.FERMATA_WORKSPACE, first.FERMATA_ARCHIVE);
  for (const name of ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"]) {
    assert.throws(() => checkout(other, { [name]: first.CARGO_TARGET_DIR }), new RegExp(name));
  }
});
