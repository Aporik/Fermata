const SLIDE_MS = 260;

/**
 * Slides the highlight of the playing entry over from the one that played before. Each entry draws
 * its own on the `::before` of its `[data-highlight]`, so nothing has to follow the layout later.
 */
export function slideHighlight(list: Element, before: string, now: string) {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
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
    {
      duration: SLIDE_MS,
      easing: "cubic-bezier(0.3, 0.7, 0.2, 1)",
      pseudoElement: "::before",
    },
  );
}
