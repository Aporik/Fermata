import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { resolve } from "node:path";
import test from "node:test";

test("core tests have no Tauri dependencies", () => {
  const graph = execFileSync(
    process.execPath,
    ["tools/dev/run.mjs", "core", "tree", "--locked", "-p", "fermata-core", "--prefix", "none"],
    { encoding: "utf8" },
  );
  assert.match(graph, /^fermata-core /m);
  assert.doesNotMatch(graph, /^tauri(?:-| )/m);
});

test("the discoverable check task propagates a rejected Cargo target", () => {
  const tasks = JSON.parse(execFileSync("mise", ["tasks", "ls", "--json"], { encoding: "utf8" }));
  const check = tasks.find((task) => task.name === "check");
  assert.deepEqual(check.depends.sort(), ["check:core", "check:ui"]);
  const result = spawnSync("mise", ["run", "check"], {
    env: { ...process.env, CARGO_TARGET_DIR: resolve("foreign-target") },
    encoding: "utf8",
  });
  assert.ok(result.status > 0);
  assert.match(result.stderr + result.stdout, /CARGO_TARGET_DIR points outside/);
});
