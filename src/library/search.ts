import type { LibraryFilter } from "../desktop/bindings";

export const searchTabs = ["items", "posts", "playlists", "songs", "transcripts"] as const;
type SearchTab = (typeof searchTabs)[number];

/** What the search page looks for and how it narrows it. The address holds all of it. */
export interface Search {
  query: string;
  tab: SearchTab;
  filter: LibraryFilter;
  tag?: string;
}

const filters: LibraryFilter[] = ["all", "saved", "metadataOnly"];

/** Writes only what differs from a plain search, so the address stays short. */
export function searchHref(search: Partial<Search>) {
  const params = new URLSearchParams();
  if (search.query) params.set("q", search.query);
  if (search.tab && search.tab !== "items") params.set("tab", search.tab);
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
  return {
    query: params.get("q") ?? "",
    tab: searchTabs.find((tab) => tab === params.get("tab")) ?? "items",
    filter: filters.find((filter) => filter === params.get("filter")) ?? "all",
    tag: params.get("tag") ?? undefined,
  };
}
