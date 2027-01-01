import { createSignal, onCleanup, untrack } from "solid-js";

/** What the tray sends the page when closing the window hides it. Minimizing sends nothing. */
const HIDDEN = "fermata-hidden";
/** What the tray sends the page when the window shows again. */
const SHOWN = "fermata-shown";

/** Whether the window is closed to the tray, where nothing starts playing on its own. */
const [inTray, setInTray] = createSignal(false);
export { inTray };
window.addEventListener(HIDDEN, () => setInTray(true));
window.addEventListener(SHOWN, () => setInTray(false));

/** The same, for a check at one moment, such as when a player starts. */
export const closedToTray = () => untrack(inTray);

/** Calls `pause` whenever closing the window hides it, until the calling owner goes. */
export function pauseWhenHidden(pause: () => void) {
  window.addEventListener(HIDDEN, pause);
  onCleanup(() => window.removeEventListener(HIDDEN, pause));
}
