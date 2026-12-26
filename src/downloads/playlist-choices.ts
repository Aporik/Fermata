import { createMemo, createStore } from "solid-js";
import type { ChannelPlaylistDto, SourceId } from "../desktop/bindings";
import type { PlansSource } from "./plans";

/** How the last read of one linked channel went. */
type Read = { state: "reading" } | { state: "done" } | { state: "failed"; error: unknown };

type Listing = {
  /** The last complete read, the saved one until a read lands. `null` while none is known. */
  list: ChannelPlaylistDto[] | null;
  read: Read;
};

/**
 * The playlists of linked YouTube channels, in their order. Shows the saved lists at once and reads
 * YouTube again when asked, once for each channel unless its read failed. A failed read keeps the
 * saved list.
 */
export function createPlaylistChoices(options: {
  source: () => PlansSource;
  linked: () => SourceId[];
}) {
  const [listings, setListings] = createStore<Record<string, Listing>>({});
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
  function read(source: PlansSource, linked: SourceId, saved: boolean) {
    setListings((draft) => {
      const listing = draft[linked.id];
      if (listing) listing.read = { state: "reading" };
      else draft[linked.id] = { list: null, read: { state: "reading" } };
    });
    if (saved)
      void source.savedChannelPlaylists(linked).then(
        (list) =>
          setListings((draft) => {
            const listing = draft[linked.id];
            if (listing.read.state !== "done") listing.list = list;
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
  return {
    list,
    /** The image that a channel's Playlists tab showed for `playlist`, if it showed one. */
    image: (playlist: ChannelPlaylistDto) =>
      playlist.image === null
        ? undefined
        : options.source().channelPlaylistImage(playlist.id, playlist.image),
    /** A channel whose read runs shows nothing yet. */
    loading: () =>
      order().some((listing) => !listing.list?.length && listing.read.state === "reading"),
    /** Why a read failed, the first of them. */
    error: () => {
      for (const listing of order())
        if (listing.read.state === "failed") return { error: listing.read.error };
      return undefined;
    },
    /** Reads each channel that was not read yet or whose read failed. */
    load() {
      const source = options.source();
      for (const linked of options.linked()) {
        const listing = listings[linked.id];
        if (!listing) read(source, linked, true);
        else if (listing.read.state === "failed") read(source, linked, false);
      }
    },
  };
}

export type PlaylistChoices = ReturnType<typeof createPlaylistChoices>;
