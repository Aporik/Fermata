interface Timing {
  duration: number;
  easing: string;
}

type Spring = "--spring-snap" | "--spring-move" | "--spring-pop";

/**
 * Timing for `element.animate`, which cannot read the tokens in `tokens.css` itself. `undefined`
 * when the person asked for reduced motion, and then nothing may move or fade.
 */
export function motion(spring: Spring): Timing | undefined;
export function motion(
  duration: "--dur-slow" | number,
  easing: "--ease-out" | "ease-out",
): Timing | undefined;
export function motion(
  time: Spring | "--dur-slow" | number,
  easing?: "--ease-out" | "ease-out",
): Timing | undefined {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return undefined;
  const tokens = getComputedStyle(document.documentElement);
  if (easing === undefined) {
    // A spring holds its time, then its curve.
    const [duration = "", ...curve] = tokens.getPropertyValue(String(time)).trim().split(/\s+/);
    return { duration: millis(duration), easing: curve.join(" ") };
  }
  return {
    duration: typeof time === "number" ? time : millis(tokens.getPropertyValue(time)),
    easing: easing === "ease-out" ? easing : tokens.getPropertyValue(easing).trim(),
  };
}

/** A build may shorten `260ms` to `.26s`. */
function millis(time: string) {
  const value = Number.parseFloat(time);
  return time.trim().endsWith("ms") ? value : value * 1000;
}
