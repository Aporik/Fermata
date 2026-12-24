/** The rows of a grid whose heights are known only once they rendered. */
export interface Rows {
  count: number;
  gap: number;
  /** A row that never rendered has an estimate. */
  height: (row: number) => number;
}

/** The rows to render, and the space that stands in for the others. */
export interface Window {
  from: number;
  /** Past the last one. */
  to: number;
  before: number;
  after: number;
}

/** Where `row` starts below the top of the grid. */
export function topOf(rows: Rows, row: number) {
  let top = 0;
  for (let i = 0; i < row; i++) top += rows.height(i) + rows.gap;
  return top;
}

/**
 * The rows that touch a view `size` tall, plus `spare` rows on each side. `top` is where the grid
 * starts in the view, which is negative once it scrolled out.
 */
export function windowOf(rows: Rows, top: number, size: number, spare: number): Window {
  /** How many rows ended above the view, and how many started above its end. */
  let first = 0;
  let last = 0;
  let at = top;
  for (let row = 0; row < rows.count && at < size; row++) {
    const bottom = at + rows.height(row);
    if (bottom <= 0) first = row + 1;
    last = row + 1;
    at = bottom + rows.gap;
  }
  const from = Math.max(0, Math.min(first, rows.count - 1) - spare);
  const to = Math.min(rows.count, Math.max(last, from) + spare);
  const start = topOf(rows, from);
  const end = topOf(rows, to);
  // The grid's own gap follows the space, so each space is one gap shorter.
  const space = (length: number) => Math.max(0, length - rows.gap);
  return { from, to, before: space(start), after: space(topOf(rows, rows.count) - end) };
}

/**
 * The row that holds a view `size` tall in place as rows come or go: the first one left of those
 * from `first`, the first row in view, on. Returns its place in `after` and the top it should have,
 * which is where it was, or that of `first` for a row that was below the view.
 */
export function anchorOf<K>(
  before: ReadonlyMap<K, number>,
  after: ReadonlyMap<K, number>,
  first: { place: number; top: number },
  size: number,
  pitch: number,
) {
  for (const [key, was] of before) {
    const place = was < first.place ? undefined : after.get(key);
    if (place === undefined) continue;
    const top = first.top + (was - first.place) * pitch;
    return { place, top: top < size ? top : first.top };
  }
  return undefined;
}

/**
 * The places of the rows to render, in order: those from `from` up to `to` and the `kept` ones. With
 * `stops`, which tells the rows that Tab stops at, also each one that Tab may go to next, from a
 * rendered row or from outside the list.
 */
export function placesOf(
  { from, to, count }: { from: number; to: number; count: number },
  kept: readonly number[],
  stops?: (place: number) => boolean,
) {
  const places = new Set(kept);
  for (let place = from; place < Math.min(to, count); place++) places.add(place);
  /** Adds the first row that Tab stops at from `place` on. */
  function reach(place: number, step: 1 | -1) {
    while (place >= 0 && place < count && !stops?.(place)) place += step;
    if (place >= 0 && place < count) places.add(place);
  }
  if (stops) {
    reach(0, 1);
    reach(from - 1, -1);
    reach(to, 1);
    reach(count - 1, -1);
    for (const place of kept) {
      reach(place - 1, -1);
      reach(place + 1, 1);
    }
  }
  return [...places].sort((a, b) => a - b);
}
