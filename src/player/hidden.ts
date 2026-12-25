import { onCleanup } from "solid-js";

/** What the tray sends the page when closing the window hides it. Minimizing sends nothing. */
const HIDDEN = "fermata-hidden";
/** What the tray sends the page when the window shows again. */
const SHOWN = "fermata-shown";

let closed = false;
window.addEventListener(HIDDEN, () => (closed = true));
window.addEventListener(SHOWN, () => (closed = false));

/** Whether the window is closed to the tray, where nothing starts playing on its own. */
export const closedToTray = () => closed;

/** Calls `pause` whenever closing the window hides it, until the calling owner goes. */
export function pauseWhenHidden(pause: () => void) {
  window.addEventListener(HIDDEN, pause);
  onCleanup(() => window.removeEventListener(HIDDEN, pause));
}
