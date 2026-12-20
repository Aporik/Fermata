import type {
  ChannelItemView,
  ItemId,
  LibraryItem,
  PlaylistDetail,
  PlaylistItemEntry,
} from "../../desktop/bindings";
import type { Context, Entry, Play } from "./playlist";

/** Saved media plays first. An unsaved YouTube item plays online. */
export function libraryPlay(item: LibraryItem): Play | null {
  if (item.media === "saved") return { item: item.id, online: false };
  if (item.media === "metadataOnly" && item.source?.provider === "youtube")
    return { item: item.id, online: true };
  return null;
}

/** Where a link to the item leads: Watch where it plays, else its channel. */
export function libraryHref(item: LibraryItem): string {
  const play = libraryPlay(item);
  return play ? playHref(play) : `#channel/${item.channel}`;
}

export function playHref(play: Play): string {
  return `#play/${play.item}${play.online ? "/online" : ""}`;
}

function libraryEntry(item: LibraryItem, image: string | undefined): Entry {
  return { play: libraryPlay(item), title: item.title, channel: item.channelName, image };
}

type Image<T> = (item: T) => string | undefined;

/** The video results of a search in the order shown. */
export function searchContext(query: string, items: LibraryItem[], image: Image<LibraryItem>) {
  const entries = items.map((item) => libraryEntry(item, image(item)));
  return { kind: "search", name: query || "검색", entries } satisfies Context;
}

/** A collection in the person's order. An item the Archive no longer holds cannot play. */
export function collectionContext(
  collection: { name: string; items: ItemId[] },
  known: Map<ItemId, LibraryItem>,
  image: Image<LibraryItem>,
) {
  const entries = collection.items.map((id): Entry => {
    const item = known.get(id);
    return item
      ? libraryEntry(item, image(item))
      : { play: null, title: "아카이브에 없는 항목", channel: null };
  });
  return { kind: "collection", name: collection.name, entries } satisfies Context;
}

/** A followed playlist's current entries in order, repeats included and removed ones left out. */
export function playlistContext(detail: PlaylistDetail, image: Image<LibraryItem>) {
  const entries = detail.entries.map((entry): Entry => ({
    play: playlistPlay(entry),
    title: entryTitle(entry),
    channel: uploaderOf(entry),
    image: entry.item ? image(entry.item) : undefined,
  }));
  return { kind: "playlist", name: detail.playlist.name, entries } satisfies Context;
}

/** A channel's items in the grid's order. */
export function channelContext(
  name: string,
  items: ChannelItemView[],
  capturing: (item: ItemId) => boolean,
  image: Image<ChannelItemView>,
) {
  const entries = items.map((item): Entry => ({
    play: channelPlay(item, capturing(item.id)),
    title: item.title,
    // The list names the channel once.
    channel: null,
    image: image(item),
  }));
  return { kind: "channel", name, entries } satisfies Context;
}

/** A playlist entry's title as its list shows it. */
export function entryTitle(entry: PlaylistItemEntry) {
  const unavailable = entry.availability === "unavailable";
  return entry.title ?? entry.item?.title ?? (unavailable ? "볼 수 없는 영상" : entry.video);
}

export function uploaderOf(entry: Pick<PlaylistItemEntry, "item" | "uploaderName" | "uploader">) {
  return entry.item?.channelName ?? entry.uploaderName ?? entry.uploader;
}

/** A playlist entry the publisher made unavailable cannot play, even when the item could. */
function playlistPlay(entry: PlaylistItemEntry): Play | null {
  return entry.availability === "unavailable" || !entry.item ? null : libraryPlay(entry.item);
}

/**
 * A channel's item plays its media where the file is there. Without media a YouTube video plays
 * online, but not a stream that airs or records, which has nothing to play yet.
 */
export function channelPlay(item: ChannelItemView, capturing: boolean): Play | null {
  if (item.hasMedia) return item.missingMedia ? null : { item: item.id, online: false };
  if (item.source?.provider !== "youtube" || item.airing || capturing) return null;
  return { item: item.id, online: true };
}
