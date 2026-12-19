import type {
  Edit_Deserialize,
  ItemId,
  SongLink_Serialize,
  SetlistView_Serialize,
} from "../../desktop/bindings";

export type View = SetlistView_Serialize;
export type Edit = Edit_Deserialize;
export type SongLink = SongLink_Serialize;

/** The message an edit fails with when the setlist changed since the view it was made on. */
export const CHANGED = "changed";

export interface SetlistSource {
  view(item: ItemId): Promise<View>;
  /** Applies an edit made on `revision`, and returns the setlist as saved. */
  edit(item: ItemId, revision: number, edit: Edit): Promise<View>;
  /** Up to eight local songs whose titles start like `query`. */
  suggest(query: string): Promise<SongLink[]>;
  /** Saves a song the person names. */
  createSong(title: string, artist: string): Promise<SongLink>;
}
