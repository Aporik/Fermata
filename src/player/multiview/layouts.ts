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

/** The width of the column of chats beside the videos. */
const CHAT_WIDTH = 0.25;

/**
 * Every layout for a number of videos with a number of chats, whose places come last. The first
 * one is what a new cell falls into.
 */
export function layoutsFor(videos: number, chats: number): Layout[] {
  const stage = chats ? { ...all, width: 1 - CHAT_WIDTH } : all;
  const layouts = [grid(videos, stage)];
  if (videos === 2) layouts.push(rows(2, stage));
  if (videos >= 3) {
    const width = stage.width * (2 / 3);
    const main = { ...stage, width };
    const side = { ...stage, x: width, width: stage.width - width };
    layouts.push([main, ...rows(videos - 1, side)], columns(videos, stage));
  }
  const beside = chats ? rows(chats, { ...all, x: stage.width, width: CHAT_WIDTH }) : [];
  return layouts.map((layout) => [...layout, ...beside]);
}
