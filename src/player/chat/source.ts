import type {
  ChatOpened,
  ChatPlace,
  ChatWindow,
  ClockSpan,
  ItemId,
  LiveChatPage,
  OnlineChatKind,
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

/** Chat read around the player's position. */
export interface ChatLines {
  /** `before` lines at or before broadcast millisecond `at`, and `after` lines after it. */
  window(item: ItemId, at: number, before: number, after: number): Promise<ChatWindow>;
  /** Lines `from` up to but not including `to`. */
  lines(item: ItemId, from: number, to: number): Promise<ChatWindow>;
}

export interface ChatSource extends ChatLines {
  /** `null` when the item has no chat. */
  open(item: ItemId, version: VersionId): Promise<ChatOpened | null>;
  /**
   * How many lines fall in each of `slices` equal parts of a bar of `length` milliseconds, whose
   * time falls on the broadcast clock as `map` tells.
   */
  activity(item: ItemId, map: ClockSpan[], length: number, slices: number): Promise<number[]>;
  live: LiveChatSource;
  online: OnlineChatSource;
  pictures: ChatPictureSource;
}

/** Chat of a video that plays online, one item at a time, which asks YouTube as it is read. */
export interface OnlineChatSource {
  /** `null` when a signed-out viewer sees none. */
  open(item: ItemId): Promise<OnlineChatKind | null>;
  /** Nothing more is read of the item's chat. */
  close(item: ItemId): Promise<unknown>;
  replay: ChatLines;
  live: LiveChatSource;
}

/** Chat of a broadcast while it runs, in the order it arrived. */
export interface LiveChatSource {
  /** The newest `lines` lines, or those that end at `before`. `null` until the first arrives. */
  last(item: ItemId, before: ChatPlace | null, lines: number): Promise<LiveChatPage | null>;
  /**
   * What arrived since `from`, where an earlier page ended. A page that starts elsewhere replaces
   * the earlier ones.
   */
  after(item: ItemId, from: ChatPlace, lines: number): Promise<LiveChatPage | null>;
}
