import type {
  ChannelId,
  CollectionId,
  HomeList,
  ItemId,
  PlaylistId,
  VersionId,
} from "../desktop/bindings";
import { homeListFromHash } from "../home/lists";
import { searchFromHash, type Search } from "../library/search";

export const channelTabs = [
  { value: "videos", label: "동영상" },
  { value: "live", label: "라이브" },
  { value: "shorts", label: "Shorts" },
  { value: "playlists", label: "재생목록" },
  { value: "posts", label: "게시글" },
  { value: "memory", label: "기억" },
  { value: "statistics", label: "통계" },
] as const;

export type ChannelTab = (typeof channelTabs)[number]["value"];

/** The tabs of a channel. A local one has no playlists or posts, since those come from YouTube. */
export function tabsOf(local: boolean) {
  return channelTabs.filter(({ value }) => !local || (value !== "playlists" && value !== "posts"));
}

/** The tab that opens for `asked`: the first one where the channel lacks it. */
export function openTab(asked: ChannelTab, local: boolean): ChannelTab {
  const tabs = tabsOf(local);
  return (tabs.find(({ value }) => value === asked) ?? tabs[0]).value;
}

export function channelHref(id: ChannelId, tab: ChannelTab): string {
  return tab === "videos" ? `#channel/${id}` : `#channel/${id}/${tab}`;
}

/** The screen the window shows, from the address. */
export type Route =
  | {
      kind: "home";
      /** Opens this list whole, on a page under Home. */
      list?: HomeList;
    }
  | { kind: "channels" }
  | { kind: "channel"; id: ChannelId; tab: ChannelTab }
  | { kind: "import" }
  | { kind: "search"; search: Search }
  | { kind: "song"; key: string }
  | { kind: "records" }
  | { kind: "collection"; id: CollectionId }
  | { kind: "playlists" }
  | { kind: "playlist"; id: PlaylistId }
  | { kind: "downloads" }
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
  /** The Shorts feed, at `item`. */
  | { kind: "short"; item: ItemId }
  | { kind: "multiview" };

/**
 * Names the page a route shows. Two routes with one name change the page in place, such as another
 * tab of a channel or another search.
 */
export function pageOf(route: Route): string {
  switch (route.kind) {
    case "home":
      return `home ${route.list ?? ""}`;
    case "channel":
    case "collection":
    case "playlist":
      return `${route.kind} ${route.id}`;
    case "song":
      return `song ${route.key}`;
    case "play":
      return `play ${route.item}`;
    default:
      return route.kind;
  }
}

/** Reads the address `hash`. Without one it opens `initial`, and anything unknown leads home. */
export function routeFromHash(hash: string, initial?: ChannelId): Route {
  if (hash === "#channels") return { kind: "channels" };
  if (hash === "#import") return { kind: "import" };
  const search = searchFromHash(hash);
  if (search) return { kind: "search", search };
  const song = hash.match(/^#songs\/(.+)$/)?.[1];
  if (song !== undefined) return { kind: "song", key: decodeURIComponent(song) };
  if (hash === "#records") return { kind: "records" };
  const collection = hash.match(/^#collection\/([\w-]+)$/)?.[1];
  if (collection) return { kind: "collection", id: collection };
  if (hash === "#playlists") return { kind: "playlists" };
  const playlist = hash.match(/^#playlist\/([\w-]+)$/)?.[1];
  if (playlist) return { kind: "playlist", id: playlist };
  if (hash === "#downloads") return { kind: "downloads" };
  if (hash === "#multiview") return { kind: "multiview" };
  if (hash === "#listen") return { kind: "listen" };
  const short = hash.match(/^#short\/([\w-]+)$/)?.[1];
  if (short) return { kind: "short", item: short };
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
  return channel?.[1] && tab
    ? { kind: "channel", id: channel[1], tab }
    : { kind: "home", list: homeListFromHash(hash) };
}
