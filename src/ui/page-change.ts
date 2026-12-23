import skeleton from "./components/skeleton.module.css";

/** Milliseconds the page a person leaves may stay while the next one reads what it first shows. */
const HOLD_MS = 150;

/** Fires once the next page is in the document, which is later than `hashchange` when it fades. */
const ARRIVED = "fermata:arrived";

/** Calls `listener` whenever a page change has put the next page in the document. */
export function onArrived(listener: () => void) {
  window.addEventListener(ARRIVED, listener);
  return () => window.removeEventListener(ARRIVED, listener);
}

/**
 * Changes the page through `apply`, which must leave the document changed when it returns.
 *
 * With `fade`, the page a person leaves stays until the next one has read what it first shows, for
 * `HOLD_MS` at most, and the two then cross-fade. So no half-drawn page shows in between, and
 * nothing moves. Reduced motion and a full-screen player change at once.
 */
export function changePage(apply: () => void, fade: boolean) {
  const arrive = () => {
    apply();
    window.dispatchEvent(new Event(ARRIVED));
  };
  if (
    !fade ||
    document.visibilityState !== "visible" ||
    document.fullscreenElement ||
    matchMedia("(prefers-reduced-motion: reduce)").matches
  ) {
    arrive();
    return;
  }
  const transition = document.startViewTransition(() => {
    arrive();
    return read();
  });
  // The next change skips this one, which is no failure.
  transition.ready.catch(() => undefined);
  transition.finished.catch(() => undefined);
}

/** Settles when no skeleton stands in the page, or after `HOLD_MS`. */
function read() {
  const reading = () => document.querySelector(`main .${CSS.escape(skeleton.place)}`) !== null;
  if (!reading()) return Promise.resolve();
  return new Promise<void>((resolve) => {
    const done = () => {
      observer.disconnect();
      clearTimeout(timer);
      resolve();
    };
    const observer = new MutationObserver(() => {
      if (!reading()) done();
    });
    observer.observe(document.body, { childList: true, subtree: true });
    const timer = setTimeout(done, HOLD_MS);
  });
}
