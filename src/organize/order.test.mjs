import assert from "node:assert/strict";
import test from "node:test";
import { arranged, excluding, including, ordered, restoring } from "./order.ts";

const exact = (at) => ({ precision: "exact", at });
const about = (ago, unit, observed) => ({ precision: "approximate", ago, unit, observed });

function known(dates) {
  return new Map(Object.entries(dates).map(([id, published]) => [id, { id, published }]));
}

test("a list sorts by date both ways, with undated and unknown items last", () => {
  const dates = known({
    a: { precision: "day", on: "2026-03-02" },
    b: null,
    c: exact("2026-03-03T01:00:00Z"),
    d: exact("2026-03-01T01:00:00Z"),
    e: about(1, "unknown", "2026-03-03T01:00:00Z"),
  });
  const items = ["b", "a", "gone", "d", "e", "c"];
  assert.deepEqual(ordered({ items, added: {} }, "newest", dates), [
    "c",
    "a",
    "d",
    "b",
    "gone",
    "e",
  ]);
  assert.deepEqual(ordered({ items, added: {} }, "oldest", dates), [
    "d",
    "a",
    "c",
    "b",
    "gone",
    "e",
  ]);
  assert.equal(ordered({ items, added: {} }, "manual", dates), items);
});

test("a rounded date counts as the middle of its range, and one read's equal labels tie", () => {
  const dates = known({
    first: about(1, "year", "2026-03-01T10:00:00Z"),
    // A later page of the same read, which holds older videos.
    second: about(1, "year", "2026-03-01T10:00:02Z"),
    exact: exact("2024-12-20T00:00:00Z"),
  });
  assert.deepEqual(ordered({ items: ["first", "second", "exact"], added: {} }, "newest", dates), [
    "exact",
    "first",
    "second",
  ]);
});

test("a list sorts by when videos were added, with those from before it kept times as the oldest", () => {
  const list = {
    items: ["a", "old", "b", "older", "c"],
    added: {
      a: "2026-12-20T00:00:00Z",
      b: "2026-12-22T00:00:00.5Z",
      c: "2026-12-20T00:00:00Z",
    },
  };
  assert.deepEqual(ordered(list, "addedNewest", new Map()), ["b", "a", "c", "old", "older"]);
  assert.deepEqual(ordered(list, "addedOldest", new Map()), ["old", "older", "a", "c", "b"]);
});

test("an item keeps the time it was added at, and undoing its removal brings that back", () => {
  const before = { items: ["old", "a", "b"], added: { a: "first", b: "first" } };
  const more = including(before, ["a", "old", "c", "c"], "now");
  assert.deepEqual(more, {
    items: ["old", "a", "b", "c"],
    added: { a: "first", b: "first", c: "now" },
  });

  const less = excluding(more, ["old", "a"]);
  assert.deepEqual(less, { items: ["b", "c"], added: { b: "first", c: "now" } });
  assert.deepEqual(restoring(less, more, ["old", "a"]), more);
  // One the person added again meanwhile stays where it is, with its new time.
  const again = including(less, ["a"], "later");
  assert.deepEqual(restoring(again, more, ["old", "a"]), {
    items: ["old", "b", "c", "a"],
    added: { a: "later", b: "first", c: "now" },
  });
});

test("a new order moves its items among their own places", () => {
  assert.deepEqual(arranged(["a", "b", "c", "d"], ["d", "a", "c"]), ["d", "b", "a", "c"]);
  assert.deepEqual(arranged(["a", "b"], ["gone", "b", "a"]), ["b", "a"]);
});
