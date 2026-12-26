import assert from "node:assert/strict";
import test from "node:test";
import { chaptersOf, nextStart, previousStart } from "./tracks.ts";

test("splits a bar into talk and song chapters and breaks across gaps", () => {
  const tracks = [
    { start: 100, end: 200 },
    { start: 300, end: 400 },
  ];
  const gaps = [{ start: 240, end: 260 }];
  assert.deepEqual(chaptersOf({ start: 0, end: 500 }, tracks, gaps), [
    { start: 0, end: 100 },
    { start: 100, end: 200 },
    { start: 200, end: 240 },
    { start: 260, end: 300 },
    { start: 300, end: 400 },
    { start: 400, end: 500 },
  ]);
});

test("merges back-to-back tracks without a phantom talk chapter between them", () => {
  const tracks = [
    { start: 100, end: 200 },
    { start: 200.4, end: 300 },
  ];
  assert.deepEqual(chaptersOf({ start: 0, end: 400 }, tracks), [
    { start: 0, end: 100 },
    { start: 100, end: 200.4 },
    { start: 200.4, end: 300 },
    { start: 300, end: 400 },
  ]);
});

test("steps across every chapter including talk stretches with the 3-second restart rule", () => {
  const chapters = chaptersOf(
    { start: 0, end: 500 },
    [
      { start: 100, end: 200 },
      { start: 300, end: 400 },
    ],
    [{ start: 240, end: 260 }],
  );

  // Next steps through every chapter: intro -> song 1 -> talk -> post-gap talk -> song 2 -> outro.
  assert.equal(nextStart(chapters, 10), 100);
  assert.equal(nextStart(chapters, 150), 200);
  assert.equal(nextStart(chapters, 210), 260);
  assert.equal(nextStart(chapters, 270), 300);
  assert.equal(nextStart(chapters, 350), 400);
  assert.equal(nextStart(chapters, 410), undefined);

  // Previous restarts from 3s in, else jumps to the preceding chapter, and disables at the start.
  assert.equal(previousStart(chapters, 0), undefined);
  assert.equal(previousStart(chapters, 2.5), undefined);
  assert.equal(previousStart(chapters, 3), 0);
  assert.equal(previousStart(chapters, 102), 0);
  assert.equal(previousStart(chapters, 105), 100);
  assert.equal(previousStart(chapters, 201), 100);
  assert.equal(previousStart(chapters, 250), 200);
  assert.equal(previousStart(chapters, 500), 400);
});
