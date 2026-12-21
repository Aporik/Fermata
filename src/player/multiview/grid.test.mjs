import assert from "node:assert/strict";
import { test } from "node:test";
import { boxOf, drop, newBox, nudged, put, resized, VIDEO_SIZES } from "./grid.ts";
import { layoutsFor } from "./layouts.ts";

const box = (x, y, width, height) => ({ x, y, width, height });
const halves = { a: box(0, 0, 24, 48), b: box(24, 0, 24, 48) };

test("every layout falls on the grid without overlaps or gaps between its cells", () => {
  for (let videos = 1; videos <= 9; videos++)
    for (const chats of [0, 1, 2])
      for (const layout of layoutsFor(videos, chats)) {
        const taken = new Set();
        const boxes = layout.map(boxOf);
        assert.equal(boxes.length, videos + chats);
        for (const cell of boxes)
          for (let y = cell.y; y < cell.y + cell.height; y++)
            for (let x = cell.x; x < cell.x + cell.width; x++) {
              assert(!taken.has(`${x},${y}`), `${videos} videos, ${chats} chats`);
              taken.add(`${x},${y}`);
            }
      }
});

test("a cell in the way takes the old place or the nearest free one", () => {
  const before = { a: box(0, 0, 12, 12), b: box(24, 0, 12, 12) };
  assert.deepEqual(put(before, "a", box(24, 0, 12, 12)), {
    a: box(24, 0, 12, 12),
    b: box(0, 0, 12, 12),
  });
  assert.deepEqual(put({ ...before, a: box(0, 0, 24, 48) }, "a", box(4, 0, 24, 48)).b.x, 28);
});

test("a stage without room stays as it was, or trades the cell under the middle", () => {
  assert.equal(put(halves, "a", box(0, 0, 30, 48)), halves);
  assert.equal(put(halves, "a", box(0, 0, 48, 48)), halves);
  assert.equal(drop(halves, "a", box(6, 0, 24, 48)), halves);
  assert.deepEqual(drop(halves, "a", box(20, 0, 24, 48)), { a: halves.b, b: halves.a });
});

test("an arrow key moves by one step, or past what is in the way", () => {
  assert.deepEqual(nudged({ a: box(0, 0, 12, 12) }, "a", 1, 0).a, box(1, 0, 12, 12));
  assert.deepEqual(nudged(halves, "a", 1, 0), { a: halves.b, b: halves.a });
  assert.equal(nudged(halves, "a", -1, 0), halves);
});

test("a cell resizes from either side, down to the least size and up to the stage", () => {
  const least = { width: 8, height: 8 };
  const cell = box(12, 12, 24, 24);
  assert.deepEqual(resized(cell, { x: "start" }, 40, 0, least), box(28, 12, 8, 24));
  assert.deepEqual(resized(cell, { x: "end", y: "start" }, 40, -40, least), box(12, 0, 36, 36));
  assert.deepEqual(resized(box(0, 0, 4, 4), { x: "end" }, -2, 0, least), box(0, 0, 4, 4));
});

test("a new cell takes the largest size that is free", () => {
  assert.deepEqual(newBox({}, VIDEO_SIZES), box(0, 0, 24, 24));
  assert.deepEqual(newBox({ a: box(0, 0, 36, 48) }, VIDEO_SIZES), box(36, 0, 12, 12));
  assert.equal(newBox(halves, VIDEO_SIZES), undefined);
});
