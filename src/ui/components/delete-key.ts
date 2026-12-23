import { isPlainKey } from "../layout/grid-keys";

const TYPED_IN = "input:not([type='range']), textarea, [contenteditable]";

/**
 * Whether a key asks to delete what `viewer` shows. A field keeps the key, and so does a menu or a
 * question over the viewer. Held, the key counts once.
 */
export function pressesDelete(event: KeyboardEvent, viewer: Element) {
  if (event.key !== "Delete" || event.repeat || event.defaultPrevented) return false;
  if (!isPlainKey(event) || !(event.target instanceof Element)) return false;
  return event.target.closest("[popover]") === viewer && !event.target.closest(TYPED_IN);
}
