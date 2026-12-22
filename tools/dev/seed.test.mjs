import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { seedBuild } from "./seed.mjs";

test(
  "a seed that cannot start leaves the build to Cargo and clears killed seeds",
  { skip: process.platform !== "win32" },
  (t) => {
    const root = mkdtempSync(join(tmpdir(), "fermata-seed-"));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    const env = { ...process.env, FERMATA_DEV_HOME: join(root, "cache") };
    const target = join(root, "target");
    // Windows gives no process a PID that is not a multiple of four.
    mkdirSync(join(target, "seed-2147483645", "build"), { recursive: true });
    const outside = join(root, "not-a-checkout");
    mkdirSync(outside);

    seedBuild(outside, target, env);

    assert.deepEqual(readdirSync(target), []);
    assert.equal(existsSync(join(target, "debug")), false);
  },
);
