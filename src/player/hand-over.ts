import type { ChatOpened, ItemId, Playable, VersionId } from "../desktop/bindings";
import type { ChatStart } from "./chat/chat-panel";
import { secondsAt } from "./chat/clock";
import type { LiveSpot } from "./chat/live-chat";
import { AHEAD, BEFORE } from "./chat/source";
import { playbackOf } from "./playback";
import { chatMap } from "./program";
import type { PlayerSource } from "./source";

/** The saved item that takes over from a broadcast, at the place the person was. */
export interface HandOver {
  playable: Playable;
  version: VersionId;
  /** Seconds on the item's clock, which the page shows paused. */
  seconds: number;
  /** The item's chat, or `null` where it has none to show. */
  chat: ChatOpened | null;
  start?: ChatStart;
}

/**
 * Reads the saved item once its recording ended. It stands where the live chat had come to, since
 * the picture was there too. `undefined` without media that plays here. `spot` is asked again
 * after each read, as the person can scroll meanwhile.
 */
export async function handOver(
  item: ItemId,
  source: PlayerSource,
  spot: () => LiveSpot | undefined,
): Promise<HandOver | undefined> {
  const playable = await source.playable(item);
  const saved = playbackOf({ item, playable, source, online: false });
  if (saved?.on !== "item") return undefined;
  const { version, media } = saved;
  const chat = await source.chat.open(item, version).catch(() => null);
  const left = spot();
  const around = left?.reading?.at ?? left?.at;
  const window =
    chat && around !== undefined
      ? await source.chat.window(item, around, BEFORE, AHEAD).catch(() => undefined)
      : undefined;
  const program = media.kind === "program" ? media.program : undefined;
  const length = program?.length ?? playable.duration;
  const end = length === null ? Infinity : Math.max(length - 1, 0);
  const map = program ? chatMap(program) : (chat?.map ?? []);
  const place = Math.min(left?.at === undefined ? end : secondsAt(map, left.at), end);
  // In a gap the player moves on to the next piece, which chat would take for a seek.
  const piece = program?.pieces.find((found) => found.end > place);
  const seconds = Math.max(place, piece?.start ?? 0);
  // Where the person scrolled on past the lines read, they find what they read before.
  const now = spot()?.reading;
  const reading = now && (window?.messages.some(({ id }) => id === now.id) ? now : left?.reading);
  return {
    playable,
    version,
    seconds: Number.isFinite(seconds) ? seconds : 0,
    chat: window?.total === 0 ? null : chat,
    start: window?.total ? { window, reading } : undefined,
  };
}
