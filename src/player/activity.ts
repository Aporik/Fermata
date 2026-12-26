import type { Hole } from "../ui/components/holes";

/** ViewBox width of the activity curve. */
export const ACTIVITY_WIDTH = 1000;
/** Minimum half-width of a gap cutout in viewBox units, matching the drawn dot gap. */
const GAP_MIN_HALF = 5.5;
/** Horizontal margin in viewBox units over which each run tapers smoothly down to the baseline. */
const EDGE_TAPER = 18;
/** Minimum width in viewBox units for a playable run to draw its own curve. */
const MIN_RUN = 4;

/** The counts of each part of a bar against the highest, or `undefined` where all are 0. */
export function shares(counts: readonly number[]): number[] | undefined {
  const most = Math.max(...counts, 0);
  return most > 0 ? counts.map((count) => count / most) : undefined;
}

/**
 * Closed smooth curves through `parts` (each from 0 to 1) in a box `ACTIVITY_WIDTH` wide and 1
 * high. Each playable run outside `holes` rises smoothly from the baseline (`y = 1`) at its start
 * and settles back onto the baseline at its end, with Fritsch-Carlson monotone tangents so no curve
 * leaves the box.
 */
export function activityPath(
  parts: readonly number[],
  holes: readonly Hole[] = [],
  duration = parts.length,
): string {
  if (parts.length === 0 || duration <= 0) return "";

  const cutouts: { from: number; to: number }[] = [];
  for (const hole of holes) {
    const mid = ((hole.start + hole.end) / 2 / duration) * ACTIVITY_WIDTH;
    const half = Math.max(((hole.end - hole.start) / 2 / duration) * ACTIVITY_WIDTH, GAP_MIN_HALF);
    const from = Math.max(0, mid - half);
    const to = Math.min(ACTIVITY_WIDTH, mid + half);
    if (from < to) cutouts.push({ from, to });
  }
  cutouts.sort((a, b) => a.from - b.from);

  const runs: { start: number; end: number }[] = [];
  let cursor = 0;
  for (const cutout of cutouts) {
    if (cutout.from > cursor + MIN_RUN) runs.push({ start: cursor, end: cutout.from });
    cursor = Math.max(cursor, cutout.to);
  }
  if (ACTIVITY_WIDTH > cursor + MIN_RUN) runs.push({ start: cursor, end: ACTIVITY_WIDTH });

  return runs.map((run) => runPath(parts, run.start, run.end)).join(" ");
}

function runPath(parts: readonly number[], start: number, end: number): string {
  const edge = Math.min(EDGE_TAPER, (end - start) * 0.22);
  const interior: { x: number; y: number }[] = [];
  for (const [index, part] of parts.entries()) {
    const x = ((index + 0.5) / parts.length) * ACTIVITY_WIDTH;
    if (x > start + edge && x < end - edge) interior.push({ x, y: 1 - clamp01(part) });
  }
  if (interior.length === 0) {
    const mid = (start + end) / 2;
    const index = Math.min(
      parts.length - 1,
      Math.max(0, Math.floor((mid / ACTIVITY_WIDTH) * parts.length)),
    );
    interior.push({ x: mid, y: 1 - clamp01(parts[index]) });
  }

  const points = [{ x: start, y: 1 }, ...interior, { x: end, y: 1 }];
  const slopes = points
    .slice(1)
    .map((to, index) => (to.y - points[index].y) / (to.x - points[index].x));
  const tangents = points.map((_, index) => {
    if (index === 0 || index === points.length - 1) return 0;
    const before = slopes[index - 1];
    const after = slopes[index];
    return before * after <= 0 ? 0 : (before + after) / 2;
  });
  for (const [index, slope] of slopes.entries()) {
    if (slope === 0) {
      tangents[index] = tangents[index + 1] = 0;
      continue;
    }
    const steep = Math.hypot(tangents[index] / slope, tangents[index + 1] / slope);
    if (steep > 3) {
      tangents[index] *= 3 / steep;
      tangents[index + 1] *= 3 / steep;
    }
  }
  const at = (x: number, y: number) => `${round(x)},${round(y)}`;
  const curves = points.slice(1).map((to, index) => {
    const from = points[index];
    const third = (to.x - from.x) / 3;
    const leave = at(from.x + third, from.y + tangents[index] * third);
    const arrive = at(to.x - third, to.y - tangents[index + 1] * third);
    return `C${leave} ${arrive} ${at(to.x, to.y)}`;
  });
  return `M${at(points[0].x, points[0].y)}${curves.join("")}Z`;
}

const clamp01 = (value: number) => Math.min(Math.max(value, 0), 1);
const round = (value: number) => Math.round(value * 1000) / 1000;
