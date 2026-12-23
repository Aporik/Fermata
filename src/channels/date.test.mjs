import assert from "node:assert/strict";
import test from "node:test";
import { formatPublished } from "./date.ts";

const year = new Date().getFullYear();
const label = (published) => formatPublished(published).label;
const approximate = (ago, unit) => ({
  precision: "approximate",
  ago,
  unit,
  observed: new Date(year, 5, 20, 12).toISOString(),
});

test("a date names its year only when it is not this year", () => {
  assert.equal(label({ precision: "day", on: `${year}-12-16` }), "12월 16일");
  assert.equal(label({ precision: "day", on: "2019-04-02" }), "2019년 4월 2일");
});

test("the time of an exact date is in the tooltip", () => {
  const at = new Date(year, 11, 16, 21, 5).toISOString();
  const date = formatPublished({ precision: "exact", at });
  assert.deepEqual(date, { label: "12월 16일", tooltip: `${year}. 12. 16. 21:05` });
});

test("a schedule shows its time, unless only its day is known", () => {
  const at = new Date(year, 11, 16, 21, 5).toISOString();
  assert.equal(formatPublished({ precision: "exact", at }, true).label, "12월 16일 21:05");
  assert.equal(formatPublished({ precision: "day", on: `${year}-12-16` }, true).label, "12월 16일");
});

test("an estimate shows as far as it is known, and the tooltip says it is one", () => {
  assert.equal(label(approximate(3, "week")), "5월 30일");
  assert.equal(label(approximate(2, "month")), "4월");
  assert.equal(label(approximate(8, "month")), `${year - 1}년 10월`);
  assert.equal(label(approximate(1, "year")), `${year - 1}년`);
  const { tooltip } = formatPublished(approximate(3, "week"));
  assert.equal(tooltip, `${year}. 6. 20. 기준 약 3주 전으로 추정`);
});

test("a date that is missing or was not read is unknown", () => {
  assert.deepEqual(formatPublished(null), { label: "날짜 미상" });
  assert.deepEqual(formatPublished(approximate(0, "unknown")), { label: "날짜 미상" });
});
