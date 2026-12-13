import { createSignal } from "solid-js";
import { library, registeredChannels } from "./library";

export const channelTabs = [
  { value: "videos", label: "동영상" },
  { value: "lives", label: "라이브" },
  { value: "shorts", label: "Shorts" },
  { value: "playlists", label: "재생목록" },
  { value: "posts", label: "게시글" },
  { value: "statistics", label: "통계" },
] as const;

export type ChannelTab = (typeof channelTabs)[number]["value"];

export const homeLists = { continue: "이어보기", recent: "최근 저장" };

const plainPages = [
  "multiview",
  "downloads",
  "insights",
  "settings",
  "channels",
  "playlists",
] as const;

export type Route =
  | { page: (typeof plainPages)[number] }
  | { page: "home"; list?: keyof typeof homeLists }
  | { page: "search"; query: string }
  | { page: "channel"; id: string; tab: ChannelTab }
  | { page: "playlist"; id: string }
  | { page: "watch"; id: string; playlist?: string; at?: number };

export function href(route: Route) {
  switch (route.page) {
    case "home":
      return route.list ? `#/home/${route.list}` : "#/home";
    case "search":
      return `#/search/${encodeURIComponent(route.query)}`;
    case "channel":
      return `#/channel/${route.id}/${route.tab}`;
    case "playlist":
      return `#/playlist/${route.id}`;
    case "watch":
      return `#/watch/${route.id}/${route.playlist ?? ""}/${route.at ?? ""}`;
    default:
      return `#/${route.page}`;
  }
}

/** Anything unknown leads home, and a missing channel or playlist to the list of them. */
function parse(hash: string): Route {
  const [page, id, rest, time] = hash.replace(/^#\//, "").split("/");
  if (page === "home" && id in homeLists) return { page, list: id as keyof typeof homeLists };
  if (page === "search" && id) return { page, query: decodeURIComponent(id) };
  const has = (items: { id: string }[]) => items.some((item) => item.id === id);
  if (page === "channel" && has(registeredChannels())) {
    const tab = channelTabs.find((candidate) => candidate.value === rest)?.value ?? "videos";
    return { page, id, tab };
  }
  if (page === "channel") return { page: "channels" };
  if (page === "playlist") return has(library.playlists) ? { page, id } : { page: "playlists" };
  if (page === "watch" && has(library.videos)) {
    const playlist = library.playlists.find((list) => list.id === rest);
    return { page, id, playlist: playlist?.id, at: time ? Number(time) : undefined };
  }
  return { page: plainPages.find((plain) => plain === page) ?? "home" };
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
