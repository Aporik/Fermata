/**
 * Timing for `element.animate`, which cannot read the tokens in `tokens.css` itself. `undefined`
 * when the person asked for reduced motion, and then nothing may move or fade.
 */
export function motion(
  duration: "--dur-slow" | number,
  easing: "--ease-out" | "--ease-move" | "ease-out",
): { duration: number; easing: string } | undefined {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return undefined;
  const tokens = getComputedStyle(document.documentElement);
  return {
    duration: typeof duration === "number" ? duration : millis(tokens.getPropertyValue(duration)),
    easing: easing === "ease-out" ? easing : tokens.getPropertyValue(easing).trim(),
  };
}

/** A build may shorten `260ms` to `.26s`. */
function millis(time: string) {
  const value = Number.parseFloat(time);
  return time.trim().endsWith("ms") ? value : value * 1000;
}
