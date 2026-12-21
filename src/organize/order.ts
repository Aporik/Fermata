import type { CollectionDto, ItemId, LibraryItem, Published } from "../desktop/bindings";

/** How one of the person's lists is ordered. `manual` is the order the list keeps. */
export type Sort = "manual" | "addedNewest" | "addedOldest" | "newest" | "oldest";

const DAY = 86400_000;
const lengths = {
  second: 1000,
  minute: 60_000,
  hour: 3600_000,
  day: DAY,
  week: 7 * DAY,
  month: 30 * DAY,
  year: 365 * DAY,
};

/**
 * The middle of what the date allows, in milliseconds. A rounded label such as `3 weeks ago` lands
 * on whole units, so videos that one read lists under the same label tie.
 */
function estimate(published: Published): number | undefined {
  if (published.precision === "exact") return Date.parse(published.at);
  if (published.precision === "day") return Date.parse(`${published.on}T12:00:00Z`);
  const { ago, unit, observed } = published;
  if (unit === "unknown") return undefined;
  const length = lengths[unit];
  return Math.round((Date.parse(observed) - (ago + 0.5) * length) / length) * length;
}

/** What an edit of a list's items changes. */
type Listed = Pick<CollectionDto, "items" | "added">;

/**
 * The items as `sort` shows them. Ties keep the list's order. Items without a publication date go
 * last. One without an added time was there before lists kept them, so it counts as the oldest.
 */
export function ordered(
  { items, added }: Listed,
  sort: Sort,
  known: Map<ItemId, LibraryItem>,
): ItemId[] {
  if (sort === "manual") return items;
  const byAdded = sort === "addedNewest" || sort === "addedOldest";
  const newest = sort === "addedNewest" || sort === "newest";
  const time = (item: ItemId) => {
    if (byAdded) return item in added ? Date.parse(added[item]) : 0;
    const published = known.get(item)?.published;
    return published ? estimate(published) : undefined;
  };
  const dated = items.map((item) => ({ item, time: time(item) }));
  dated.sort((a, b) => {
    if (a.time === undefined || b.time === undefined)
      return Number(a.time === undefined) - Number(b.time === undefined);
    return newest ? b.time - a.time : a.time - b.time;
  });
  return dated.map(({ item }) => item);
}

/** `list` with the `items` it lacks at the end, added at `now`. */
export function including({ items, added }: Listed, more: ItemId[], now: string): Listed {
  const held = new Set(items);
  const missing = [...new Set(more)].filter((item) => !held.has(item));
  return {
    items: [...items, ...missing],
    added: { ...added, ...Object.fromEntries(missing.map((item) => [item, now])) },
  };
}

/** `list` without the items in `leaving` and their times. */
export function excluding({ items, added }: Listed, leaving: ItemId[]): Listed {
  const gone = new Set(leaving);
  return {
    items: items.filter((item) => !gone.has(item)),
    added: Object.fromEntries(Object.entries(added).filter(([item]) => !gone.has(item))),
  };
}

/**
 * `list` with the `taken` items it lacks back where they were in `before`, each with the time it
 * had there, or none.
 */
export function restoring(list: Listed, before: Listed, taken: ItemId[]): Listed {
  const held = new Set(list.items);
  const back = new Set(taken.filter((item) => !held.has(item)));
  const items = [...list.items];
  const added = { ...list.added };
  for (const [index, item] of before.items.entries()) {
    if (!back.has(item)) continue;
    items.splice(Math.min(index, items.length), 0, item);
    if (item in before.added) added[item] = before.added[item];
  }
  return { items, added };
}

/** `items` with those in `order` in that order, among the places they already hold. */
export function arranged(items: ItemId[], order: ItemId[]): ItemId[] {
  const held = new Set(items);
  const moved = order.filter((item) => held.has(item));
  const moving = new Set(moved);
  let next = 0;
  return items.map((item) => (moving.has(item) ? moved[next++] : item));
}
