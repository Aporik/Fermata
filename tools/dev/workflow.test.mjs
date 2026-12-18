import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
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

/** The jobs of the Check workflow, by id, each with its lines. */
function checkJobs() {
  const text = readFileSync(".github/workflows/check.yml", "utf8");
  const jobs = new Map();
  let current;
  for (const line of text.slice(text.indexOf("\njobs:\n")).split("\n").slice(2)) {
    const header = line.match(/^ {2}([\w-]+):$/);
    if (header) jobs.set((current = header[1]), "");
    else if (current) jobs.set(current, `${jobs.get(current)}${line}\n`);
  }
  return jobs;
}

test("the required windows check needs every other job and runs even when one fails", () => {
  const jobs = checkJobs();
  const gate = jobs.get("windows");
  const needs = gate.match(/^ {4}needs: \[(.+)\]$/m)[1].split(", ");
  assert.deepEqual(new Set(needs), new Set([...jobs.keys()].filter((id) => id !== "windows")));
  assert.match(gate, /^ {4}if: always\(\)$/m);
});

test("every Windows job checks for leftover temporary folders last", () => {
  for (const [id, body] of checkJobs()) {
    if (!body.includes("runs-on: windows-latest")) continue;
    const last = body
      .trimEnd()
      .split(/\n(?= {6}- )/)
      .at(-1);
    assert.match(last, /name: Tests leave no temporary folders/, id);
  }
});

test("the core test partitions cover every test", () => {
  const core = checkJobs().get("core");
  const partitions = JSON.parse(core.match(/^ {8}partition: (\[.+\])$/m)[1]);
  const total = Number(core.match(/--partition count:\$\{\{ matrix\.partition \}\}\/(\d+)$/m)[1]);
  assert.deepEqual(
    partitions,
    Array.from({ length: total }, (_, index) => index + 1),
  );
  const tasks = JSON.parse(execFileSync("mise", ["tasks", "ls", "--json"], { encoding: "utf8" }));
  const check = tasks.find((task) => task.name === "check:core");
  assert.deepEqual(check.depends.sort(), ["check:core:lint", "check:core:test"]);
});
