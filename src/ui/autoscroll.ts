/**
 * Lets a middle click scroll over links too, which most cards and rows are. The browser would open
 * a link in a new window instead of scrolling. It checks for a link after the listeners ran, so the
 * link gives up its address until the press is handled.
 */
export function scrollOverLinks() {
  const pressed = (event: MouseEvent) =>
    event.button === 1 && event.target instanceof Element
      ? event.target.closest("a[href]")
      : undefined;
  document.addEventListener(
    "mousedown",
    (event) => {
      const link = pressed(event);
      const href = link?.getAttribute("href");
      if (!link || !href) return;
      link.removeAttribute("href");
      setTimeout(() => {
        if (!link.hasAttribute("href")) link.setAttribute("href", href);
      });
    },
    { capture: true },
  );
  // Where nothing scrolls, the press still ends in a click on the link.
  document.addEventListener("auxclick", (event) => {
    if (pressed(event)) event.preventDefault();
  });
}
