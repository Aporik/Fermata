import type {
  ChatOpened,
  ChatPlace,
  ChatWindow,
  ClockSpan,
  ItemId,
  LiveChatPage,
  VersionId,
} from "../../desktop/bindings";
import type { ChatPictureSource } from "./pictures";

/** Lines read before the position on a jump, and after the last read line on each read. */
export const BEFORE = 150;
export const AHEAD = 300;
/** Messages kept above the position while chat follows playback. */
export const KEEP = 300;
/** Most messages held while the person reads back, so the page never grows without end. */
export const MOST_HELD = 3_000;

export interface ChatSource {
  /** `null` when the item has no chat. */
  open(item: ItemId, version: VersionId): Promise<ChatOpened | null>;
  /** `before` lines at or before broadcast millisecond `at`, and `after` lines after it. */
  window(item: ItemId, at: number, before: number, after: number): Promise<ChatWindow>;
  /** Lines `from` up to but not including `to`. */
  lines(item: ItemId, from: number, to: number): Promise<ChatWindow>;
  /**
   * How many lines fall in each of `slices` equal parts of a bar of `length` milliseconds, whose
   * time falls on the broadcast clock as `map` tells.
   */
  activity(item: ItemId, map: ClockSpan[], length: number, slices: number): Promise<number[]>;
  live: LiveChatSource;
  pictures: ChatPictureSource;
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
