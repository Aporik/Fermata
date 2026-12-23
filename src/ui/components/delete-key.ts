import { isPlainKey } from "../layout/grid-keys";
import { openPopups, TYPED_IN } from "./popups";

/**
 * Whether a key asks to delete what `viewer` shows. A field keeps the key, and so does a menu or a
 * question over the viewer. Held, the key counts once.
 */
export function pressesDelete(event: KeyboardEvent, viewer: Element) {
  if (event.key !== "Delete" || event.repeat || event.defaultPrevented) return false;
  const { target } = event;
  if (!isPlainKey(event) || !(target instanceof Element)) return false;
  // Without a focus, the key belongs to what is open.
  if (target === document.body) return openPopups().every((popup) => popup === viewer);
  return target.closest("[popover]") === viewer && !target.closest(TYPED_IN);
}
