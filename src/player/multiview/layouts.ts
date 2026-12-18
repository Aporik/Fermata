/** A place on the stage, in fractions of it. */
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** The place of each cell, in the order of the cells. */
export type Layout = Rect[];

const all: Rect = { x: 0, y: 0, width: 1, height: 1 };

function columns(count: number, area: Rect): Rect[] {
  const width = area.width / count;
  return Array.from({ length: count }, (_, index) => ({
    ...area,
    x: area.x + width * index,
    width,
  }));
}

function rows(count: number, area: Rect): Rect[] {
  const height = area.height / count;
  return Array.from({ length: count }, (_, index) => ({
    ...area,
    y: area.y + height * index,
    height,
  }));
}

/** As square as possible. A last row that is not full sits in the middle. */
function grid(count: number, area: Rect): Rect[] {
  const perRow = Math.ceil(Math.sqrt(count));
  return rows(Math.ceil(count / perRow), area).flatMap((row, index) => {
    const inRow = Math.min(perRow, count - index * perRow);
    const width = (row.width / perRow) * inRow;
    return columns(inRow, { ...row, x: row.x + (row.width - width) / 2, width });
  });
}

/** Every layout for a number of cells. The first one is what a new cell falls into. */
export function layoutsFor(count: number): Layout[] {
  const layouts = [grid(count, all)];
  if (count === 2) layouts.push(rows(2, all));
  if (count >= 3) {
    const main = { ...all, width: 0.66 };
    const side = { ...all, x: 0.66, width: 0.34 };
    layouts.push([main, ...rows(count - 1, side)], columns(count, all));
  }
  return layouts;
}
