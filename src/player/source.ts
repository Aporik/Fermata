import type { ItemId, Playable, VersionId } from "../desktop/bindings";
import type { ChatSource } from "./chat/source";

export interface PlayerSource {
  playable(item: ItemId): Promise<Playable>;
  /** Where the webview reads a saved version's file. */
  mediaUrl(item: ItemId, version: VersionId): string;
  chat: ChatSource;
  /** Opens the item's representative version in the default player. */
  open(item: ItemId): Promise<void>;
}
