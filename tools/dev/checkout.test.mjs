import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import test from "node:test";
import { checkout, checkoutHome } from "./checkout.mjs";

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

test("clean deletes only the folders of checkouts that git no longer lists", (t) => {
  const cache = mkdtempSync(join(tmpdir(), "fermata-clean-"));
  t.after(() => rmSync(cache, { recursive: true }));
  const env = { ...process.env, FERMATA_DEV_HOME: cache };
  const { home } = checkoutHome(realpathSync.native("."), env);
  mkdirSync(join(home, "t"), { recursive: true });
  mkdirSync(join(cache, "fm/removed/t"), { recursive: true });
  execFileSync(process.execPath, ["tools/dev/run.mjs", "clean"], { env });
  assert.deepEqual(readdirSync(join(cache, "fm")), [basename(home)]);
  assert.deepEqual(readdirSync(home), ["t"]);
});
