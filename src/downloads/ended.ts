import type { DownloadStatusDto, ItemId } from "../desktop/bindings";

/** A save or a chat replay that finished or was cancelled. */
export interface Ended {
  item: ItemId;
  chat: boolean;
  status: Extract<DownloadStatusDto, { state: "done" | "cancelled" }>;
  /** Milliseconds. */
  at: number;
}

/** As many as the finished analyses that Fermata keeps of each kind. */
const KEPT = 20;

/**
 * Adds `entry` in front, in place of an earlier end of the same job. Finished and cancelled ones
 * are kept apart, so emptying a long queue does not push out what was saved.
 */
export function remember(list: readonly Ended[], entry: Ended): Ended[] {
  const others = list.filter(({ item, chat }) => item !== entry.item || chat !== entry.chat);
  let alike = 0;
  return [entry, ...others].filter(
    ({ chat, status }) =>
      chat !== entry.chat || status.state !== entry.status.state || ++alike <= KEPT,
  );
}
