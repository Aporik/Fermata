/** Where `key` leads from the card at `from`, or `undefined` when it leads nowhere. */
export function gridStep(key: string, from: number, columns: number, count: number) {
  const last = count - 1;
  const lastRow = Math.floor(last / columns);
  const to = {
    ArrowRight: from + 1,
    ArrowLeft: from - 1,
    // A shorter last row is reached at its end.
    ArrowDown: Math.floor(from / columns) < lastRow ? Math.min(from + columns, last) : undefined,
    ArrowUp: from - columns,
    Home: 0,
    End: last,
  }[key];
  return to === undefined || to < 0 || to > last ? undefined : to;
}

/** Alt with an arrow goes back or forward. */
export const isPlainKey = (event: KeyboardEvent) =>
  !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;

export const columnsOf = (list: HTMLElement) =>
  getComputedStyle(list).gridTemplateColumns.split(" ").length;

/** What the page around a list that renders only what is near its view works it with. */
export interface ListControls {
  /** Scrolls the item with this key into the view. */
  reveal: (key: string) => void;
  /** The `[data-card]` of the item with this key, while it is rendered. */
  cardOf: (key: string) => HTMLElement | undefined;
}
