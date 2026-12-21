/**
 * Lets a middle click scroll over links too. The browser opens a new window there instead, and
 * most cards and rows are links. It checks for a link after the listeners ran, so the link gives up
 * its address until the click is handled.
 */
export function scrollOverLinks() {
  document.addEventListener(
    "mousedown",
    (event) => {
      if (event.button !== 1 || !(event.target instanceof Element)) return;
      const link = event.target.closest("a[href]");
      const href = link?.getAttribute("href");
      if (!link || !href) return;
      link.removeAttribute("href");
      setTimeout(() => {
        if (!link.hasAttribute("href")) link.setAttribute("href", href);
      });
    },
    { capture: true },
  );
}
