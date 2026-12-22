import { isPlainKey } from "../ui/layout/grid-keys";

/** What the arrow keys go through: one control of each row. */
const ROW = "[data-row]";

/** The arrow keys, Home and End move between the rows of every section. */
export function moveRows(event: KeyboardEvent & { currentTarget: HTMLElement }) {
  const rows = [...event.currentTarget.querySelectorAll<HTMLElement>(ROW)];
  const from = rows.findIndex((row) => row === document.activeElement);
  if (from < 0 || !isPlainKey(event)) return;
  const to = { ArrowDown: from + 1, ArrowUp: from - 1, Home: 0, End: rows.length - 1 }[event.key];
  const next = to === undefined ? undefined : rows[to];
  if (!next) return;
  event.preventDefault();
  next.focus({ preventScroll: true });
  next.closest("li")?.scrollIntoView({ block: "nearest" });
}

/** The button at the end of a row, which stops or clears it. */
const END = "[data-end]";

const rowsIn = (parent: Element) => [...parent.querySelectorAll<HTMLElement>(ROW)];

/**
 * Hands the focus on when the row that has it leaves for another section or for good. It goes to
 * the row that took its place, so stopping one after another needs no way back, and to `list` once
 * no row is left.
 */
export function keepFocus(list: HTMLElement) {
  let last: { element: Element; row?: HTMLElement; section: Element; index: number; end: boolean };
  function note({ target }: FocusEvent) {
    const section = target instanceof Element ? target.closest("section") : null;
    if (!section || !(target instanceof Element)) return;
    const rows = rowsIn(section);
    const index = rows.findLastIndex(
      (row) =>
        row === target || row.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING,
    );
    last = { element: target, row: rows[index], section, index, end: !!target.closest(END) };
  }
  function heal() {
    if (!last || last.element.isConnected || document.activeElement !== document.body) return;
    const stays = last.section.isConnected;
    const rows = rowsIn(stays ? last.section : list);
    const row = last.row?.isConnected
      ? last.row
      : rows[stays ? Math.max(0, Math.min(last.index, rows.length - 1)) : 0];
    const end =
      stays && last.end && row?.closest("li")?.querySelector<HTMLElement>(`${END} button`);
    (end || row || list).focus({ preventScroll: true });
  }
  const observer = new MutationObserver(heal);
  observer.observe(list, { childList: true, subtree: true });
  list.addEventListener("focusin", note);
  return () => {
    observer.disconnect();
    list.removeEventListener("focusin", note);
  };
}
