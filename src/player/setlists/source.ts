import type {
  Edit_Deserialize,
  ItemId,
  Manual,
  SongLink_Serialize,
  SetlistView_Serialize,
} from "../../desktop/bindings";

export type View = SetlistView_Serialize;
export type Edit = Edit_Deserialize;
export type SongLink = SongLink_Serialize;

/** The message an edit fails with when the setlist changed since the view it was made on. */
export const CHANGED = "changed";

/**
 * The clock the player plays. Online it carries the length the player reported once known, which
 * online tracks end within and remote analysis must match.
 */
export type Clock = { on: "item" } | { on: "remote"; length: number | null };

export const ITEM_CLOCK: Clock = { on: "item" };

/**
 * The online video's clock, given the length its player reported, 0 until known. Watch and song
 * mode both place online tracks by it, so they find the same ones.
 */
export function remoteClock(heard: number): Clock {
  return { on: "remote", length: heard > 0 ? heard : null };
}

/** The reported length a clock carries, for the desktop commands. */
export function lengthOf(clock: Clock): number | null {
  return clock.on === "remote" ? clock.length : null;
}

/** A reported length that moves less than this keeps the clock, and the view placed on it. */
const SAME_LENGTH = 0.5;

export function sameClock(a: Clock, b: Clock): boolean {
  if (a.on === "item" || b.on === "item") return a.on === b.on;
  if (a.length === null || b.length === null) return a.length === b.length;
  return Math.abs(a.length - b.length) < SAME_LENGTH;
}

export interface SetlistSource {
  view(item: ItemId, clock: Clock): Promise<View>;
  /** Applies an edit made on `revision`, and returns the setlist as saved. */
  edit(item: ItemId, revision: number, edit: Edit, clock: Clock): Promise<View>;
  /** Up to eight local songs whose titles start like `query`. */
  suggest(query: string): Promise<SongLink[]>;
  /** Saves a song the person names. */
  createSong(title: string, artist: string): Promise<SongLink>;
  /** Asks for a check of the item's sources now, and says where it stands. */
  refresh(item: ItemId): Promise<Manual>;
  /** Where the last check `refresh` asked for stands. */
  check(item: ItemId): Promise<Manual>;
}
