/** Where an item lies in its list, in pixels from the list's top left. */
export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** A heading over the items of one group. */
interface PlacedHeading extends Box {
  group: string;
}

/** Where everything in a list lies at one width. */
export interface Placement {
  /** One per item, in the order of the items. The tops never go back up. */
  boxes: Box[];
  headings: PlacedHeading[];
  height: number;
  /** Whether Up and Down go to the next row, or stay in the column. */
  flow: "rows" | "columns";
}

/** Pictures that share a heading, each by its width over its height. */
export interface PictureGroup {
  key: string;
  ratios: number[];
}

const HEADING = 28;
const HEADING_GAP = 8;
const GROUP_GAP = 28;
/** Between two groups that share a line. */
const BESIDE_GAP = 20;
/** The least room that a heading gets where groups share a line. */
const LEAST_GROUP = 132;
/** A line this full is stretched to the end. A shorter one would grow too much. */
const NEARLY_FULL = 0.8;

const sum = (numbers: number[]) => numbers.reduce((total, one) => total + one, 0);

/** How bad it is to leave a whole line empty, against rows that are `e` times too tall or low. */
const EMPTINESS = 0.6;
/** No row gets lower than this part of what was asked. */
const LOWEST = 0.5;

/**
 * Splits pictures into rows that come closest to `target` in height once they fill `width`. It
 * weighs all of them together, so the last row is rarely left with one picture.
 */
function rowsOf(ratios: number[], width: number, target: number, gap: number) {
  /** The best way to lay the first `n` pictures: its cost, and where its last row starts. */
  const best = [{ cost: 0, from: 0 }];
  for (let to = 1; to <= ratios.length; to++) {
    let found = { cost: Infinity, from: to - 1 };
    let ratio = 0;
    for (let from = to - 1; from >= 0; from--) {
      ratio += ratios[from];
      const gaps = gap * (to - from - 1);
      const height = (width - gaps) / ratio;
      if (height < target * LOWEST && from < to - 1) break;
      const filled = (ratio * target + gaps) / width;
      const short = to === ratios.length && filled < NEARLY_FULL;
      const cost =
        best[from].cost + (short ? EMPTINESS * (1 - filled) : Math.log(height / target) ** 2);
      if (cost < found.cost) found = { cost, from };
    }
    best.push(found);
  }
  const rows: number[][] = [];
  for (let to = ratios.length; to > 0; to = best[to].from)
    rows.unshift(ratios.slice(best[to].from, to));
  return rows;
}

/**
 * Lays pictures in rows that fill `width` and keep each picture's shape. Every group starts under
 * its heading. Groups too small for a row share a line, so a quiet week leaves no holes.
 */
