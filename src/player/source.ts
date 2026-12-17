import type { ItemId, Playable, VersionId } from "../desktop/bindings";

export interface PlayerSource {
  playable(item: ItemId): Promise<Playable>;
  /** Where the webview reads a saved version's file. */
  mediaUrl(version: VersionId): string;
}
