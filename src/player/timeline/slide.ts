import { motion } from "../../ui/motion";
import { sameEntries, type Entry } from "./timeline";

const FLASH_MS = 1400;
const ENTER_SHIFT = -6;
/** Marks a slide, which the next one takes over. */
const SLIDE = "slide";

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

/** Where each row of `list` is drawn, also while it still slides. */
export function rowTops(list: Element): number[] {
  const top = list.getBoundingClientRect().top;
  return [...list.children].map((row) => row.getBoundingClientRect().top - top);
}

/**
 * Slides the rows of `list` from where an edit found them to where it put them. A new row fades in,
 * and a new song also lights up for a moment. Each entry draws one row.
 */
export function slideRows(
  list: Element,
  before: { entries: Entry[]; tops: number[] },
  entries: Entry[],
) {
  const timing = motion("--dur-slow", "--ease-move");
  const entering = motion("--dur-slow", "--ease-out");
  const flash = motion(FLASH_MS, "ease-out");
  if (!timing || !entering || !flash) return;
  const rows = [...list.children];
  for (const row of rows)
    for (const animation of row.getAnimations()) if (animation.id === SLIDE) animation.cancel();
  const tops = rowTops(list);
  const known = sameEntries(before.entries, entries);
  for (const [index, row] of rows.entries()) {
    const from = before.tops[known[index] ?? -1];
    const added = from === undefined;
    const by = added ? ENTER_SHIFT : from - (tops[index] ?? from);
    if (Math.abs(by) >= 1)
      row.animate(
        { transform: [`translateY(${by}px)`, "none"] },
        { ...(added ? entering : timing), id: SLIDE },
      );
    if (!added) continue;
    row.animate({ opacity: [0, 1] }, entering);
    if (entries[index]?.kind !== "song") continue;
    row.animate(
      [
        { backgroundColor: "var(--press)" },
        { backgroundColor: "var(--press)", offset: 0.35 },
        { backgroundColor: "transparent" },
      ],
      flash,
    );
  }
}
