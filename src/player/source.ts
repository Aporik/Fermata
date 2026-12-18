import type { ItemId, Playable, VersionId } from "../desktop/bindings";
import type { ChatSource } from "./chat/source";

export interface PlayerSource {
  playable(item: ItemId): Promise<Playable>;
  /** Where the webview reads a saved version's file. */
  mediaUrl(item: ItemId, version: VersionId): string;
  chat: ChatSource;
  /** Opens the item's representative version in the default player. */
  open(item: ItemId): Promise<void>;
  /** Where the item's next play starts, in its clock. `null` from its start. */
  resume(item: ItemId): Promise<number | null>;
  /** Keeps where playback of the item is, in its clock. */
  savePosition(item: ItemId, seconds: number): Promise<void>;
  /** The factor that turns a loud version down. Measured on the first ask, which takes a while. */
  gain(item: ItemId, version: VersionId): Promise<number | null>;
  /** Saves a PNG, given as base64, to the person's pictures. */
  saveScreenshot(title: string, seconds: number, png: string): Promise<string>;
}
