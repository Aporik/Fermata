import { createEffect, createMemo, createSignal, flush, onSettled, untrack } from "solid-js";
import { shiftScroll } from "../smooth-wheel";
import { anchorOf, placesOf, windowOf, type Rows } from "./rows";

/** Rows to keep ready on each side of the view. */
const SPARE = 6;

/** Which rows are in the page: `from` up to but not including `to`, and the `held` ones. */
interface Shown<K> {
  from: number;
  to: number;
  held: readonly K[];
}

/**
 * The rows of a long list near the view of the tab panel or the `main` that scrolls it, since a row
 * takes milliseconds to build. The rows are all `height` tall and lie at `topOf` inside a list of
 * `length`. The focused row and a dragged one stay in the page wherever they are.
 */
export function createVirtualRows<K extends string | number>(options: {
  /** Names each row once, in their order. */
  keys: () => readonly K[];
  height: number;
  gap: number;
  /** How much of the view the floating tabs cover at its top, and the space left at its bottom. */
  covered?: { top: number; bottom: number };
  /**
   * Whether Tab stops at a row. With it, Tab goes through the list as if every row were in the page,
   * which keeps the rows that Tab may go to there too.
   */
  stops?: (key: K) => boolean;
}) {
  const { height, gap, covered = { top: 0, bottom: 0 }, stops } = options;
  const pitch = height + gap;
  let list: HTMLElement | undefined;
  let found: HTMLElement | undefined;
  /** The first row in view, where it was in it, and the places of all rows then. */
  let first: { place: number; top: number; places: ReadonlyMap<K, number> } | undefined;
  const [shown, setShown] = createSignal<Shown<K>>(
    { from: 0, to: 0, held: [] },
    {
      equals: (a, b) => a.from === b.from && a.to === b.to && String(a.held) === String(b.held),
    },
  );
  const places = createMemo(() => new Map(options.keys().map((key, place) => [key, place])));
  /** The place of `key`, or 0 for a row on its way out. */
  const placeOf = (key: K) => places().get(key) ?? 0;
  const rows = createMemo(() => {
    const { from, to, held } = shown();
    const keys = options.keys();
    const kept = held.flatMap((key) => places().get(key) ?? []);
    const stopsAt = stops && ((place: number) => stops(keys[place]));
    return placesOf({ from, to, count: keys.length }, kept, stopsAt).map((place) => keys[place]);
  });

  const size = (): Rows => ({ count: untrack(places).size, gap, height: () => height });
  /** What scrolls the list. Without a layout, as in a hidden panel, there is none. */
  function viewOf() {
    found ??= list?.closest<HTMLElement>('[role="tabpanel"], main') ?? undefined;
    return found?.clientHeight ? found : undefined;
  }
  /** Where the list starts in the view. */
  const topIn = (view: HTMLElement) =>
    (list?.getBoundingClientRect().top ?? 0) - view.getBoundingClientRect().top;

  function update() {
    const view = viewOf();
    if (!list || !view) return;
    const top = topIn(view);
    const { from, to } = windowOf(size(), top, view.clientHeight, SPARE);
    const place = Math.floor(-top / pitch);
    const now = untrack(places);
    first =
      place < 0 || place >= now.size ? undefined : { place, top: top + place * pitch, places: now };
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

  /** Keeps the rows in view where they are as others come or go. */
  function follow() {
    const view = viewOf();
    const anchor =
      view && first && anchorOf(first.places, untrack(places), first, view.clientHeight, pitch);
    if (view && anchor) shiftScroll(view, topIn(view) + anchor.place * pitch - anchor.top);
    update();
  }

  onSettled(() => {
    update();
    const scroller = found;
    if (!list || !scroller) return;
    const rows = list;
    const resized = new ResizeObserver(updateInPlace);
    resized.observe(scroller);
    scroller.addEventListener("scroll", updateInPlace, { passive: true });
    // Before another Tab, which may come before the scrolling that the focus started.
    rows.addEventListener("focusin", updateInPlace);
    return () => {
      resized.disconnect();
      scroller.removeEventListener("scroll", updateInPlace);
      rows.removeEventListener("focusin", updateInPlace);
    };
  });
  createEffect(
    () => places().size,
    (count, before) => (count === before ? update() : follow()),
  );

  return {
    rows,
    placeOf,
    pitch,
    length: () => Math.max(0, places().size * pitch - gap),
    topOf: (key: K) => placeOf(key) * pitch,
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
