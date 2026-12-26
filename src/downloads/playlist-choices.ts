import { createMemo, createStore } from "solid-js";
import type { ChannelPlaylistDto, SourceId } from "../desktop/bindings";
import type { PlansSource } from "./plans";

/** How the read that this opening started for one linked channel went. */
type Read = { state: "reading" } | { state: "done" } | { state: "failed"; error: unknown };

type Listing = {
  /** The last complete read, the saved one until this opening's read lands. `null` while none is known. */
  list: ChannelPlaylistDto[] | null;
  read: Read;
};

/**
 * The playlists of linked YouTube channels, in their order. Shows the saved lists at once and reads
 * YouTube again once, when asked. A failed read keeps the saved list.
 */
export function createPlaylistChoices(options: {
  source: () => PlansSource;
  linked: () => SourceId[];
}) {
  const [listings, setListings] = createStore<Record<string, Listing>>({});
  let started = false;
  const order = createMemo(() =>
    options.linked().flatMap((linked) => {
      const listing = listings[linked.id];
      return listing ? [listing] : [];
    }),
  );
  const list = createMemo(() => {
    // Two linked channels can list one playlist.
    const seen = new Map<string, ChannelPlaylistDto>();
    for (const listing of order())
      for (const playlist of listing.list ?? [])
        if (!seen.has(playlist.id)) seen.set(playlist.id, playlist);
    return [...seen.values()];
  });
  return {
    list,
    /** The image that a channel's Playlists tab showed for the playlist `id`. */
    image: (id: string) => options.source().channelPlaylistImage(id),
    /** Nothing is known yet, and a read runs. */
    loading: () =>
      order().every((listing) => listing.list === null) &&
      order().some((listing) => listing.read.state === "reading"),
    /** Why a read failed, the first of them. */
    error: () => {
      for (const listing of order())
        if (listing.read.state === "failed") return { error: listing.read.error };
      return undefined;
    },
    load() {
      if (started) return;
      started = true;
      const source = options.source();
      for (const linked of options.linked()) {
        setListings((draft) => {
          draft[linked.id] = { list: null, read: { state: "reading" } };
        });
        void source.savedChannelPlaylists(linked).then(
          (saved) =>
            setListings((draft) => {
              const listing = draft[linked.id];
              if (listing.read.state !== "done") listing.list = saved;
            }),
          // The read below says what went wrong, if anything did.
          () => {},
        );
        void source.channelPlaylists(linked).then(
          (list) =>
            setListings((draft) => {
              draft[linked.id] = { list, read: { state: "done" } };
            }),
          (error: unknown) =>
            setListings((draft) => {
              draft[linked.id].read = { state: "failed", error };
            }),
        );
      }
    },
  };
}

export type PlaylistChoices = ReturnType<typeof createPlaylistChoices>;
