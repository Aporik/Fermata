import assert from "node:assert/strict";
import { test } from "node:test";
import { columnsIn, justified, masonry, placedStep, touching } from "./placed.ts";

const WIDTH = 1000;
const options = { width: WIDTH, target: 200, gap: 8 };
const group = (key, ...ratios) => ({ key, ratios });
const wide = 16 / 9;

/** The boxes of each row, from the top. */
function rows({ boxes }) {
  return [...Map.groupBy(boxes, (box) => box.y).values()];
}

test("full rows end at the edge and keep the shape of every picture", () => {
  const ratios = [wide, 9 / 16, 1, wide, 21 / 9, 4 / 3, wide, 0.8, wide, wide, 1.5, wide];
  const { boxes } = justified([group("day", ...ratios)], options);
  assert.equal(boxes.length, ratios.length);
  for (const [index, box] of boxes.entries())
    assert.ok(Math.abs(box.width - box.height * ratios[index]) <= 2, `picture ${index}`);
  for (const row of rows({ boxes }).slice(0, -1)) {
    const last = row.at(-1);
    assert.equal(last.x + last.width, WIDTH);
    assert.ok(row[0].height > 130 && row[0].height < 300, `height ${row[0].height}`);
    for (let i = 1; i < row.length; i++) {
      const gap = row[i].x - row[i - 1].x - row[i - 1].width;
      assert.ok(gap >= 7 && gap <= 9);
    }
  }
});

test("no row is left with one picture alone, however many there are", () => {
  for (let count = 4; count <= 40; count++) {
    const ratios = Array.from({ length: count }, (_, index) => [wide, 1, 9 / 16, wide][index % 4]);
    for (const row of rows(justified([group("day", ...ratios)], options))) {
      const last = row.at(-1);
      assert.ok(last.x + last.width > WIDTH * 0.7, `${count} pictures`);
      assert.ok(row[0].height >= 100 && row[0].height <= 320, `${count}: ${row[0].height}`);
    }
  }
});

test("small groups share a line, each under its own heading", () => {
  const placed = justified([group("a", wide), group("b", 0.5), group("c", wide, wide)], options);
  const [a, b, c] = placed.headings;
  assert.deepEqual([a.y, b.y], [0, 0]);
  // The narrow picture leaves its heading room to be read.
  assert.equal(b.width, 132);
  assert.ok(b.x > a.x + a.width);
  // The third one does not fit beside them.
  assert.ok(c.y > placed.boxes[1].y + placed.boxes[1].height);
  assert.equal(c.x, 0);
});

test("a line of small groups that nearly fills the width is stretched to its end", () => {
  const { boxes, headings } = justified([group("a", wide), group("b", wide, 1)], options);
  assert.equal(headings.length, 2);
  assert.equal(boxes.at(-1).x + boxes.at(-1).width, WIDTH);
  assert.ok(boxes[0].height > 200 && boxes[0].height < 250);
});

test("a picture wider than the list fits in it", () => {
  const { boxes } = justified([group("day", 12, wide)], options);
  assert.equal(boxes[0].width, WIDTH);
  assert.equal(boxes[0].height, 83);
});

test("nothing to lay out takes no room", () => {
  assert.deepEqual(justified([], options), { boxes: [], headings: [], height: 0, flow: "rows" });
  assert.equal(masonry([], columnsIn(WIDTH, 240, 12), 12).height, 0);
});

test("each card goes under the shortest column, so the tops never go back up", () => {
  const columns = columnsIn(WIDTH, 240, 12);
  assert.deepEqual(columns, { count: 4, width: 241 });
  const heights = [100, 300, 50, 200, 80, 90, 120, 60, 400, 30];
  const { boxes, height } = masonry(heights, columns, 12);
  assert.deepEqual([boxes[4].x, boxes[4].y], [boxes[2].x, 62]);
  for (let i = 1; i < boxes.length; i++) assert.ok(boxes[i].y >= boxes[i - 1].y);
  assert.equal(height, Math.max(...boxes.map((box) => box.y + box.height)));
});

test("a narrow list still has two columns", () => {
  assert.equal(columnsIn(300, 240, 12).count, 2);
});

test("only what touches the view is rendered", () => {
  const boxes = [0, 100, 200, 300].map((y) => ({ x: 0, y, width: 50, height: 100 }));
  assert.deepEqual(touching(boxes, 100, 201), [1, 2]);
});

test("Up and Down go to the nearest picture of the next row, also of a short one", () => {
  const placed = justified([group("a", ...Array(9).fill(wide)), group("b", 1)], options);
  const [first, second, third] = rows(placed).map((row) => placed.boxes.indexOf(row[0]));
  assert.equal(placedStep(placed, first, "ArrowDown"), second);
  assert.equal(placedStep(placed, second, "ArrowUp"), first);
  const right = third - 1;
  assert.ok(placedStep(placed, right, "ArrowDown") >= third);
  assert.equal(placedStep(placed, 9, "ArrowDown"), undefined);
  assert.equal(placedStep(placed, 0, "ArrowUp"), undefined);
});

test("Up and Down stay in the column of a masonry", () => {
  const placed = masonry([100, 300, 50, 80], { count: 2, width: 100 }, 10);
  // The third and the fourth card both went under the first.
  assert.equal(placedStep(placed, 0, "ArrowDown"), 2);
  assert.equal(placedStep(placed, 2, "ArrowDown"), 3);
  assert.equal(placedStep(placed, 1, "ArrowDown"), undefined);
  assert.equal(placedStep(placed, 3, "ArrowLeft"), 2);
  assert.equal(placedStep(placed, 1, "End"), 3);
  assert.equal(placedStep(placed, 1, "Home"), 0);
});
