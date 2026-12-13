/** A place on the stage, in fractions of it. */
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Layout {
  videos: Rect[];
  chats: Rect[];
}

const chatWidth = 0.24;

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

/** Every layout for a number of videos. The first one is what a new video falls into. */
export function layoutsFor(count: number): Layout[] {
  const all = { x: 0, y: 0, width: 1, height: 1 };
  const left = { ...all, width: 1 - chatWidth };
  const right = { ...all, x: 1 - chatWidth, width: chatWidth };
  const layouts: Layout[] = [
    { videos: grid(count, all), chats: [] },
    { videos: grid(count, left), chats: [right] },
  ];
  if (count >= 2) layouts.push({ videos: grid(count, left), chats: rows(2, right) });
  if (count === 2) layouts.push({ videos: rows(2, all), chats: [] });
  if (count >= 3) {
    const main = { ...all, width: 0.66 };
    const side = { ...all, x: 0.66, width: 0.34 };
    layouts.push({ videos: [main, ...rows(count - 1, side)], chats: [] });
    layouts.push({ videos: columns(count, all), chats: [] });
  }
  return layouts;
}
