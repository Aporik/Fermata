import type {
  ChatOpened,
  ChatPlace,
  ChatWindow,
  ItemId,
  LiveChatPage,
  VersionId,
} from "../../desktop/bindings";

export interface ChatSource {
  /** `null` when the item has no chat. */
  open(item: ItemId, version: VersionId): Promise<ChatOpened | null>;
  /** `before` lines at or before broadcast millisecond `at`, and `after` lines after it. */
  window(item: ItemId, at: number, before: number, after: number): Promise<ChatWindow>;
  /** Lines `from` up to but not including `to`. */
  lines(item: ItemId, from: number, to: number): Promise<ChatWindow>;
  live: LiveChatSource;
}

/** Chat of a broadcast while it is recorded, in the order it arrived. */
export interface LiveChatSource {
  /** The newest `lines` lines, or those that end at `before`. `null` until the first arrives. */
  last(item: ItemId, before: ChatPlace | null, lines: number): Promise<LiveChatPage | null>;
  /**
   * What arrived since `from`, where an earlier page ended. A page that starts elsewhere replaces
   * the earlier ones.
   */
  after(item: ItemId, from: ChatPlace, lines: number): Promise<LiveChatPage | null>;
}
