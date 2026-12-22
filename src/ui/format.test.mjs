import assert from "node:assert/strict";
import { test } from "node:test";
import { formatVotes } from "./format.ts";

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
