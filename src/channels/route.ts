import type { ChannelId, CollectionId, ItemId, PlaylistId, VersionId } from "../desktop/bindings";

export const channelTabs = [
  { value: "videos", label: "동영상" },
  { value: "live", label: "라이브" },
  { value: "shorts", label: "Shorts" },
  { value: "posts", label: "게시글" },
  { value: "statistics", label: "통계" },
] as const;

export type ChannelTab = (typeof channelTabs)[number]["value"];

export function channelHref(id: ChannelId, tab: ChannelTab): string {
  return tab === "videos" ? `#channel/${id}` : `#channel/${id}/${tab}`;
}

/** The screen the window shows, from the address. */
export type Route =
  | { kind: "channels" }
  | { kind: "channel"; id: ChannelId; tab: ChannelTab }
  | { kind: "feed" }
  | { kind: "import" }
  | { kind: "library"; songs?: string }
  | { kind: "song"; key: string }
  | { kind: "insights" }
  | { kind: "records" }
  | { kind: "collection"; id: CollectionId }
  | { kind: "playlists" }
  | { kind: "playlist"; id: PlaylistId }
  | { kind: "downloads" }
  | { kind: "settings" }
  | { kind: "account" }
  | {
      kind: "play";
      item: ItemId;
      /** Seconds on the item's clock, or in `version` when it plays alone. */
      start?: number;
      online: boolean;
      /** Plays this version alone, as a clip or a screenshot that lies outside the item's bar. */
      version?: VersionId;
      /** A transcript source to open `타임라인` on, with the hit's next row when `joined`. */
      transcript?: { source: string; joined: boolean };
      overview: boolean;
      /** Opens `메모`. */
      notes: boolean;
    }
  | { kind: "listen" }
  | { kind: "multiview" };

/** Reads the address `hash`. Without one it opens `initial`. */
export function routeFromHash(hash: string, initial?: ChannelId): Route {
  if (hash === "#feed") return { kind: "feed" };
  if (hash === "#import") return { kind: "import" };
  if (hash === "#library") return { kind: "library" };
  const songs = hash.match(/^#library\/songs\/(.*)$/)?.[1];
  if (songs !== undefined) return { kind: "library", songs: decodeURIComponent(songs) };
  const song = hash.match(/^#songs\/(.+)$/)?.[1];
  if (song !== undefined) return { kind: "song", key: decodeURIComponent(song) };
  if (hash === "#insights") return { kind: "insights" };
  if (hash === "#records") return { kind: "records" };
  const collection = hash.match(/^#collection\/([\w-]+)$/)?.[1];
  if (collection) return { kind: "collection", id: collection };
  if (hash === "#playlists") return { kind: "playlists" };
  const playlist = hash.match(/^#playlist\/([\w-]+)$/)?.[1];
  if (playlist) return { kind: "playlist", id: playlist };
  if (hash === "#downloads") return { kind: "downloads" };
  if (hash === "#settings") return { kind: "settings" };
  if (hash === "#account") return { kind: "account" };
  if (hash === "#multiview") return { kind: "multiview" };
  if (hash === "#listen") return { kind: "listen" };
  const play = hash.match(
    /^#play\/([\w-]+)(?:(\/online)|\/version\/([\w-]+))?(?:@(\d+(?:\.\d+)?))?(?:\/transcript\/([^/]+)(\/joined)?|(\/overview)|(\/notes))?$/,
  );
  if (play?.[1])
    return {
      kind: "play",
      item: play[1],
      online: play[2] !== undefined,
      version: play[3],
      start: play[4] === undefined ? undefined : Number(play[4]),
      transcript:
        play[5] === undefined
          ? undefined
          : { source: decodeURIComponent(play[5]), joined: play[6] !== undefined },
      overview: play[7] !== undefined,
      notes: play[8] !== undefined,
    };
  if (!hash && initial) return { kind: "channel", id: initial, tab: "videos" };
  const channel = hash.match(/^#channel\/([\w-]+)(?:\/(\w+))?$/);
  const tab = channelTabs.find(({ value }) => value === (channel?.[2] ?? "videos"))?.value;
  return channel?.[1] && tab ? { kind: "channel", id: channel[1], tab } : { kind: "channels" };
}
