import assert from "node:assert/strict";
import test from "node:test";
import { scope } from "./scope.mjs";

/** The names of the checks that a change to these files needs. */
const needed = (files, options) =>
  Object.entries(scope(files, options))
    .filter(([, value]) => value)
    .map(([name]) => name)
    .join(" ");

test("a pull request skips only the checks that do not read its files", () => {
  for (const [file, checks] of [
    ["docs/design.md", ""],
    ["AGENTS.md", ""],
    [".agents/skills/work/SKILL.md", ""],
    ["src/player/seek-track.tsx", ""],
    ["THIRD_PARTY_NOTICES.md", "core desktop"],
    ["src/desktop/bindings.ts", "core desktop"],
    ["src/ui/fonts/OFL.txt", "core desktop"],
    ["src-tauri/src/main.rs", "desktop"],
    ["src-tauri/tauri.conf.json", "core desktop"],
    ["src-tauri/Cargo.toml", "core desktop notices"],
    ["crates/fermata-core/src/lib.rs", "core desktop"],
    ["tools/songdb/schema.sql", "core desktop"],
    ["tools/dev/run.mjs", "core desktop notices"],
    ["index.html", "core desktop"],
    ["a-new-folder/file", "core desktop"],
  ]) {
    assert.equal(needed([file]), checks, file);
  }
  assert.equal(needed(["src/app.tsx", "src-tauri/src/main.rs", "docs/design.md"]), "desktop");
  assert.equal(needed(["src/app.tsx", "crates/fermata-core/src/lib.rs"]), "core desktop");
});

test("main runs every check of a change to code", () => {
  assert.equal(needed(["src/app.tsx"], { main: true }), "core desktop");
  assert.equal(needed(["docs/design.md"], { main: true }), "");
});
