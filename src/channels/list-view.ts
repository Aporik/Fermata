import type { Place } from "../ui/layout/virtual-grid";

export type Sort = "newest" | "oldest";

/** How a tab of a channel lists its items. */
export interface ListView {
  sort: Sort;
  /** Only items with saved media, or only ones without. */
  saved?: boolean;
  /** Only videos for members, and only ones made with other channels. */
  members?: true;
  collaboration?: true;
  /** Only items with this tag. */
  tag?: string;
  /** Hidden items too. */
  hidden?: true;
}

/** What a history entry keeps, with where the list was scrolled to. */
type KeptView = ListView & { place?: Place };

function isPlace(value: unknown): value is Place {
  return (
    typeof value === "object" &&
    value !== null &&
    "key" in value &&
    typeof value.key === "string" &&
    "offset" in value &&
    typeof value.offset === "number"
  );
}

/** The view kept in this history entry, so going back finds the list as it was left. */
export function keptView(): KeptView {
  const state: unknown = history.state;
  if (typeof state !== "object" || state === null) return { sort: "newest" };
  return {
    sort: "sort" in state && state.sort === "oldest" ? "oldest" : "newest",
    saved: "saved" in state && typeof state.saved === "boolean" ? state.saved : undefined,
    members: "members" in state && state.members === true ? true : undefined,
    collaboration: "collaboration" in state && state.collaboration === true ? true : undefined,
    tag: "tag" in state && typeof state.tag === "string" ? state.tag : undefined,
    hidden: "hidden" in state && state.hidden === true ? true : undefined,
    place: "place" in state && isPlace(state.place) ? state.place : undefined,
  };
}

export function keepView(view: KeptView) {
  history.replaceState(view, "");
}
