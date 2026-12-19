import type { LibraryItem, Performance } from "../desktop/bindings";

/** The song page of the song `key`. */
export function songHref(key: string) {
  return `#songs/${encodeURIComponent(key)}`;
}

/** A song line's times and where it plays, as song pages and song search carry them. */
type Placed = Pick<Performance, "start" | "remote" | "play">;

/** Where a line is sung in what it plays: the online video's seconds online, else the item's clock. */
export function lineTime(line: Placed) {
  return line.play === "online" ? line.remote : line.start;
}

/**
 * Where Watch opens a line's stream: at the line where it plays, else where saved media was left,
 * else the online video from its start.
 */
export function watchHref(item: LibraryItem, line: Placed | undefined) {
  const at = line ? lineTime(line) : null;
  if (line?.play && at !== null)
    return `#play/${item.id}${line.play === "online" ? "/online" : ""}@${at}`;
  if (item.media === "saved") return `#play/${item.id}`;
  return item.source?.provider === "youtube" ? `#play/${item.id}/online` : undefined;
}
