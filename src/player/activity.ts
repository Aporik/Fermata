/** The counts of each part of a bar against the highest, or `undefined` where all are 0. */
export function shares(counts: readonly number[]): number[] | undefined {
  const most = Math.max(...counts, 0);
  return most > 0 ? counts.map((count) => count / most) : undefined;
}

/**
 * The area under a smooth curve through `parts`, each from 0 to 1, in a box `parts.length` wide
 * and 1 high. The curve is monotone between two parts (Fritsch-Carlson), so it never leaves the
 * box.
 */
export function activityPath(parts: readonly number[]): string {
  if (parts.length === 0) return "";
  const end = parts.length;
  const points = [
    { x: 0, y: 1 - parts[0] },
    ...parts.map((part, index) => ({ x: index + 0.5, y: 1 - part })),
    { x: end, y: 1 - parts[end - 1] },
  ];
  const slopes = points.slice(1).map((to, index) => {
    const from = points[index];
    return (to.y - from.y) / (to.x - from.x);
  });
  const tangents = points.map((_, index) => {
    const before = slopes[index - 1] ?? slopes[index];
    const after = slopes[index] ?? before;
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
  return `M${at(0, points[0].y)}${curves.join("")}V1H0Z`;
}

const round = (value: number) => Math.round(value * 1000) / 1000;
