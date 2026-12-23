import { createSignal } from "solid-js";
import { onArrived } from "../page-change";

/** Where each history entry's screen was scrolled to, until Fermata quits. */
const kept = new Map<string, number>();

/** Milliseconds to wait for content that makes the screen long enough again. */
const PATIENCE = 5000;

const entry = () => window.navigation.currentEntry?.key ?? "";

/** What else each history entry had, such as how much of a list was shown. */
const states = new Map<string, unknown>();

/** A signal that starts from what it held when the person left this history entry. */
export function createKept<T>(name: string, initial: T) {
  const key = `${entry()} ${name}`;
  // Only this function writes the key, so the value has the type it was kept with.
  const [value, setValue] = createSignal<T>(() => (states.get(key) as T | undefined) ?? initial);
  function keep(next: T) {
    states.set(key, next);
    setValue(() => next);
  }
  return [value, keep] as const;
}

let returning: number | undefined;
/** The history entry whose list finds its own place. */
let claimed: string | undefined;

/** Leaves the scrolling of this history entry to a list that finds its own place. */
export function claimScroll() {
  stopReturning();
  claimed = entry();
}

function stopReturning() {
  if (returning !== undefined) cancelAnimationFrame(returning);
  returning = undefined;
}

/**
 * Brings `scroller` back to where it was when the person returns to a history entry, and to the top
 * in a new one. Content may arrive later, so it follows the growing screen until the person acts.
 */
export function keepScroll(scroller: HTMLElement) {
  let shown = entry();

  function arrive() {
    stopReturning();
    shown = entry();
    // A list in a screen that stayed may have rendered before this.
    const taken = claimed === shown;
    claimed = undefined;
    if (taken) return;
    const wanted = kept.get(shown) ?? 0;
    const until = performance.now() + PATIENCE;
    const go = () => {
      returning = undefined;
      scroller.scrollTop = wanted;
      if (Math.abs(scroller.scrollTop - wanted) >= 1 && performance.now() < until)
        returning = requestAnimationFrame(go);
    };
    go();
  }
  const keep = () => {
    if (returning === undefined) kept.set(shown, scroller.scrollTop);
  };
  const acts = ["wheel", "pointerdown", "keydown"] as const;

  arrive();
  // Not at `hashchange`, when the page a person leaves may still show.
  const leave = onArrived(arrive);
  scroller.addEventListener("scroll", keep, { passive: true });
  for (const act of acts) window.addEventListener(act, stopReturning, { passive: true });
  return () => {
    stopReturning();
    leave();
    scroller.removeEventListener("scroll", keep);
    for (const act of acts) window.removeEventListener(act, stopReturning);
  };
}
