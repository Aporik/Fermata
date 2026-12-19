import { createSignal } from "solid-js";
import type { ItemId, On, Song } from "../desktop/bindings";
import { rowKey, type Track } from "../player/tracks";

type Repeat = "off" | "all" | "one";

/**
 * One performance. Its item, clock and key name it: when they no longer find it, it fails, and
 * nothing else at its place stands in for it.
 */
export interface Entry {
  item: ItemId;
  /** The clock `key` was read on. Unset reads the item's own where it has media, else online. */
  on?: On;
  /** `trackKey` of its track. */
  key: string;
  /** As queued, until it plays. */
  title: string;
  artist: string | null;
  stream: string;
  channel: string | null;
  image?: string;
}

export interface Queue {
  entries: Entry[];
  /** Entry indices in play order. */
  order: number[];
  /** Where in `order` playback is. */
  at: number;
  repeat: Repeat;
  shuffled: boolean;
  /** Entries that could not play, which play order skips from then on. */
  failed: number[];
  /** A new value plays the entry at `at` from its start, even when it is the same one. */
  turn: number;
  /** The entry at `at` failed and nothing after it can play. */
  stopped: boolean;
}

/** A track's identity in its item and clock: its row, else the singing it plays. */
export function trackKey(track: Pick<Track, "row" | "audio" | "start">): string {
  if (track.row) return rowKey(track.row);
  const start = track.audio?.start ?? track.start;
  return `audio:${track.audio?.version ?? "remote"}:${Math.round(start * 1000)}`;
}

/** The artists of a row's songs, or `null` when none is known. */
export function artistsOf(songs: Song[]): string | null {
  const names = [...new Set(songs.flatMap((song) => (song.artist ? [song.artist] : [])))];
  return names.length > 0 ? names.join(", ") : null;
}

/** The queue as it stands, which writes replace whole. Reads lag writes, so this leads. */
let current: Queue | undefined;
const [shown, setShown] = createSignal<Queue>();
/** Seconds into the range of the play `turn` names, kept for when song mode opens again. */
let offset = { turn: 0, seconds: 0 };

export const queue = shown;

function commit(next: Queue) {
  current = next;
  setShown(next);
}

/** Replaces the queue with `entries`, playing `first`. Repeat and shuffle start off. */
export function startQueue(entries: Entry[], first = 0) {
  commit({
    entries,
    order: entries.map((_, index) => index),
    at: Math.min(Math.max(first, 0), Math.max(entries.length - 1, 0)),
    repeat: "off",
    shuffled: false,
    failed: [],
    turn: (current?.turn ?? 0) + 1,
    stopped: false,
  });
}

/** The entry at `at`. */
export function playingEntry(state: Queue): { entry: Entry; index: number } | undefined {
  const index = state.order[state.at];
  const entry = index === undefined ? undefined : state.entries[index];
  return entry && { entry, index };
}

/** Where in `order` the next playable entry from `from` is. `wrap` reaches `from` itself last. */
function following(state: Queue, from: number, step: 1 | -1, wrap: boolean) {
  const count = state.order.length;
  for (let moved = 1; moved < count || (wrap && moved <= count); moved++) {
    const at = from + moved * step;
    if (!wrap && (at < 0 || at >= count)) return undefined;
    const place = ((at % count) + count) % count;
    if (!state.failed.includes(state.order[place])) return place;
  }
  return undefined;
}

function playAt(state: Queue, at: number) {
  commit({ ...state, at, turn: state.turn + 1, stopped: false });
}

/** Where Next and Previous go, if anywhere. */
export function neighbor(state: Queue, step: 1 | -1) {
  return following(state, state.at, step, state.repeat === "all");
}

export function go(step: 1 | -1) {
  if (!current) return;
  const at = neighbor(current, step);
  if (at !== undefined) playAt(current, at);
}

/** Plays the entry at `at` in play order. */
export function playPlace(at: number) {
  if (current && current.order[at] !== undefined) playAt(current, at);
}

/** Where the first entry of the video before or after the playing one is. */
export function videoNeighbor(state: Queue, step: 1 | -1) {
  const item = playingEntry(state)?.entry.item;
  const itemAt = (at: number) => state.entries[state.order[at]].item;
  let at: number | undefined = state.at;
  do {
    at = following(state, at, step, false);
  } while (at !== undefined && itemAt(at) === item);
  if (at === undefined || step === 1) return at;
  // Back to where that video's run starts.
  const other = itemAt(at);
  for (let before = following(state, at, -1, false); before !== undefined;) {
    if (itemAt(before) !== other) break;
    at = before;
    before = following(state, before, -1, false);
  }
  return at;
}

export function goVideo(step: 1 | -1) {
  if (!current) return;
  const at = videoNeighbor(current, step);
  if (at !== undefined) playAt(current, at);
}

/** The playing entry reached its end. */
export function finished() {
  if (!current) return;
  if (current.repeat === "one") return playAt(current, current.at);
  const at = following(current, current.at, 1, current.repeat === "all");
  if (at !== undefined) playAt(current, at);
}

/**
 * The entry `index` could not play. Moves on from it when it is the playing one. Returns the
 * entry the first time only.
 */
export function failed(index: number): Entry | undefined {
  if (!current || current.failed.includes(index)) return undefined;
  const state = { ...current, failed: [...current.failed, index] };
  if (state.order[state.at] !== index) commit(state);
  else {
    const at = following(state, state.at, 1, state.repeat === "all");
    if (at === undefined) commit({ ...state, stopped: true });
    else playAt(state, at);
  }
  return state.entries[index];
}

export function cycleRepeat() {
  if (!current) return;
  const next = { off: "all", all: "one", one: "off" } as const;
  commit({ ...current, repeat: next[current.repeat] });
}

/** Shuffles all but the playing entry, which stays first, or restores the queued order. */
export function toggleShuffle() {
  if (!current) return;
  const playing = current.order[current.at];
  if (current.shuffled) {
    const order = current.entries.map((_, index) => index);
    return commit({ ...current, order, at: order.indexOf(playing), shuffled: false });
  }
  const rest = current.order.filter((index) => index !== playing);
  for (let last = rest.length - 1; last > 0; last--) {
    const other = Math.floor(Math.random() * (last + 1));
    [rest[last], rest[other]] = [rest[other], rest[last]];
  }
  commit({ ...current, order: [playing, ...rest], at: 0, shuffled: true });
}

/** Keeps where the play `turn` is, unless another play has started since. */
export function keepOffset(turn: number, seconds: number) {
  if (turn === current?.turn) offset = { turn, seconds };
}

/** Where the play `turn` was left, or 0 for a play not started before. */
export function keptOffset(turn: number) {
  return offset.turn === turn ? offset.seconds : 0;
}
