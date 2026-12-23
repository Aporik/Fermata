import { createEffect, createMemo, createSignal, flush, onSettled, untrack } from "solid-js";
import { windowOf, type Rows } from "./rows";

/** Rows to keep ready on each side of the view. */
const SPARE = 6;

/** Which rows are in the page: `from` up to but not including `to`, and the `held` ones. */
interface Shown {
  from: number;
  to: number;
  held: readonly number[];
}

/**
 * The rows of a long list near the view of its tab panel, since a row takes milliseconds to build.
 * The rows are all `height` tall and lie at `topOf` inside a list of `length`. The focused row and
 * a dragged one stay in the page wherever they are.
 */
export function createVirtualRows(options: {
  /** Names each row once, in their order. */
  keys: () => readonly number[];
  height: number;
  gap: number;
  /** How much of the view the floating tabs cover at its top, and the space left at its bottom. */
  covered: { top: number; bottom: number };
}) {
  const { height, gap, covered } = options;
  const pitch = height + gap;
  let list: HTMLElement | undefined;
  let found: HTMLElement | undefined;
  const [shown, setShown] = createSignal<Shown>(
    { from: 0, to: 0, held: [] },
    {
      equals: (a, b) => a.from === b.from && a.to === b.to && String(a.held) === String(b.held),
    },
  );
  const places = createMemo(() => new Map(options.keys().map((key, place) => [key, place])));
  /** The place of `key`, or 0 for a row on its way out. */
  const placeOf = (key: number) => places().get(key) ?? 0;
  const rows = createMemo(() => {
    const { from, to, held } = shown();
    const near = options.keys().slice(from, to);
    const far = held.filter((key) => places().has(key) && !near.includes(key));
    return far.length ? [...near, ...far].sort((a, b) => placeOf(a) - placeOf(b)) : near;
  });

  const size = (): Rows => ({ count: untrack(places).size, gap, height: () => height });
  /** What scrolls the list. Without a layout, as in a hidden panel, there is none. */
  function viewOf() {
    found ??= list?.closest<HTMLElement>('[role="tabpanel"]') ?? undefined;
    return found?.clientHeight ? found : undefined;
  }
  /** Where the list starts in the view. */
  const topIn = (view: HTMLElement) =>
    (list?.getBoundingClientRect().top ?? 0) - view.getBoundingClientRect().top;

  function update() {
    const view = viewOf();
    if (!list || !view) return;
    const { from, to } = windowOf(size(), topIn(view), view.clientHeight, SPARE);
    const keys = untrack(rows);
    const held = [...list.children].flatMap((row, index) =>
      row.contains(document.activeElement) || row.matches("[data-lifted]")
        ? (keys[index] ?? [])
        : [],
    );
    setShown({ from, to, held });
  }

  /** Updates without moving the view, which the browser takes to a focused row that it reorders. */
  function updateInPlace() {
    const view = viewOf();
    const at = view?.scrollTop;
    update();
    flush();
    if (view && at !== undefined && view.scrollTop !== at) view.scrollTop = at;
  }

  onSettled(() => {
    update();
    const scroller = found;
    if (!scroller) return;
    const resized = new ResizeObserver(updateInPlace);
    resized.observe(scroller);
    scroller.addEventListener("scroll", updateInPlace, { passive: true });
    return () => {
      resized.disconnect();
      scroller.removeEventListener("scroll", updateInPlace);
    };
  });
  createEffect(
    () => places().size,
    () => update(),
  );

  return {
    rows,
    placeOf,
    pitch,
    length: () => Math.max(0, places().size * pitch - gap),
    topOf: (key: number) => placeOf(key) * pitch,
    attach: (element: HTMLElement) => {
      list = element;
    },
    /** Scrolls until the row at `place` is in view, or in its middle, and renders what is there. */
    reveal(place: number, align: "nearest" | "center") {
      const view = viewOf();
      if (!view) return;
      const above = topIn(view) + place * pitch - covered.top;
      const room = view.clientHeight - covered.top - covered.bottom - height;
      if (align === "center") view.scrollTop += above - room / 2;
      else if (above < 0) view.scrollTop += above;
      else if (above > room) view.scrollTop += above - room;
      update();
    },
  };
}
