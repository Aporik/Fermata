/** Milliseconds until the distance left shrinks to 1/e, so one notch settles in about 250. */
const EASE = 70;
/** Pixels in a line, for a wheel that counts lines. */
const LINE = 40;

/** One element on its way to where the wheel sent it. */
interface Glide {
  at: number;
  target: number;
  /** What the element last took, to notice when something else moves it. */
  set: number;
  time: number;
}

const glides = new Map<HTMLElement, Glide>();

/** A mouse wheel turns in whole notches. A touchpad's fine steps are smooth already. */
export function isNotch(event: WheelEvent) {
  const raw = "wheelDeltaY" in event ? Number(event.wheelDeltaY) : 0;
  return event.deltaMode === WheelEvent.DOM_DELTA_LINE || (raw !== 0 && raw % 120 === 0);
}

const lowest = (element: HTMLElement) => element.scrollHeight - element.clientHeight;

/** What the wheel moves: the nearest element around `start` that can still go that way. */
function scrollerAt(start: EventTarget | null, delta: number) {
  if (!(start instanceof Element) || start.closest("textarea, select")) return undefined;
  for (let element: Element | null = start; element; element = element.parentElement) {
    if (!(element instanceof HTMLElement)) continue;
    const style = getComputedStyle(element);
    if (/auto|scroll/.test(style.overflowY) && lowest(element) > 0) {
      // Snapping eases by itself.
      if (style.scrollSnapType !== "none") return undefined;
      const at = glides.get(element)?.target ?? element.scrollTop;
      if (delta < 0 ? at > 0.5 : at < lowest(element) - 0.5) return element;
    }
    // What lies over the page does not scroll the page below it.
    if (style.position === "fixed") return undefined;
  }
  return undefined;
}

/**
 * Ends the glide of `element`. While one runs, the browser's scroll anchoring is off, since a
 * glide cannot tell it from someone else's scrolling.
 */
export function stopGlide(element: HTMLElement) {
  if (glides.delete(element)) element.style.overflowAnchor = "";
}

function step(element: HTMLElement, glide: Glide, now: number) {
  if (glides.get(element) !== glide) return;
  // The scrollbar, a key or code took over.
  if (Math.abs(element.scrollTop - glide.set) > 1.5) {
    stopGlide(element);
    return;
  }
  const passed = Math.max(0, Math.min(64, now - glide.time));
  glide.time = now;
  glide.target = Math.max(0, Math.min(lowest(element), glide.target));
  glide.at += (glide.target - glide.at) * (1 - Math.exp(-passed / EASE));
  if (Math.abs(glide.target - glide.at) < 0.5) glide.at = glide.target;
  element.scrollTop = glide.at;
  glide.set = element.scrollTop;
  if (glide.at === glide.target) stopGlide(element);
  else requestAnimationFrame((time) => step(element, glide, time));
}

/**
 * Eases the mouse wheel as OshiArchive does, where WebView2 moves in short jerks. Touchpads, Ctrl,
 * Shift, text inputs and reduced motion keep the browser's own scrolling.
 */
export function smoothWheel() {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  window.addEventListener(
    "wheel",
    (event) => {
      if (event.defaultPrevented || event.ctrlKey || event.shiftKey || reduced.matches) return;
      if (Math.abs(event.deltaX) > Math.abs(event.deltaY) || !isNotch(event)) return;
      const delta =
        event.deltaMode === WheelEvent.DOM_DELTA_LINE ? event.deltaY * LINE : event.deltaY;
      const element = scrollerAt(event.target, delta);
      if (!element) return;
      event.preventDefault();
      let glide = glides.get(element);
      if (!glide) {
        const at = element.scrollTop;
        const started: Glide = { at, target: at, set: at, time: performance.now() };
        glide = started;
        glides.set(element, started);
        element.style.overflowAnchor = "none";
        requestAnimationFrame((time) => step(element, started, time));
      }
      glide.target = Math.max(0, Math.min(lowest(element), glide.target + delta));
    },
    { passive: false },
  );
}

/** Moves `element` by `delta` for content that grew or shrank above, and lets a glide go on. */
export function shiftScroll(element: HTMLElement, delta: number) {
  element.scrollTop += delta;
  const glide = glides.get(element);
  if (!glide) return;
  glide.at += delta;
  glide.target += delta;
  glide.set = element.scrollTop;
}

/** The wheel is moving `element`. */
export const isGliding = (element: HTMLElement) => glides.has(element);

/** The wheel is taking `element` up. */
export function glidesUp(element: HTMLElement) {
  const glide = glides.get(element);
  return glide !== undefined && glide.target < glide.at;
}
