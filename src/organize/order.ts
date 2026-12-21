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

/**
 * The items as `sort` shows them. Ties keep the list's order. Items without a publication date go
 * last. One without an added time was there before the list kept them, so it counts as the oldest.
 */
export function ordered(
  { items, added }: Pick<CollectionDto, "items" | "added">,
  sort: Sort,
  known: Map<ItemId, LibraryItem>,
): ItemId[] {
  if (sort === "manual") return items;
  if (sort === "addedNewest" || sort === "addedOldest") {
    const times = new Map(items.map((item) => [item, Date.parse(added[item] ?? "") || 0]));
    const time = (item: ItemId) => times.get(item) ?? 0;
    return [...items].sort((a, b) =>
      sort === "addedNewest" ? time(b) - time(a) : time(a) - time(b),
    );
  }
  const dated = items.map((item) => {
    const published = known.get(item)?.published;
    return { item, time: published ? estimate(published) : undefined };
  });
  dated.sort((a, b) => {
    if (a.time === undefined || b.time === undefined)
      return Number(a.time === undefined) - Number(b.time === undefined);
    return sort === "newest" ? b.time - a.time : a.time - b.time;
  });
  return dated.map(({ item }) => item);
}

/** `items` with those in `order` in that order, among the places they already hold. */
export function arranged(items: ItemId[], order: ItemId[]): ItemId[] {
  const held = new Set(items);
  const moved = order.filter((item) => held.has(item));
  const moving = new Set(moved);
  let next = 0;
  return items.map((item) => (moving.has(item) ? moved[next++] : item));
}
