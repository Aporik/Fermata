import { onCleanup } from "solid-js";

/** What the tray sends the page when closing the window hides it. Minimizing sends nothing. */
const HIDDEN = "fermata-hidden";

/** Calls `pause` whenever closing the window hides it, until the calling owner goes. */
export function pauseWhenHidden(pause: () => void) {
  window.addEventListener(HIDDEN, pause);
  onCleanup(() => window.removeEventListener(HIDDEN, pause));
}
