import type { Rect } from "./layouts";

/** Steps across and down the stage. A place the person chose falls on them at every window size. */
export const GRID = 48;

/** A cell's place in grid steps. */
export type Box = Rect;
/** The place of each cell, by its ID. */
export type Boxes = Record<string, Box>;

/** Sides of a cell that a drag or a key moves. */
export interface Edges {
  x?: "start" | "end";
  y?: "start" | "end";
}

/** Rounds edges rather than sizes, so cells that touch still touch. */
export function boxOf(rect: Rect): Box {
  const x = Math.round(rect.x * GRID);
  const y = Math.round(rect.y * GRID);
  return {
    x,
    y,
    width: Math.round((rect.x + rect.width) * GRID) - x,
    height: Math.round((rect.y + rect.height) * GRID) - y,
  };
}

export const rectOf = (box: Box): Rect => ({
  x: box.x / GRID,
  y: box.y / GRID,
  width: box.width / GRID,
  height: box.height / GRID,
});

const overlaps = (a: Box, b: Box) =>
  a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;

const within = (box: Box) =>
  box.x >= 0 && box.y >= 0 && box.x + box.width <= GRID && box.y + box.height <= GRID;

const clamp = (value: number, low: number, high: number) => Math.min(Math.max(value, low), high);

/** Moves a box and keeps it on the stage. */
export const moved = (box: Box, dx: number, dy: number): Box => ({
  ...box,
  x: clamp(box.x + dx, 0, GRID - box.width),
  y: clamp(box.y + dy, 0, GRID - box.height),
});

/** Moves the `edges` of a box, which gets no smaller than `least` and stays on the stage. */
export function resized(
  box: Box,
  edges: Edges,
  dx: number,
  dy: number,
  least: { width: number; height: number },
): Box {
  const across = side(box.x, box.width, edges.x, dx, least.width);
  const down = side(box.y, box.height, edges.y, dy, least.height);
  return { x: across.from, width: across.length, y: down.from, height: down.length };
}

function side(from: number, length: number, edge: Edges["x"], by: number, least: number) {
  // A cell that is already smaller only grows.
  const shortest = Math.min(least, length);
  const end = from + length;
  if (edge === "start") {
    const start = clamp(from + by, 0, end - shortest);
    return { from: start, length: end - start };
  }
  if (edge === "end") return { from, length: clamp(end + by, from + shortest, GRID) - from };
  return { from, length };
}

/** The free place nearest to `wanted` of its size, or `undefined` when none is free. */
function vacant(wanted: Box, taken: Box[]): Box | undefined {
  let best: Box | undefined;
  let nearest = Infinity;
  for (let y = 0; y <= GRID - wanted.height; y++)
    for (let x = 0; x <= GRID - wanted.width; x++) {
      const distance = Math.abs(x - wanted.x) + Math.abs(y - wanted.y);
      if (distance >= nearest) continue;
      const box = { ...wanted, x, y };
      if (taken.some((other) => overlaps(box, other))) continue;
      best = box;
      nearest = distance;
    }
  return best;
}

/**
 * Puts a cell at `wanted`. A single cell in the way takes the old place when it fits there, else
 * the cells in the way move to the nearest free places of their size. Returns `before` itself when
 * they do not all fit.
 */
export function put(before: Boxes, id: string, wanted: Box): Boxes {
  const old = before[id];
  if (!old || !within(wanted)) return before;
  const hit = Object.keys(before).filter(
    (other) => other !== id && overlaps(wanted, before[other]),
  );
  const next = { ...before, [id]: wanted };
  const clear = (cell: string, box: Box) =>
    within(box) &&
    Object.entries(next).every(([other, taken]) => other === cell || !overlaps(box, taken));
  if (hit.length === 1) {
    const [other] = hit;
    const box = { ...before[other], x: old.x, y: old.y };
    if (clear(other, box)) return { ...next, [other]: box };
  }
  const area = (cell: string) => before[cell].width * before[cell].height;
  const taken = Object.entries(next).flatMap(([other, box]) => (hit.includes(other) ? [] : [box]));
  // The largest first, since a small one still fits in what is left.
  for (const other of hit.toSorted((a, b) => area(b) - area(a))) {
    const free = vacant(before[other], taken);
    if (!free) return before;
    next[other] = free;
    taken.push(free);
  }
  return next;
}

/** Trades the places and sizes of two cells. */
export const swapped = (before: Boxes, a: string, b: string): Boxes => ({
  ...before,
  [a]: before[b],
  [b]: before[a],
});

/**
 * Drops a cell at `wanted`. On a full stage, where nothing can move away, it trades places with
 * the cell under its middle.
 */
export function drop(before: Boxes, id: string, wanted: Box): Boxes {
  const next = put(before, id, wanted);
  if (next !== before) return next;
  const middle = { x: wanted.x + wanted.width / 2, y: wanted.y + wanted.height / 2 };
  const under = Object.keys(before).find((other) => {
    const box = before[other];
    return (
      middle.x >= box.x &&
      middle.x < box.x + box.width &&
      middle.y >= box.y &&
      middle.y < box.y + box.height
    );
  });
  return under === undefined || under === id ? before : swapped(before, id, under);
}

/** Moves a cell one way by the shortest distance that changes the stage, as an arrow key does. */
export function nudged(before: Boxes, id: string, dx: number, dy: number): Boxes {
  const from = before[id];
  for (let step = 1; step < GRID; step++) {
    const wanted = moved(from, dx * step, dy * step);
    if (wanted.x === from.x && wanted.y === from.y) return before;
    const next = drop(before, id, wanted);
    if (next !== before) return next;
  }
  return before;
}

/** A free place for a new cell, the largest of `sizes` that fits. */
export function newBox(before: Boxes, sizes: { width: number; height: number }[]): Box | undefined {
  for (const size of sizes) {
    const free = vacant({ x: 0, y: 0, ...size }, Object.values(before));
    if (free) return free;
  }
  return undefined;
}

export const VIDEO_SIZES = [24, 16, 12, 8].map((side) => ({ width: side, height: side }));
export const CHAT_SIZES = [48, 24, 16].map((height) => ({ width: 12, height }));
