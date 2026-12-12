import { createSignal } from "solid-js";
import { channels, playlists, videos } from "./fixtures";

export const channelTabs = [
  { value: "videos", label: "동영상" },
  { value: "lives", label: "라이브" },
  { value: "shorts", label: "Shorts" },
  { value: "playlists", label: "재생목록" },
  { value: "posts", label: "게시글" },
  { value: "statistics", label: "통계" },
] as const;

export type ChannelTab = (typeof channelTabs)[number]["value"];

const plainPages = [
  "home",
  "multiview",
  "downloads",
  "insights",
  "settings",
  "channels",
  "playlists",
] as const;

export type Route =
  | { page: (typeof plainPages)[number] }
  | { page: "channel"; id: string; tab: ChannelTab }
  | { page: "playlist"; id: string }
  | { page: "watch"; id: string; playlist?: string };

export function href(route: Route) {
  switch (route.page) {
    case "channel":
      return `#/channel/${route.id}/${route.tab}`;
    case "playlist":
      return `#/playlist/${route.id}`;
    case "watch":
      return `#/watch/${route.id}${route.playlist ? `/${route.playlist}` : ""}`;
    default:
      return `#/${route.page}`;
  }
}

/** Anything unknown leads to the channel list. */
function parse(hash: string): Route {
  const [page, id, rest] = hash.replace(/^#\//, "").split("/");
  const has = (items: { id: string }[]) => items.some((item) => item.id === id);
  if (page === "channel" && has(channels)) {
    const tab = channelTabs.find((candidate) => candidate.value === rest)?.value ?? "videos";
    return { page, id, tab };
  }
  if (page === "playlist" && has(playlists)) return { page, id };
  if (page === "watch" && has(videos)) {
    const playlist = playlists.find((list) => list.id === rest && list.videoIds.includes(id));
    return { page, id, playlist: playlist?.id };
  }
  return { page: plainPages.find((plain) => plain === page) ?? "channels" };
}

const [hash, setHash] = createSignal(location.hash);
addEventListener("hashchange", () => setHash(location.hash));

export const route = () => parse(hash());

export function navigate(to: Route) {
  // Controlled tabs need the new value now. `hashchange` comes a task later.
  setHash(href(to));
  location.hash = href(to);
}

/** Narrows a route for a `Match`. */
export function only<Page extends Route["page"]>(current: Route, page: Page) {
  return current.page === page ? (current as Extract<Route, { page: Page }>) : undefined;
}
