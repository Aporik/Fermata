import assert from "node:assert/strict";
import test from "node:test";
import { byDay, homeListFromHash } from "./lists.ts";

const now = new Date(2026, 11, 22, 1);
const saved = (...date) => ({ savedAt: new Date(...date).toISOString() });

test("saved items are grouped by the local day, and undated ones come last", () => {
  const rows = [
    saved(2026, 11, 22, 0, 30),
    saved(2026, 11, 21, 23, 50),
    saved(2026, 11, 21, 0, 10),
    saved(2026, 11, 5, 12),
    saved(2025, 11, 31, 12),
    { savedAt: null },
    { savedAt: null },
  ];
  assert.deepEqual(
    byDay(rows, now).map(({ label, from, rows }) => [label, from, rows.length]),
    [
      ["오늘", 0, 1],
      ["어제", 1, 2],
      ["12월 5일 (토)", 3, 1],
      ["2025년 12월 31일 (수)", 4, 1],
      ["날짜 미상", 5, 2],
    ],
  );
});

test("only a list of Home has a page under it", () => {
  assert.equal(homeListFromHash("#home/saved"), "saved");
  assert.equal(homeListFromHash("#home/toString"), undefined);
  assert.equal(homeListFromHash("#home"), undefined);
});
