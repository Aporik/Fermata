import type { ChannelId, LibraryFilter, SearchSort, Tab } from "../desktop/bindings";

export const searchTabs = ["items", "posts", "playlists", "songs", "transcripts"] as const;
export type SearchTab = (typeof searchTabs)[number];

/** What the search page looks for and how it narrows it. The address holds all of it. */
export interface Search {
  query: string;
  /** Opens the first tab that has results until one is chosen. */
  tab?: SearchTab;
  sort: SearchSort;
  channel?: ChannelId;
  kind?: Tab;
  filter: LibraryFilter;
  tag?: string;
}

const sorts: SearchSort[] = ["relevance", "newest", "oldest"];
const kinds: Tab[] = ["videos", "live", "shorts"];
const filters: LibraryFilter[] = ["all", "saved", "metadataOnly", "hidden"];

/** Writes only what differs from a plain search, so the address stays short. */
export function searchHref(search: Partial<Search>) {
  const params = new URLSearchParams();
  if (search.query) params.set("q", search.query);
  if (search.tab) params.set("tab", search.tab);
  if (search.sort && search.sort !== "relevance") params.set("sort", search.sort);
  if (search.channel) params.set("channel", search.channel);
  if (search.kind) params.set("kind", search.kind);
  if (search.filter && search.filter !== "all") params.set("filter", search.filter);
  if (search.tag !== undefined) params.set("tag", search.tag);
  const text = params.toString();
  return text ? `#search?${text}` : "#search";
}

/** Reads the address `hash`, or `undefined` when it opens another page. */
export function searchFromHash(hash: string): Search | undefined {
  const found = hash.match(/^#search(?:\?(.*))?$/);
  if (!found) return undefined;
  const params = new URLSearchParams(found[1]);
  const one = <T extends string>(name: string, known: readonly T[]) =>
    known.find((value) => value === params.get(name));
  return {
    query: params.get("q") ?? "",
    tab: one("tab", searchTabs),
    sort: one("sort", sorts) ?? "relevance",
    channel: params.get("channel")?.match(/^[\w-]+$/)?.[0],
    kind: one("kind", kinds),
    filter: one("filter", filters) ?? "all",
    tag: params.get("tag") ?? undefined,
  };
}
