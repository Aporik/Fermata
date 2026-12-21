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
