/**
 * For text or a badge that lies above the link covering its card or row, so that its tooltip opens.
 * A click on it goes to that link, with the keys held for it.
 */
export function followLink(event: MouseEvent & { currentTarget: HTMLElement }) {
  const above = event.currentTarget;
  const below = document
    .elementsFromPoint(event.clientX, event.clientY)
    .find((element) => !above.contains(element));
  const link = below?.closest("a, button");
  if (!link || link.contains(above)) return;
  event.stopPropagation();
  link.dispatchEvent(new MouseEvent("click", event));
}

/** Whether a click follows the link in this window, which a modifier or another button does not. */
export function followsHere(event: MouseEvent): boolean {
  return (
    !event.defaultPrevented &&
    event.button === 0 &&
    !event.ctrlKey &&
    !event.metaKey &&
    !event.shiftKey &&
    !event.altKey
  );
}
