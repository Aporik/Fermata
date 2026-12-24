import assert from "node:assert/strict";
import { test } from "node:test";
import { anchorOf, placesOf, topOf, windowOf } from "./rows.ts";

const rows = (count, height = () => 100) => ({ count, gap: 10, height });

test("renders the rows in view and the spare ones around them", () => {
  // The view starts 1,000 px into the grid, inside row 9, and ends inside row 13.
  assert.deepEqual(windowOf(rows(40), -1000, 500, 2), {
    from: 7,
    to: 16,
    before: 760,
    after: 2630,
  });
});

test("the spaces and the rows between them add up to the whole grid", () => {
  const grid = rows(40, (row) => 80 + (row % 3) * 20);
  const total = topOf(grid, 40) - 10;
  for (const top of [300, 0, -45, -1700, -9000]) {
    const { from, to, before, after } = windowOf(grid, top, 600, 3);
    const shown = topOf(grid, to) - topOf(grid, from) - 10;
    const spaces = [before, after].filter((space) => space > 0);
    const gaps = spaces.length * 10;
    assert.equal(shown + spaces.reduce((sum, space) => sum + space, 0) + gaps, total);
  }
});

test("a grid outside the view keeps the rows nearest to it", () => {
  assert.deepEqual(windowOf(rows(40), 900, 500, 3), { from: 0, to: 3, before: 0, after: 4060 });
  assert.equal(windowOf(rows(5), -9000, 500, 3).to, 5);
  assert.deepEqual(windowOf(rows(0), 0, 500, 3), { from: 0, to: 0, before: 0, after: 0 });
});

test("a list keeps its focused row, which may be far from the view", () => {
  assert.deepEqual(placesOf({ from: 10, to: 13, count: 40 }, []), [10, 11, 12]);
  assert.deepEqual(placesOf({ from: 10, to: 13, count: 40 }, [2, 11, 30]), [2, 10, 11, 12, 30]);
  // The list shrank under the view.
  assert.deepEqual(placesOf({ from: 10, to: 13, count: 11 }, []), [10]);
});

test("Tab finds the row it would reach if every row were there", () => {
  const every = () => true;
  assert.deepEqual(
    placesOf({ from: 10, to: 12, count: 40 }, [25], every),
    [0, 9, 10, 11, 12, 24, 25, 26, 39],
  );
  // Only every seventh row holds something to focus.
  const some = (place) => place % 7 === 3;
  assert.deepEqual(
    placesOf({ from: 11, to: 13, count: 40 }, [31], some),
    [3, 10, 11, 12, 17, 24, 31, 38],
  );
  assert.deepEqual(
    placesOf({ from: 0, to: 3, count: 3 }, [], () => false),
    [0, 1, 2],
  );
  assert.deepEqual(placesOf({ from: 0, to: 0, count: 0 }, [], every), []);
});

test("the view holds on to the first of its rows that is left", () => {
  const before = new Map(Array.from({ length: 40 }, (_, place) => [place, place]));
  const without = (from, to) =>
    new Map([...before.keys()].filter((key) => key < from || key > to).map((key, i) => [key, i]));
  // Rows 10 to 14 are in view.
  const anchor = (after) => anchorOf(before, after, { place: 10, top: -30 }, 500, 100);
  assert.deepEqual(anchor(without(2, 5)), { place: 6, top: -30 });
  assert.deepEqual(anchor(without(2, 12)), { place: 2, top: 270 });
  // Every row in view went, so the next one takes the place of the first.
  assert.deepEqual(anchor(without(8, 30)), { place: 8, top: -30 });
  assert.equal(anchor(without(8, 39)), undefined);
});
