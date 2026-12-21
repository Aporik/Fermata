import { createSignal, flush, onSettled } from "solid-js";
import { glidesUp, shiftScroll, stopGlide } from "../../ui/smooth-wheel";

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

/** New rows of a followed chat take this long to slide up. */
const SLIDE_MS = 180;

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
      // The wheel's first frames are still within `AT_END_PX`.
      if (!glidesUp(scroller)) scroller.scrollTop = scroller.scrollHeight;
      return;
    }
    const row =
      reading && scroller.querySelector<HTMLElement>(`[data-message="${CSS.escape(reading.id)}"]`);
    const moved = reading && row ? topOf(row, scroller) - reading.top : 0;
    if (moved) shiftScroll(scroller, moved);
  }

  let sliding: Animation | undefined;

  /**
   * Slides `list` up by the rows that came after the message `last`, from where it is now. More
   * than a view of them is a jump, which shows at once.
   */
  function arrive(list: HTMLElement, last: string | undefined) {
    const view = scroller;
    if (!view?.clientHeight || last === undefined) return;
    const all = rows();
    const end = all[all.length - 1];
    const before = [...all].findLast((row) => row.dataset.message === last);
    if (!before || before === end) return;
    const left =
      sliding?.playState === "running" ? new DOMMatrix(getComputedStyle(list).transform).m42 : 0;
    sliding?.cancel();
    const added = end.getBoundingClientRect().bottom - before.getBoundingClientRect().bottom;
    // Rows that still fit in the view moved nothing.
    const by = left + Math.min(added, view.scrollHeight - view.clientHeight);
    if (by <= 0 || by > view.clientHeight || matchMedia("(prefers-reduced-motion: reduce)").matches)
      return;
    sliding = list.animate(
      { transform: [`translateY(${by}px)`, "none"] },
      { duration: SLIDE_MS, easing: "ease-out" },
    );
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
    set(value: boolean) {
      // The person asked for the end, which outweighs where the wheel was going.
      if (value && scroller) stopGlide(scroller);
      set(value);
    },
    attach: (element: HTMLElement) => {
      scroller = element;
    },
    settle,
    arrive,
    /** Runs `change`, which adds, drops or grows rows, without moving what the person reads. */
    keep(change: () => void) {
      read();
      change();
      flush();
      settle();
    },
    reading: () => reading,
    /** The rows in sight, `from` up to but not including `to`. `undefined` while hidden. */
    sight() {
      const view = scroller;
      if (!view?.clientHeight) return undefined;
      const all = rows();
      const from = firstInSight(all, view);
      const to = first(all, (row) => topOf(row, view) >= view.clientHeight);
      return { from, to: Math.max(from, to) };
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
