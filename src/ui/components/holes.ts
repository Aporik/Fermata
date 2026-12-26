/** A stretch of a bar, in the bar's units. */
export interface Hole {
  start: number;
  end: number;
}

/** The narrowest a hole is drawn, so a short one on a long bar still shows. */
const HOLE_PX = 6;

/** Where `hole` is drawn on a bar from `min` to `max`: around its middle, at least `HOLE_PX` wide. */
export function drawnHole(hole: Hole, min: number, max: number) {
  const percent = (value: number) => ((value - min) / (max - min)) * 100;
  const middle = percent((hole.start + hole.end) / 2);
  const half = `max(${percent(hole.end) - middle}%, ${HOLE_PX / 2}px)`;
  return { from: `calc(${middle}% - ${half})`, to: `calc(${middle}% + ${half})` };
}

/** Whether `x` pixels into a bar `width` pixels wide falls on a hole as `drawnHole` draws it. */
export function onHole(holes: readonly Hole[], x: number, width: number, min: number, max: number) {
  const pixels = (value: number) => ((value - min) / (max - min)) * width;
  return holes.some((hole) => {
    const middle = pixels((hole.start + hole.end) / 2);
    return Math.abs(x - middle) < Math.max(pixels(hole.end) - middle, HOLE_PX / 2);
  });
}