export function justified(
  groups: PictureGroup[],
  options: { width: number; target: number; gap: number },
): Placement {
  const { width, target, gap } = options;
  const boxes: Box[] = [];
  const headings: PlacedHeading[] = [];
  let y = 0;

  /** Whole pixels, with the last picture ending exactly where the row does. */
  function lay(ratios: number[], from: number, height: number) {
    let at = from;
    for (const ratio of ratios) {
      const end = at + ratio * height;
      const x = Math.round(at);
      boxes.push({ x, y, width: Math.round(end) - x, height: Math.round(height) });
      at = end + gap;
    }
  }
  const natural = ({ ratios }: PictureGroup, height: number) =>
    sum(ratios) * height + gap * (ratios.length - 1);
  const room = (group: PictureGroup) => Math.max(natural(group, target), LEAST_GROUP);

  /** Groups that wait for others to share their line. */
  let line: PictureGroup[] = [];
  const lineWidth = (groups: PictureGroup[]) =>
    sum(groups.map(room)) + BESIDE_GAP * (groups.length - 1);
  function endLine() {
    if (!line.length) return;
    const gaps =
      BESIDE_GAP * (line.length - 1) + gap * sum(line.map(({ ratios }) => ratios.length - 1));
    const fill = (width - gaps) / sum(line.flatMap(({ ratios }) => ratios));
    // A group that its heading holds open leaves the pictures less than the whole line.
    const stretched =
      lineWidth(line) >= width * NEARLY_FULL &&
      line.every((group) => natural(group, fill) >= LEAST_GROUP);
    const height = stretched ? fill : target;
    const top = y;
    let x = 0;
    for (const group of line) {
      const wide = Math.min(Math.max(natural(group, height), LEAST_GROUP), width - x);
      headings.push({ group: group.key, x: Math.round(x), y: top, width: wide, height: HEADING });
      y = top + HEADING + HEADING_GAP;
      lay(group.ratios, x, height);
      x += wide + BESIDE_GAP;
    }
    y += Math.round(height) + GROUP_GAP;
    line = [];
  }

  for (const group of groups) {
    if (!group.ratios.length) continue;
    if (natural(group, target) <= width * NEARLY_FULL) {
      if (line.length && lineWidth([...line, group]) > width) endLine();
      line.push(group);
      continue;
    }
    endLine();
    headings.push({ group: group.key, x: 0, y, width, height: HEADING });
    y += HEADING + HEADING_GAP;
    const rows = rowsOf(group.ratios, width, target, gap);
    for (const [index, row] of rows.entries()) {
      const fill = (width - gap * (row.length - 1)) / sum(row);
      const nearly = natural({ key: "", ratios: row }, target) >= width * NEARLY_FULL;
      const height = index < rows.length - 1 || nearly ? fill : target;
      lay(row, 0, height);
      y += Math.round(height) + gap;
    }
    y += GROUP_GAP - gap;
  }
  endLine();
  return { boxes, headings, height: Math.max(y - GROUP_GAP, 0), flow: "rows" };
}

/** Columns that are `least` wide or more, and how wide each is. */
export function columnsIn(width: number, least: number, gap: number) {
  const count = Math.max(2, Math.floor((width + gap) / (least + gap)));
  return { count, width: Math.floor((width - gap * (count - 1)) / count) };
}

/** Lays cards of known heights in columns, each under the shortest column so far. */
export function masonry(
  heights: number[],
  columns: { count: number; width: number },
  gap: number,
): Placement {
  const ends = Array.from({ length: columns.count }, () => 0);
  const boxes = heights.map((height) => {
    const y = Math.min(...ends);
    const column = ends.indexOf(y);
    ends[column] = y + height + gap;
    return { x: column * (columns.width + gap), y, width: columns.width, height };
  });
  return {
    boxes,
    headings: [],
    height: Math.max(Math.max(...ends) - gap, 0),
    flow: "columns",
  };
}

/** The items that touch the stretch of the list from `top` to `bottom`. */
export function touching(boxes: Box[], top: number, bottom: number) {
  return boxes.flatMap((box, index) => (box.y + box.height > top && box.y < bottom ? [index] : []));
}

const middle = (box: Box) => box.x + box.width / 2;

/** Where `key` leads from the item at `from`, or `undefined` when it leads nowhere. */
export function placedStep({ boxes, flow }: Placement, from: number, key: string) {
  if (key === "Home") return 0;
  if (key === "End") return boxes.length - 1;
  if (key === "ArrowLeft") return from > 0 ? from - 1 : undefined;
  if (key === "ArrowRight") return from < boxes.length - 1 ? from + 1 : undefined;
  if (key !== "ArrowDown" && key !== "ArrowUp") return undefined;
  const start = boxes[from];
  const away = (box: Box) =>
    key === "ArrowDown" ? box.y - start.y - start.height : start.y - box.y - box.height;
  const aside = (box: Box) => Math.abs(middle(box) - middle(start));
  let best: number | undefined;
  for (const [index, box] of boxes.entries()) {
    if (away(box) < 0 || (flow === "columns" && box.x !== start.x)) continue;
    const other = best === undefined ? undefined : boxes[best];
    if (
      !other ||
      away(box) < away(other) ||
      (away(box) === away(other) && aside(box) < aside(other))
    )
      best = index;
  }
  return best;
}
