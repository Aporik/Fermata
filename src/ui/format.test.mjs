import assert from "node:assert/strict";
import { test } from "node:test";
import { formatVotes, formatWhen, formatWhole } from "./format.ts";

test("a poll total reads in Korean", () => {
  assert.equal(formatVotes("1 vote"), "1표");
  assert.equal(formatVotes("830 votes"), "830표");
  assert.equal(formatVotes("1.2K votes"), "1.2천표");
  assert.equal(formatVotes("1,234 votes"), "1.2천표");
  assert.equal(formatVotes("12K votes"), "1.2만표");
  assert.equal(formatVotes("1.5M votes"), "150만표");
});

test("a total in another form stays as is", () => {
  for (const text of ["투표 1.2천회", "1.2K", "votes", "1.2.3K votes", ""])
    assert.equal(formatVotes(text), text);
});

test("a moment names its date and its year only where they are not the current ones", (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: new Date(2026, 11, 23, 12) });
  const when = (...at) => formatWhen(new Date(...at).toISOString());
  assert.equal(when(2026, 11, 23, 15, 20), "오후 3:20");
  assert.equal(when(2026, 11, 26, 2, 32), "12월 26일 오전 2:32");
  assert.equal(when(2027, 0, 6, 2, 30), "2027년 1월 6일 오전 2:30");
});

test("a whole count has its separators", () => {
  assert.equal(formatWhole(14286), "14,286");
});
