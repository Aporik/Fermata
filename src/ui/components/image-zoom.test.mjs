import assert from "node:assert/strict";
import { test } from "node:test";
import { closeUp, FIT, fit, hold, layOver, zoomAt } from "./image-zoom.ts";

const frame = { width: 1000, height: 600 };
const wide = { width: 4000, height: 1200 };
const tall = { width: 500, height: 6000 };
const small = { width: 300, height: 200 };

test("a picture fits its frame in its own shape and never grows past its own size", () => {
  assert.deepEqual(fit(wide, frame), { width: 1000, height: 300 });
  assert.deepEqual(fit(tall, frame), { width: 50, height: 600 });
  assert.deepEqual(fit(small, frame), small);
});

test("a press zooms to the own size, and past it when that shows already", () => {
  assert.equal(closeUp(wide, fit(wide, frame)), 4);
  assert.equal(closeUp(small, fit(small, frame)), 2);
});

test("a zoom keeps what lies under the pointer", () => {
  const picture = { width: 4000, height: 2400 };
  const sizes = { picture, fitted: fit(picture, frame), frame };
  const point = { x: 200, y: -90 };
  const under = (view) => ({
    x: (point.x - view.x) / view.scale,
    y: (point.y - view.y) / view.scale,
  });
  const once = zoomAt(FIT, 2, point, sizes);
  const twice = zoomAt(once, 3.2, point, sizes);
  assert.deepEqual(under(once), point);
  assert.ok(Math.abs(under(twice).x - point.x) < 1e-9);
  assert.ok(Math.abs(under(twice).y - point.y) < 1e-9);
});

test("a zoom ends between the whole picture and four times its own size", () => {
  const sizes = { picture: wide, fitted: fit(wide, frame), frame };
  assert.equal(zoomAt(FIT, 0.4, { x: 10, y: 10 }, sizes), FIT);
  assert.equal(zoomAt(FIT, 90, { x: 0, y: 0 }, sizes).scale, 16);
});

test("a zoomed picture leaves no gap where it is larger than its frame", () => {
  const fitted = fit(wide, frame);
  // At twice the size it is 2000 wide and 600 tall.
  assert.deepEqual(hold({ x: 900, y: 40, scale: 2 }, fitted, frame), { x: 500, y: 0, scale: 2 });
});

test("a picture lies over the box it came from", () => {
  const fitted = { width: 1000, height: 500 };
  const box = { x: 30, y: 40, width: 100, height: 100 };
  assert.deepEqual(layOver(box, fitted, false), {
    view: { x: 30, y: 40, scale: 0.1 },
    cut: { x: 0, y: 0 },
  });
  // A square that crops shows the middle half.
  assert.deepEqual(layOver(box, fitted, true), {
    view: { x: 30, y: 40, scale: 0.2 },
    cut: { x: 250, y: 0 },
  });
});
