import type { Playable } from "../desktop/bindings";
import { heardLength } from "../player/online/heard";
import { playbackOf, type Playback } from "../player/playback";
import type { Row } from "../player/setlists/setlists";
import { ITEM_CLOCK, remoteClock } from "../player/setlists/source";
import type { PlayerSource } from "../player/source";
import { rowKey, trackKey, tracksOf, type Track } from "../player/tracks";
import type { Entry } from "./queue";

/** One play of an entry, as found when it started. Later edits leave it as it is. */
export interface Found {
  entry: Entry;
  index: number;
  turn: number;
  playable: Playable;
  playback: Exclude<Playback, { on: "outside" }>;
  track: Track;
  row: Row | undefined;
}

export type Play = Found | { index: number; turn: number; failed: true };

/**
 * Reads what an entry plays now: its range on the item's clock, else its valid remote times
 * online. Fails when neither finds its track.
 */
export async function find(
  source: PlayerSource,
  entry: Entry,
  index: number,
  turn: number,
): Promise<Play> {
  const playable = await source.playable(entry.item);
  const of = (online: boolean) => playbackOf({ item: entry.item, playable, source, online });
  const online = of(true);
  const first = entry.online ? online : of(false);
  // Song mode cannot hand a file to the default player, so such an item plays online.
  const tried = first?.on === "outside" ? [online] : [first];
  // A track the item's clock does not place may still play from valid remote times.
  if (first?.on === "item" && online?.on === "remote") tried.push(online);
  for (const playback of tried) {
    if (!playback || playback.on === "outside") continue;
    const clock =
      playback.on === "item" ? ITEM_CLOCK : remoteClock(heardLength(playback.media.online.video));
    const view = await source.setlists.view(entry.item, clock);
    const track = tracksOf(view.tracks).find((candidate) => trackKey(candidate) === entry.key);
    if (!track) continue;
    const row = track.row
      ? view.rows.find((candidate) => rowKey(candidate.key) === entry.key)
      : undefined;
    return { entry, index, turn, playable, playback, track, row };
  }
  return { index, turn, failed: true };
}
