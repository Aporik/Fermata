import assert from "node:assert/strict";
import test from "node:test";
import { gapAt, gapsOf, snap } from "./gaps.ts";

// A recording that started 12:31 into an hour, missed a minute at 33:20, and ended at 58:00.
const pieces = [
  { start: 751, end: 2000 },
  { start: 2060, end: 3480 },
];
const bar = { start: 0, end: 3600 };
const gaps = gapsOf(pieces, bar);

test("lists the stretches no piece covers, at the start, between pieces, and at the end", () => {
  assert.deepEqual(gaps, [
    { start: 0, end: 751, at: "start", back: 751 },
    { start: 2000, end: 2060, at: "middle", back: 1999 },
    { start: 3480, end: 3600, at: "end", back: 3479 },
  ]);
});

test("leaves out seams under a second and a bar that pieces fill", () => {
  const seams = [
    { start: 0.4, end: 10 },
    { start: 10.5, end: 20 },
  ];
  assert.deepEqual(gapsOf(seams, { start: 0, end: 20.9 }), []);
  assert.deepEqual(gapsOf([{ start: 0, end: Infinity }], { start: 0, end: 100 }), []);
  assert.deepEqual(gapsOf([], bar), []);
});

test("counts a range's own start and end as the bar's", () => {
  assert.deepEqual(gapsOf([{ start: 751, end: 800 }], { start: 700, end: 900 }), [
    { start: 700, end: 751, at: "start", back: 751 },
    { start: 800, end: 900, at: "end", back: 799 },
  ]);
});

test("moves back no earlier than the start of a short piece", () => {
  const short = [
    { start: 0, end: 10 },
    { start: 20, end: 20.5 },
    { start: 30, end: 40 },
  ];
  assert.equal(gapsOf(short, { start: 0, end: 40 })[1].back, 20);
});

test("finds the gap a second falls in, its end excluded", () => {
  assert.equal(gapAt(gaps, 0), gaps[0]);
  assert.equal(gapAt(gaps, 750.9), gaps[0]);
  assert.equal(gapAt(gaps, 751), undefined);
  assert.equal(gapAt(gaps, 2030), gaps[1]);
});

test("leaves a second where a piece plays alone", () => {
  for (const toward of ["nearest", "back", "forward"])
    assert.equal(snap(gaps, 1000, toward), undefined);
});

test("lands a seek before the first piece on its start, whichever way it moves", () => {
  for (const toward of ["nearest", "back", "forward"]) assert.equal(snap(gaps, 300, toward), 751);
});

test("lands a pointer between pieces on the nearer edge", () => {
  assert.equal(snap(gaps, 2010, "nearest"), 1999);
  assert.equal(snap(gaps, 2050, "nearest"), 2060);
});

test("lands a move back before the gap and a move forward after it", () => {
  assert.equal(snap(gaps, 2055, "back"), 1999);
  assert.equal(snap(gaps, 2005, "forward"), 2060);
});

test("lands past the last piece on its end, where playback ends", () => {
  assert.equal(snap(gaps, 3590, "nearest"), 3480);
  assert.equal(snap(gaps, 3590, "forward"), 3480);
  assert.equal(snap(gaps, 3590, "back"), 3479);
});
