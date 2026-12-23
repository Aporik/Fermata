import assert from "node:assert/strict";
import { globSync, readFileSync } from "node:fs";
import test from "node:test";
import { errorText, said } from "./error-text.ts";

test("every message the core is said to write is in its source", () => {
  const files = globSync(["crates/*/src/**/*.rs", "src-tauri/src/**/*.rs"]);
  const source = files.map((file) => readFileSync(file, "utf8")).join("\n");
  const missing = said.map(([message]) => message).filter((message) => !source.includes(message));
  assert.deepEqual(missing, []);
});

test("an error says its cause before what the cause made fail", () => {
  const of = (error) => errorText(error).text;
  assert.match(of("browse request failed: YouTube limited requests (HTTP 429)"), /제한/);
  assert.match(of("browse request failed: something else"), /인터넷/);
  assert.match(of("E:\\Archive\\a.json: 액세스가 거부되었습니다. (os error 5)"), /권한/);
  assert.match(of("E:\\Archive\\item.json cannot be read: unknown record format 9"), /손상/);
});

test("an unknown error keeps what it said for copying", () => {
  const { text, detail } = errorText(new TypeError("boom"));
  assert.equal(detail, "boom");
  assert.match(text, /^오류가 생겼어요/);
});
