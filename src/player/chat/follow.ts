import { createSignal, flush, onSettled } from "solid-js";

/** Closer to the end than this counts as following. */
const AT_END_PX = 24;
/** Asks for older chat once the person scrolls this close to the top. */
const TOP_PX = 400;
/** The panel's tabs float over this much of the top. */
const COVERED_PX = 49;

/** The message at the top of the view while the person reads back, and how far down it starts. */
export interface Reading {
  id: string;
  top: number;
}

export type Follow = ReturnType<typeof createFollow>;

/**
 * Keeps a chat at its end while it follows, and what the person reads in place while they are
 * scrolled back, through rows that come, go or grow, a resize, and a while out of sight.
 */
export function createFollow(options: {
  /** The person nears the oldest message held. */
  onTop: () => void;
  /** What is in sight may have changed, or the chat came or went out of sight. */
  onView: () => void;
}) {
  const [following, setFollowing] = createSignal(true);
  // The same, for the reads and writes outside rendering.
  let follows = true;
  let reading: Reading | undefined;
  let scroller: HTMLElement | undefined;

  function set(value: boolean) {
    follows = value;
    if (value) reading = undefined;
    setFollowing(value);
  }

  const rows = () => scroller?.querySelectorAll<HTMLElement>("[data-message]") ?? [];

  /** How far below the top of the view `row` starts. */
  function topOf(row: HTMLElement, view: HTMLElement) {
    return row.getBoundingClientRect().top - view.getBoundingClientRect().top;
  }

  /** The first of `rows` that passes. They lie in order, so halving measures only a few. */
  function first(rows: ArrayLike<HTMLElement>, passes: (row: HTMLElement) => boolean) {
    let low = 0;
    let high = rows.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (passes(rows[middle])) high = middle;
      else low = middle + 1;
    }
    return low;
  }

  function firstInSight(rows: ArrayLike<HTMLElement>, view: HTMLElement) {
    return first(rows, (row) => topOf(row, view) + row.offsetHeight > COVERED_PX);
  }

  function read() {
    if (follows || !scroller?.clientHeight) return;
    const all = rows();
    const row = all[firstInSight(all, scroller)];
    if (row?.dataset.message) reading = { id: row.dataset.message, top: topOf(row, scroller) };
  }

  /** Puts the view where it belongs. Out of sight nothing can be measured. */
  function settle() {
    options.onView();
    if (!scroller?.clientHeight) return;
    if (follows) {
      scroller.scrollTop = scroller.scrollHeight;
      return;
    }
    const row =
      reading && scroller.querySelector<HTMLElement>(`[data-message="${CSS.escape(reading.id)}"]`);
    const moved = reading && row ? topOf(row, scroller) - reading.top : 0;
    if (moved) scroller.scrollTop += moved;
  }

  onSettled(() => {
    if (!scroller) return;
    const resized = new ResizeObserver(settle);
    resized.observe(scroller);
    return () => resized.disconnect();
  });

  return {
    following,
    /** The same, outside rendering. */
    follows: () => follows,
    set,
    attach: (element: HTMLElement) => {
      scroller = element;
    },
    settle,
    /** Runs `change`, which adds, drops or grows rows, without moving what the person reads. */
    keep(change: () => void) {
      read();
      change();
      flush();
      settle();
    },
    reading: () => reading,
    /** The rows in sight, `from` up to but not including `to`, or nothing while it is hidden. */
    sight() {
      const view = scroller;
      if (!view?.clientHeight) return undefined;
      const all = rows();
      const from = firstInSight(all, view);
      const to = first(all, (row) => topOf(row, view) >= view.clientHeight);
      return from < to ? { from, to } : undefined;
    },
    /** Stops where the person was reading in the chat this one takes over from. */
    hold(found: Reading) {
      set(false);
      reading = found;
      settle();
    },
    look: () => {
      options.onView();
      if (!scroller?.clientHeight) return;
      const atEnd = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < AT_END_PX;
      if (atEnd !== follows) set(atEnd);
      read();
      if (!atEnd && scroller.scrollTop < TOP_PX) options.onTop();
    },
  };
}
