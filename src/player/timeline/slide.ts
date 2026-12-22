import { motion } from "../../ui/motion";

/**
 * Slides the highlight of the playing entry over from the one that played before. Each entry draws
 * its own on the `::before` of its `[data-highlight]`, so nothing has to follow the layout later.
 */
export function slideHighlight(list: Element, before: string, now: string) {
  const timing = motion("--dur-slow", "--ease-move");
  if (!timing) return;
  const of = (entry: string) =>
    list.querySelector(`[data-entry="${CSS.escape(entry)}"] [data-highlight]`);
  const [from, to] = [of(before), of(now)];
  if (!from || !to) return;
  const [start, end] = [from.getBoundingClientRect(), to.getBoundingClientRect()];
  to.animate(
    {
      transform: [`translateY(${start.top - end.top}px)`, "none"],
      height: [`${start.height}px`, `${end.height}px`],
    },
    { ...timing, pseudoElement: "::before" },
  );
}
