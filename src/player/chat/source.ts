import type { ChatOpened, ChatWindow, ItemId, VersionId } from "../../desktop/bindings";

export interface ChatSource {
  /** `null` when the item has no chat. */
  open(item: ItemId, version: VersionId): Promise<ChatOpened | null>;
  /** `before` lines at or before broadcast millisecond `at`, and `after` lines after it. */
  window(item: ItemId, at: number, before: number, after: number): Promise<ChatWindow>;
  /** Lines `from` up to but not including `to`. */
  lines(item: ItemId, from: number, to: number): Promise<ChatWindow>;
}
