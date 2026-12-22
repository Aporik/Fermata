import assert from "node:assert/strict";
import test from "node:test";
import { openedWith, openFeed, startingAt } from "./feed.ts";

const short = (item) => ({ item, title: item, image: undefined });

test("a Short goes through the list it was opened from", () => {
  const list = [short("b"), short("a")];
  openFeed(list);
  assert.equal(openedWith("a"), list);
  assert.equal(openedWith("c"), undefined);
  openFeed([short("c")]);
  assert.equal(openedWith("a"), undefined);
});

test("a Short the list lacks comes first", () => {
  const list = [short("a"), short("b")];
  assert.equal(startingAt(short("b"), list), list);
  assert.deepEqual(
    startingAt(short("c"), list).map(({ item }) => item),
    ["c", "a", "b"],
  );
});
