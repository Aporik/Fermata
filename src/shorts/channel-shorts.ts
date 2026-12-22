import type { ChannelItemView, ItemId } from "../desktop/bindings";
import { channelPlay } from "../player/playlist/entries";
import type { Short } from "./feed";

/** The Shorts feed, at `item`. */
export const shortHref = (item: ItemId) => `#short/${item}`;

/** The Shorts among a channel's items that can play, in their order. */
export function channelShorts(
  items: ChannelItemView[],
  image: (item: ChannelItemView) => string | undefined,
): Short[] {
  return items
    .filter((item) => item.tab === "shorts" && channelPlay(item, false) !== null)
    .map((item) => ({ item: item.id, title: item.title, image: image(item) }));
}
