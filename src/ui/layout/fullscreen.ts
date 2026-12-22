import { onCleanup, useContext } from "solid-js";
import { WindowFrame } from "./window-frame";

/** Takes an element to fullscreen and back, behind a fade to black where the window has one. */
export function createFullscreenToggle() {
  const frame = useContext(WindowFrame);
  let changing = false;
  let gone = false;
  onCleanup(() => {
    gone = true;
  });
  return async (element: HTMLElement) => {
    if (changing) return;
    changing = true;
    const leaves = document.fullscreenElement !== null;
    try {
      await frame?.coverScreen().catch(() => undefined);
      // Escape or another page can come first while the screen fades.
      if (!leaves && !gone) await element.requestFullscreen();
      else if (leaves && document.fullscreenElement) await document.exitFullscreen();
    } catch {
      // The browser refused, and the page stays as it is.
    } finally {
      changing = false;
    }
  };
}
