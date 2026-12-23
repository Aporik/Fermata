const MODIFIERS = new Set(["Alt", "AltGraph", "CapsLock", "Control", "Meta", "Shift"]);

/**
 * Keeps `data-keyboard` on the root from when a key moves the focus until the next press. Only then
 * does `global.css` show the focus mark. The browser alone would also show it when a press opens a
 * popup, which takes the focus by script, and on any key after a press, even Alt or a shortcut.
 */
export function markKeyboardFocus() {
  const root = document.documentElement;
  let keyed = false;
  addEventListener(
    "pointerdown",
    () => {
      keyed = false;
      delete root.dataset.keyboard;
    },
    true,
  );
  addEventListener(
    "keydown",
    (event) => {
      if (!MODIFIERS.has(event.key)) keyed = true;
    },
    true,
  );
  addEventListener("focusin", () => {
    if (keyed) root.dataset.keyboard = "";
  });
  // Coming back to the window gives the focus back too, which no key did. Out of a frame, whose
  // keys and presses stay in it, only a key leads.
  addEventListener("blur", () => {
    keyed = document.activeElement instanceof HTMLIFrameElement;
  });
}

/** Hands the focus on to `element`. No key moved it there, so the focus mark stays shown or hidden. */
export function passFocus(element: HTMLElement) {
  const root = document.documentElement;
  const marked = "keyboard" in root.dataset;
  element.focus({ preventScroll: true });
  if (!marked) delete root.dataset.keyboard;
}
