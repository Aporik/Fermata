import type { ItemId } from "../desktop/bindings";

/** One item of the Shorts feed. */
export interface Short {
  item: ItemId;
  title: string;
  /** Stands in for a Short that does not play. */
  image: string | undefined;
}

/** The list the feed was last opened from, in the order it showed. */
let opened: Short[] = [];

/** Goes through `list` in the feed that opens next. */
export function openFeed(list: Short[]) {
  opened = list;
}

/** The list `item` was opened from. `undefined` after a restart, or once another one opened. */
export function openedWith(item: ItemId): Short[] | undefined {
  return opened.some((short) => short.item === item) ? opened : undefined;
}

/** The feed starts at `first` even where the list lacks it. */
export function startingAt(first: Short, list: Short[]): Short[] {
  return list.some((short) => short.item === first.item) ? list : [first, ...list];
}
