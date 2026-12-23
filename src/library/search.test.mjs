import assert from "node:assert/strict";
import test from "node:test";
import { searchFromHash, searchHref } from "./search.ts";

test("an address keeps the whole search", () => {
  const search = {
    query: "봄 노래 & 100% #1",
    tab: "songs",
    sort: "oldest",
    channel: "0190-ab_c",
    kind: "live",
    filter: "saved",
    tag: "라디오?",
  };
  assert.deepEqual(searchFromHash(searchHref(search)), search);
});

test("a plain search has a short address", () => {
  const plain = {
    query: "",
    tab: undefined,
    sort: "newest",
    channel: undefined,
    kind: undefined,
    filter: "all",
    tag: undefined,
  };
  assert.equal(searchHref(plain), "#search");
  assert.deepEqual(searchFromHash("#search"), plain);
  assert.equal(searchHref({ ...plain, sort: "oldest" }), "#search?sort=oldest");
  assert.deepEqual(
    searchFromHash("#search?tab=unknown&sort=unknown&kind=unknown&filter=unknown"),
    plain,
  );
});

test("another page is no search", () => {
  assert.equal(searchFromHash("#searching"), undefined);
  assert.equal(searchFromHash("#channels"), undefined);
});
